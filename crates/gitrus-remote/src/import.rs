use anyhow::{Context, Result};
use std::io::Write;
use tracing::{debug, info};

use gitrus_core::config::{self, Config};
use gitrus_core::staging::StagingRepo;
use gitrus_core::sui::SuiClient;
use gitrus_core::walrus::WalrusClient;

/// Handle the `import` command (clone/fetch path).
///
/// Receives a list of refs already collected by the main dispatch loop.
///
/// Pipeline:
/// 1. Read pack list from Sui
/// 2. Download packs from Walrus not already in staging
/// 3. Install packs into staging repo
/// 4. Fast-export from staging repo to stdout
pub fn handle(
    out: &mut impl Write,
    repo_id: &str,
    refs_to_import: &[String],
    remote_name: &str,
) -> Result<()> {
    info!(
        repo_id,
        refs = refs_to_import.len(),
        "import: starting fetch pipeline"
    );

    // Open/init staging repo
    let staging_path = config::staging_dir(repo_id);
    let staging = StagingRepo::open_or_init(&staging_path).context("opening staging repo")?;

    // Get marks file paths for incremental exports
    let marks_dir = config::marks_dir();
    std::fs::create_dir_all(&marks_dir)?;
    let marks_file = marks_dir.join(format!("{}.marks", repo_id));

    // Download packs from Walrus and set refs in staging
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let config = Config::load().unwrap_or_default();
        let walrus = WalrusClient::new(&config);
        let sui = SuiClient::new(&config);

        // Step 1: Read pack list and refs from Sui
        let packs = sui.list_packs(repo_id).await.unwrap_or_else(|e| {
            debug!("failed to list packs: {}, assuming empty", e);
            vec![]
        });
        let refs = sui.list_refs(repo_id).await.unwrap_or_else(|e| {
            debug!("failed to list refs: {}, assuming empty", e);
            vec![]
        });

        // Step 2: Get existing packs in staging
        let existing_packs: std::collections::HashSet<String> = staging
            .list_packs()
            .unwrap_or_default()
            .into_iter()
            .map(|(p, _)| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .strip_prefix("pack-")
                    .unwrap_or("")
                    .to_string()
            })
            .collect();

        // Step 3: Download and install new packs
        for pack in &packs {
            let pack_key = format!("{}-{}", pack.pack_blob_id, pack.idx_blob_id);
            if existing_packs.contains(&pack_key) {
                debug!(seq = pack.sequence, "pack already in staging, skipping");
                continue;
            }

            info!(
                seq = pack.sequence,
                pack_blob = %pack.pack_blob_id,
                "downloading pack from Walrus"
            );

            let pack_data = walrus
                .download(&pack.pack_blob_id)
                .await
                .context("downloading pack from Walrus")?;
            let idx_data = walrus
                .download(&pack.idx_blob_id)
                .await
                .context("downloading idx from Walrus")?;

            staging
                .install_pack(&pack_data, &idx_data, &pack_key)
                .context("installing pack in staging")?;
        }

        // Step 4: Set refs in staging repo so fast-export can find them
        for r in &refs {
            let oid_hex = hex::encode(&r.oid);
            staging.update_ref(&r.name, &oid_hex)
                .with_context(|| format!("setting ref {} in staging", r.name))?;
        }

        Ok::<(), anyhow::Error>(())
    })?;

    // Step 5: Fast-export from staging repo
    let import_marks = if marks_file.exists() {
        Some(marks_file.as_path())
    } else {
        None
    };

    let export_data = staging
        .fast_export(import_marks, Some(&marks_file))
        .context("fast-exporting from staging repo")?;

    // Output the fast-import stream following the git-remote-testgit pattern:
    // 1. "feature done" declares stream will end with "done"
    // 2. The fast-export data with refs renamed to the tracking namespace
    // 3. "done" marks end of the stream
    writeln!(out, "feature done")?;
    let export_str = String::from_utf8_lossy(&export_data);
    let renamed = export_str
        .replace("refs/heads/", &format!("refs/walrus/{remote_name}/heads/"))
        .replace("refs/tags/", &format!("refs/walrus/{remote_name}/tags/"));
    out.write_all(renamed.as_bytes())?;
    writeln!(out, "done")?;
    out.flush()?;

    info!("import: fetch completed successfully");
    Ok(())
}
