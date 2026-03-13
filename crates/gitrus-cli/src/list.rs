use anyhow::Result;

use gitrus_core::config::Config;
use gitrus_core::sui::SuiClient;

pub async fn run() -> Result<()> {
    let config = Config::load()?;

    if config.sui.package_id.is_empty() {
        println!("No package_id configured. Run `gitrus config set sui.package_id <id>` first.");
        return Ok(());
    }

    let sui = SuiClient::new(&config);

    let repos = sui.list_owned_repos().await?;

    if repos.is_empty() {
        println!("No repositories found for the active wallet.");
        return Ok(());
    }

    println!("Repositories:");
    for (id, _name) in &repos {
        println!("  {}", id);
    }

    Ok(())
}
