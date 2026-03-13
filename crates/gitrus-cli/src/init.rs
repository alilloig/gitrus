use anyhow::Result;
use tracing::info;

use gitrus_core::config::Config;
use gitrus_core::sui::SuiClient;

pub async fn run(name: &str, default_branch: &str) -> Result<()> {
    info!(name, default_branch, "creating repository");

    let config = Config::load()?;
    let sui = SuiClient::new(&config);

    let repo_id = sui.create_repo(name, default_branch).await?;

    println!("Repository created: {}", repo_id);
    println!();
    println!("Add as a git remote:");
    println!("  git remote add walrus walrus://{}", repo_id);
    println!("  git push walrus {}", default_branch);

    Ok(())
}
