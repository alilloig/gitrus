use anyhow::Result;
use clap::{Parser, Subcommand};

mod info;
mod init;
mod list;

#[derive(Parser)]
#[command(name = "gitrus", about = "Manage git repositories on Walrus + Sui")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Create a new repository on Sui
    Init {
        /// Repository name
        name: String,
        /// Default branch name
        #[arg(long, default_value = "main")]
        default_branch: String,
    },
    /// List repositories owned by the active wallet
    List,
    /// Show repository details
    Info {
        /// Repository object ID (0x...)
        repo_id: String,
    },
    /// Manage configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Show current configuration
    Show,
    /// Set a configuration value
    Set {
        /// Config key (walrus.aggregator_url, walrus.publisher_url, sui.network, sui.package_id)
        key: String,
        /// Config value
        value: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Init {
            name,
            default_branch,
        } => init::run(&name, &default_branch).await,
        Commands::List => list::run().await,
        Commands::Info { repo_id } => info::run(&repo_id).await,
        Commands::Config { action } => match action {
            ConfigAction::Show => {
                let config = gitrus_core::config::Config::load()?;
                println!("{}", toml::to_string_pretty(&config)?);
                Ok(())
            }
            ConfigAction::Set { key, value } => {
                let mut config = gitrus_core::config::Config::load()?;
                match key.as_str() {
                    "walrus.aggregator_url" => config.walrus.aggregator_url = value,
                    "walrus.publisher_url" => config.walrus.publisher_url = value,
                    "sui.network" => config.sui.network = value,
                    "sui.package_id" => config.sui.package_id = value,
                    _ => anyhow::bail!("unknown config key: {}", key),
                }
                config.save()?;
                println!("Updated {}", key);
                Ok(())
            }
        },
    }
}
