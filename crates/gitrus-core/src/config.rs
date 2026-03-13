use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub walrus: WalrusConfig,
    pub sui: SuiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WalrusConfig {
    pub aggregator_url: String,
    pub publisher_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuiConfig {
    pub network: String,
    pub package_id: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            walrus: WalrusConfig {
                aggregator_url: "https://aggregator.walrus-testnet.walrus.space".to_string(),
                publisher_url: "https://publisher.walrus-testnet.walrus.space".to_string(),
            },
            sui: SuiConfig {
                network: "testnet".to_string(),
                package_id: String::new(),
            },
        }
    }
}

impl Config {
    pub fn config_dir() -> PathBuf {
        dirs_or_default().join("config.toml")
    }

    pub fn load() -> Result<Self> {
        let path = Self::config_dir();
        if !path.exists() {
            return Ok(Self::default());
        }
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("reading config from {}", path.display()))?;
        toml::from_str(&contents).context("parsing config")
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_dir();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let contents = toml::to_string_pretty(self)?;
        std::fs::write(&path, contents)?;
        Ok(())
    }
}

/// Returns the base gitrus directory (~/.gitrus)
pub fn gitrus_dir() -> PathBuf {
    dirs_or_default()
}

/// Returns the staging directory for a given repo
pub fn staging_dir(repo_id: &str) -> PathBuf {
    dirs_or_default().join("staging").join(repo_id)
}

/// Returns the marks directory
pub fn marks_dir() -> PathBuf {
    dirs_or_default().join("marks")
}

fn dirs_or_default() -> PathBuf {
    home_dir().join(".gitrus")
}

fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip() {
        let config = Config::default();
        let serialized = toml::to_string_pretty(&config).unwrap();
        let deserialized: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(config.walrus.aggregator_url, deserialized.walrus.aggregator_url);
        assert_eq!(config.sui.network, deserialized.sui.network);
    }

    #[test]
    fn config_save_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");

        let config = Config::default();
        let contents = toml::to_string_pretty(&config).unwrap();
        std::fs::write(&path, &contents).unwrap();

        let loaded: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(config.walrus.publisher_url, loaded.walrus.publisher_url);
    }
}
