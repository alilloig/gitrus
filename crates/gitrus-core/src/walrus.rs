use anyhow::{bail, Context, Result};
use tracing::{debug, info};

use crate::config::Config;

pub struct WalrusClient {
    http: reqwest::Client,
    aggregator_url: String,
    publisher_url: String,
}

impl WalrusClient {
    pub fn new(config: &Config) -> Self {
        Self {
            http: reqwest::Client::new(),
            aggregator_url: config.walrus.aggregator_url.clone(),
            publisher_url: config.walrus.publisher_url.clone(),
        }
    }

    /// Upload a blob to Walrus. Returns the blob ID as a string.
    pub async fn upload(&self, data: &[u8]) -> Result<String> {
        info!(size = data.len(), "uploading blob to Walrus");

        let url = format!("{}/v1/blobs", self.publisher_url);
        let response = self
            .http
            .put(&url)
            .header("Content-Type", "application/octet-stream")
            .body(data.to_vec())
            .send()
            .await
            .context("sending upload request to Walrus")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            bail!("Walrus upload failed ({}): {}", status, body);
        }

        let body: serde_json::Value = response.json().await.context("parsing upload response")?;

        // Response can be either newlyCreated or alreadyCertified
        let blob_id = body
            .get("newlyCreated")
            .and_then(|v| v.get("blobObject").and_then(|b| b.get("blobId")))
            .or_else(|| body.get("alreadyCertified").and_then(|v| v.get("blobId")))
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("unexpected upload response: {}", body))?;

        debug!(blob_id, "blob uploaded");
        Ok(blob_id.to_string())
    }

    /// Download a blob from Walrus by blob ID.
    pub async fn download(&self, blob_id: &str) -> Result<Vec<u8>> {
        info!(blob_id, "downloading blob from Walrus");

        let url = format!("{}/v1/blobs/{}", self.aggregator_url, blob_id);
        let response = self
            .http
            .get(&url)
            .send()
            .await
            .context("sending download request to Walrus")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            bail!("Walrus download failed ({}): {}", status, body);
        }

        let bytes = response.bytes().await.context("reading blob bytes")?;
        debug!(blob_id, size = bytes.len(), "blob downloaded");
        Ok(bytes.to_vec())
    }
}
