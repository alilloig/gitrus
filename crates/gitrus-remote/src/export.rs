use anyhow::{Context, Result};
use std::io::Write;
use std::process::{Command, Stdio};
use tracing::{debug, info};

use gitrus_core::config::{self, Config};
use gitrus_core::staging::StagingRepo;
use gitrus_core::sui::SuiClient;
use gitrus_core::walrus::WalrusClient;

/// Handle the `export` command (push path).
///
/// Following the reference implementation in git/t/t5801/git-remote-testgit:
/// 1. Record refs before fast-import
/// 2. Pipe stdin directly to `git fast-import` on the staging repo
/// 3. Compare refs before/after to find what changed
/// 4. Repack and upload new packs to Walrus
/// 5. Register packs and update refs on Sui
/// 6. Output "ok <ref>" for each updated ref
pub fn handle(out: &mut impl Write, repo_id: &str) -> Result<()> {
    info!(repo_id, "export: starting push pipeline");

    // Open/init staging repo
    let staging_path = config::staging_dir(repo_id);
    let staging =
        StagingRepo::open_or_init(&staging_path).context("opening staging repo")?;

    // Step 1: Record refs before import
    let refs_before: std::collections::HashMap<String, String> = staging
        .list_refs()?
        .into_iter()
        .map(|(oid, refname)| (refname, oid))
        .collect();

    // Record packs before repack
    let packs_before: std::collections::HashSet<_> = staging
        .list_packs()?
        .into_iter()
        .map(|(p, _)| p)
        .collect();

    // Step 2: Pipe stdin directly to git fast-import
    // The marks files enable incremental import/export
    let marks_dir = config::marks_dir();
    std::fs::create_dir_all(&marks_dir)?;
    let testgit_marks = marks_dir.join(format!("{}.testgit.marks", repo_id));
    // Create marks file if it doesn't exist
    if !testgit_marks.exists() {
        std::fs::write(&testgit_marks, "")?;
    }

    let mut fast_import_args = vec![
        "--git-dir".to_string(),
        staging_path.to_string_lossy().to_string(),
        "fast-import".to_string(),
        "--quiet".to_string(),
    ];
    fast_import_args.push(format!(
        "--import-marks={}",
        testgit_marks.display()
    ));
    fast_import_args.push(format!(
        "--export-marks={}",
        testgit_marks.display()
    ));

    debug!("spawning git fast-import");

    let child = Command::new("git")
        .args(&fast_import_args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("spawning git fast-import")?;

    let fi_output = child.wait_with_output().context("waiting for fast-import")?;
    if !fi_output.status.success() {
        let stderr = String::from_utf8_lossy(&fi_output.stderr);
        anyhow::bail!("git fast-import failed: {stderr}");
    }

    debug!("fast-import completed");

    // Step 3: Compare refs before/after
    let refs_after: std::collections::HashMap<String, String> = staging
        .list_refs()?
        .into_iter()
        .map(|(oid, refname)| (refname, oid))
        .collect();

    let mut updated_refs: Vec<(String, String)> = Vec::new();
    for (refname, new_oid) in &refs_after {
        let changed = match refs_before.get(refname) {
            Some(old_oid) => old_oid != new_oid,
            None => true, // new ref
        };
        if changed {
            updated_refs.push((refname.clone(), new_oid.clone()));
        }
    }

    info!(
        updated = updated_refs.len(),
        "refs changed after fast-import"
    );

    if updated_refs.is_empty() {
        // Nothing changed, just output empty response
        writeln!(out)?;
        out.flush()?;
        return Ok(());
    }

    // Step 4: Repack
    staging.repack().context("repacking staging repo")?;

    let packs_after = staging.list_packs()?;
    let new_packs: Vec<_> = packs_after
        .into_iter()
        .filter(|(p, _)| !packs_before.contains(p))
        .collect();

    info!(new_packs = new_packs.len(), "new packs after repack");

    // Step 5+6: Upload to Walrus and register on Sui
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let config = Config::load().unwrap_or_default();
        let walrus = WalrusClient::new(&config);
        let sui = SuiClient::new(&config);

        let mut last_pack_blob_id = String::from("0");

        // Upload each new pack
        for (pack_path, idx_path) in &new_packs {
            let pack_data = std::fs::read(pack_path)
                .with_context(|| format!("reading pack {}", pack_path.display()))?;
            let idx_data = std::fs::read(idx_path)
                .with_context(|| format!("reading idx {}", idx_path.display()))?;

            info!(
                pack_size = pack_data.len(),
                idx_size = idx_data.len(),
                "uploading pack to Walrus"
            );

            let pack_blob_id = walrus
                .upload(&pack_data)
                .await
                .context("uploading pack to Walrus")?;
            let idx_blob_id = walrus
                .upload(&idx_data)
                .await
                .context("uploading idx to Walrus")?;

            info!(%pack_blob_id, %idx_blob_id, "pack uploaded to Walrus");

            let num_objects = count_pack_objects(pack_path)?;

            sui.register_pack(repo_id, &pack_blob_id, &idx_blob_id, num_objects)
                .await
                .context("registering pack on Sui")?;

            last_pack_blob_id = pack_blob_id;
        }

        // Update refs on Sui
        for (refname, new_oid_hex) in &updated_refs {
            let new_oid_bytes = hex_to_bytes(new_oid_hex);
            let old_oid_hex = refs_before.get(refname);
            let old_oid_bytes = match old_oid_hex {
                Some(hex) => hex_to_bytes(hex),
                None => vec![0u8; 20], // new ref
            };

            sui.update_ref(
                repo_id,
                refname,
                &old_oid_bytes,
                &new_oid_bytes,
                &last_pack_blob_id,
            )
            .await
            .with_context(|| format!("updating ref {refname} on Sui"))?;

            info!(refname, oid = %new_oid_hex, "ref updated on Sui");
        }

        Ok::<(), anyhow::Error>(())
    })?;

    // Step 7: Report results
    for (refname, _) in &updated_refs {
        writeln!(out, "ok {}", refname)?;
    }
    writeln!(out)?;
    out.flush()?;

    info!("export: push completed");
    Ok(())
}

/// Count objects in a pack file using `git verify-pack`.
fn count_pack_objects(pack_path: &std::path::Path) -> Result<u64> {
    let output = Command::new("git")
        .args(["verify-pack", "-v", &pack_path.to_string_lossy()])
        .output()
        .context("running git verify-pack")?;

    if !output.status.success() {
        return Ok(0);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let count = stdout
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with("non delta:") && !l.contains("chain length"))
        .count();

    Ok(count as u64)
}

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .filter_map(|i| hex.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()))
        .collect()
}
