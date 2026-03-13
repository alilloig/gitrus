use anyhow::Result;
use tracing::info;

use gitrus_core::config::Config;
use gitrus_core::sui::SuiClient;

pub async fn run(repo_id: &str) -> Result<()> {
    info!(repo_id, "fetching repository info");

    let config = Config::load()?;
    let sui = SuiClient::new(&config);

    println!("Repository: {}", repo_id);
    println!();

    // Show refs
    println!("Refs:");
    match sui.list_refs(repo_id).await {
        Ok(refs) => {
            if refs.is_empty() {
                println!("  (none)");
            }
            for r in &refs {
                println!("  {} {}", hex::encode(&r.oid), r.name);
            }
        }
        Err(e) => println!("  Error: {}", e),
    }

    println!();

    // Show packs
    println!("Packs:");
    match sui.list_packs(repo_id).await {
        Ok(packs) => {
            if packs.is_empty() {
                println!("  (none)");
            }
            for p in &packs {
                println!(
                    "  #{}: pack={} idx={} objects={}",
                    p.sequence, p.pack_blob_id, p.idx_blob_id, p.num_objects
                );
            }
        }
        Err(e) => println!("  Error: {}", e),
    }

    Ok(())
}
