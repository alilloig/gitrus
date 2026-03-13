use anyhow::Result;
use std::io::Write;
use tracing::{debug, info};

use gitrus_core::config::Config;
use gitrus_core::sui::SuiClient;

/// Handle the `list` command by reading refs from Sui.
///
/// Output format: "<oid> <refname>\n" for each ref, then blank line.
/// For HEAD, output "@<default-branch> HEAD\n".
pub fn handle(out: &mut impl Write, repo_id: &str, _for_push: bool) -> Result<()> {
    info!(repo_id, "listing refs from Sui");

    let rt = tokio::runtime::Runtime::new()?;
    let refs = rt.block_on(async {
        let config = Config::load().unwrap_or_default();
        let sui = SuiClient::new(&config);

        sui.list_refs(repo_id).await.unwrap_or_else(|e| {
            debug!("failed to list refs: {}, returning empty", e);
            vec![]
        })
    });

    // Output HEAD as symref to default branch if we have refs
    let has_main = refs.iter().any(|r| r.name == "refs/heads/main");
    let has_master = refs.iter().any(|r| r.name == "refs/heads/master");

    if has_main {
        writeln!(out, "@refs/heads/main HEAD")?;
    } else if has_master {
        writeln!(out, "@refs/heads/master HEAD")?;
    }

    // Output each ref
    for ref_entry in &refs {
        let oid_hex = hex::encode(&ref_entry.oid);
        writeln!(out, "{} {}", oid_hex, ref_entry.name)?;
    }

    writeln!(out)?; // blank line terminates list
    out.flush()?;

    debug!(count = refs.len(), "listed refs");
    Ok(())
}
