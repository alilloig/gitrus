use anyhow::{bail, Context, Result};
use serde_json::Value;
use tracing::{debug, info};

use std::process::Command;

use crate::config::Config;

const GAS_BUDGET: &str = "10000000";

/// Represents a ref stored on-chain.
#[derive(Debug, Clone)]
pub struct RefEntry {
    pub name: String,
    pub oid: Vec<u8>,
    pub commit_blob_id: String,
}

/// Represents a pack registered on-chain.
#[derive(Debug, Clone)]
pub struct PackEntry {
    pub sequence: u64,
    pub pack_blob_id: String,
    pub idx_blob_id: String,
    pub num_objects: u64,
}

pub struct SuiClient {
    package_id: String,
}

impl SuiClient {
    pub fn new(config: &Config) -> Self {
        Self {
            package_id: config.sui.package_id.clone(),
        }
    }

    fn check_package_id(&self) -> Result<()> {
        if self.package_id.is_empty() {
            bail!("package_id not configured — run `gitrus config set sui.package_id <id>`");
        }
        Ok(())
    }

    /// Create a new repository on Sui. Returns the repository object ID.
    pub async fn create_repo(&self, name: &str, default_branch: &str) -> Result<String> {
        self.check_package_id()?;
        info!(name, default_branch, "creating repo on Sui");

        let output = sui_call(
            &self.package_id,
            "repository",
            "create_repo",
            &[
                &format!("\"{}\"", name),
                &format!("\"{}\"", default_branch),
            ],
        )?;

        // Find the created Repository object in objectChanges
        let repo_type = format!("{}::repository::Repository", self.package_id);
        let repo_id = output["objectChanges"]
            .as_array()
            .context("missing objectChanges")?
            .iter()
            .find(|c| {
                c["type"] == "created"
                    && c["objectType"].as_str().map_or(false, |t| t.contains(&repo_type))
            })
            .and_then(|c| c["objectId"].as_str())
            .context("could not find created Repository object")?;

        info!(repo_id, "repository created");
        Ok(repo_id.to_string())
    }

    /// Read the Repository object and extract the refs Table UID and packs Table UID.
    /// Returns (refs_table_uid, packs_table_uid, pack_count, default_branch).
    async fn read_repo_metadata(
        &self,
        repo_id: &str,
    ) -> Result<(String, String, u64, String)> {
        let output = sui_object(repo_id)?;

        // The object's dynamic fields include the Table UIDs
        // We need to parse them from the BCS contents of the object.
        // Actually, let's read the object's "content" or "json" representation.
        // The `sui client object` --json output has raw BCS in contents.
        //
        // Alternative approach: use `sui client dynamic-field <repo-id>` to find
        // the Table objects. But Tables store fields on their internal UID, not
        // as dynamic fields of the parent.
        //
        // The Repository struct layout in BCS order:
        //   id: UID (32 bytes)
        //   name: String (uleb128 len + bytes)
        //   owner: address (32 bytes)
        //   default_branch: String (uleb128 len + bytes)
        //   refs: Table<String, RefEntry> (32 bytes = UID)
        //   packs: Table<u64, PackRef> (32 bytes = UID)
        //   pack_count: u64 (8 bytes)
        //   manifest_blob_id: Option<u256> (1 byte tag + optional 32 bytes)
        //
        // Parse the BCS contents to extract the Table UIDs.
        let contents = output["data"]["Move"]["contents"]
            .as_array()
            .context("missing Move contents")?;

        let bytes: Vec<u8> = contents
            .iter()
            .filter_map(|v| v.as_u64().map(|n| n as u8))
            .collect();

        let (refs_uid, packs_uid, pack_count, default_branch) = parse_repository_bcs(&bytes)?;

        Ok((
            format!("0x{}", hex::encode(&refs_uid)),
            format!("0x{}", hex::encode(&packs_uid)),
            pack_count,
            default_branch,
        ))
    }

    /// Read all refs from a repository object on Sui.
    pub async fn list_refs(&self, repo_id: &str) -> Result<Vec<RefEntry>> {
        self.check_package_id()?;
        info!(repo_id, "reading refs from Sui");

        let (refs_table_uid, _, _, _) = self.read_repo_metadata(repo_id).await?;
        let fields = sui_dynamic_fields(&refs_table_uid)?;

        let dynamic_fields = fields["dynamicFields"]
            .as_array()
            .unwrap_or(&Vec::new())
            .clone();

        let mut refs = Vec::new();
        for field in &dynamic_fields {
            let json = &field["fieldObject"]["json"];
            let name = json["name"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let oid_b64 = json["value"]["oid"]
                .as_str()
                .unwrap_or("");
            let commit_blob_u256 = json["value"]["commit_blob_id"]
                .as_str()
                .unwrap_or("0");
            let commit_blob_id = u256_to_blob_id(commit_blob_u256)
                .unwrap_or_else(|_| commit_blob_u256.to_string());

            let oid = base64_decode(oid_b64)?;

            refs.push(RefEntry {
                name,
                oid,
                commit_blob_id,
            });
        }

        debug!(count = refs.len(), "read refs from Sui");
        Ok(refs)
    }

    /// Read all registered packs from a repository object on Sui.
    pub async fn list_packs(&self, repo_id: &str) -> Result<Vec<PackEntry>> {
        self.check_package_id()?;
        info!(repo_id, "reading packs from Sui");

        let (_, packs_table_uid, pack_count, _) = self.read_repo_metadata(repo_id).await?;

        if pack_count == 0 {
            return Ok(vec![]);
        }

        let fields = sui_dynamic_fields(&packs_table_uid)?;
        let dynamic_fields = fields["dynamicFields"]
            .as_array()
            .unwrap_or(&Vec::new())
            .clone();

        let mut packs = Vec::new();
        for (i, field) in dynamic_fields.iter().enumerate() {
            let json = &field["fieldObject"]["json"];
            let pack_blob_u256 = json["value"]["pack_blob_id"]
                .as_str()
                .unwrap_or("0");
            let idx_blob_u256 = json["value"]["idx_blob_id"]
                .as_str()
                .unwrap_or("0");
            let num_objects = json["value"]["num_objects"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);

            let pack_blob_id = u256_to_blob_id(pack_blob_u256)
                .unwrap_or_else(|_| pack_blob_u256.to_string());
            let idx_blob_id = u256_to_blob_id(idx_blob_u256)
                .unwrap_or_else(|_| idx_blob_u256.to_string());

            packs.push(PackEntry {
                sequence: i as u64,
                pack_blob_id,
                idx_blob_id,
                num_objects,
            });
        }

        debug!(count = packs.len(), "read packs from Sui");
        Ok(packs)
    }

    /// Add a new ref to a repository.
    pub async fn add_ref(
        &self,
        repo_id: &str,
        ref_name: &str,
        oid: &[u8],
        commit_blob_id: &str,
    ) -> Result<()> {
        self.check_package_id()?;
        info!(repo_id, ref_name, "adding ref on Sui");

        let oid_arg = format_vector_u8(oid);
        let blob_u256 = blob_id_to_u256(commit_blob_id)?;
        sui_call(
            &self.package_id,
            "repository",
            "add_ref",
            &[
                repo_id,
                &format!("\"{}\"", ref_name),
                &oid_arg,
                &blob_u256,
            ],
        )?;

        Ok(())
    }

    /// Update a ref using CAS (compare-and-swap).
    pub async fn update_ref(
        &self,
        repo_id: &str,
        ref_name: &str,
        old_oid: &[u8],
        new_oid: &[u8],
        commit_blob_id: &str,
    ) -> Result<()> {
        self.check_package_id()?;

        // If old_oid is all zeros, this is a new ref — use add_ref
        if old_oid.iter().all(|&b| b == 0) {
            return self.add_ref(repo_id, ref_name, new_oid, commit_blob_id).await;
        }

        info!(repo_id, ref_name, "updating ref on Sui (CAS)");

        let old_oid_arg = format_vector_u8(old_oid);
        let new_oid_arg = format_vector_u8(new_oid);
        let blob_u256 = blob_id_to_u256(commit_blob_id)?;
        sui_call(
            &self.package_id,
            "repository",
            "update_ref",
            &[
                repo_id,
                &format!("\"{}\"", ref_name),
                &old_oid_arg,
                &new_oid_arg,
                &blob_u256,
            ],
        )?;

        Ok(())
    }

    /// Force-update a ref (skip CAS check).
    pub async fn force_update_ref(
        &self,
        repo_id: &str,
        ref_name: &str,
        new_oid: &[u8],
        commit_blob_id: &str,
    ) -> Result<()> {
        self.check_package_id()?;
        info!(repo_id, ref_name, "force-updating ref on Sui");

        let new_oid_arg = format_vector_u8(new_oid);
        let blob_u256 = blob_id_to_u256(commit_blob_id)?;
        sui_call(
            &self.package_id,
            "repository",
            "force_update_ref",
            &[
                repo_id,
                &format!("\"{}\"", ref_name),
                &new_oid_arg,
                &blob_u256,
            ],
        )?;

        Ok(())
    }

    /// Register a pack on a repository.
    pub async fn register_pack(
        &self,
        repo_id: &str,
        pack_blob_id: &str,
        idx_blob_id: &str,
        num_objects: u64,
    ) -> Result<()> {
        self.check_package_id()?;
        info!(repo_id, "registering pack on Sui");

        let pack_u256 = blob_id_to_u256(pack_blob_id)?;
        let idx_u256 = blob_id_to_u256(idx_blob_id)?;

        sui_call(
            &self.package_id,
            "packs",
            "register_pack",
            &[
                repo_id,
                &pack_u256,
                &idx_u256,
                &num_objects.to_string(),
            ],
        )?;

        Ok(())
    }

    /// Query owned objects to find repositories.
    pub async fn list_owned_repos(&self) -> Result<Vec<(String, String)>> {
        self.check_package_id()?;
        let repo_type = format!("{}::repository::Repository", self.package_id);

        let output = Command::new("sui")
            .args(["client", "objects", "--json"])
            .output()
            .context("running sui client objects")?;

        if !output.status.success() {
            bail!(
                "sui client objects failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let objects: Value =
            serde_json::from_slice(&output.stdout).context("parsing sui client objects output")?;

        let mut repos = Vec::new();
        if let Some(arr) = objects.as_array() {
            for obj in arr {
                let obj_type = obj["objectType"].as_str().unwrap_or("");
                if obj_type.contains(&repo_type) {
                    let id = obj["objectId"].as_str().unwrap_or("").to_string();
                    repos.push((id, String::new())); // Name requires reading the object
                }
            }
        }

        Ok(repos)
    }
}

// === Helper functions ===

/// Execute a Move call via `sui client call --json`.
fn sui_call(package_id: &str, module: &str, function: &str, args: &[&str]) -> Result<Value> {
    let mut cmd = Command::new("sui");
    cmd.args([
        "client",
        "call",
        "--package",
        package_id,
        "--module",
        module,
        "--function",
        function,
        "--gas-budget",
        GAS_BUDGET,
        "--json",
    ]);

    if !args.is_empty() {
        cmd.arg("--args");
        for arg in args {
            cmd.arg(arg);
        }
    }

    debug!(module, function, "executing sui client call");

    let output = cmd.output().context("running sui client call")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("sui client call {module}::{function} failed: {stderr}");
    }

    let result: Value =
        serde_json::from_slice(&output.stdout).context("parsing sui call response")?;

    let status = result["effects"]["status"]["status"]
        .as_str()
        .unwrap_or("unknown");
    if status != "success" {
        let error = &result["effects"]["status"];
        bail!("transaction failed: {error}");
    }

    Ok(result)
}

/// Read a Sui object via `sui client object --json`.
fn sui_object(object_id: &str) -> Result<Value> {
    let output = Command::new("sui")
        .args(["client", "object", object_id, "--json"])
        .output()
        .context("running sui client object")?;

    if !output.status.success() {
        bail!(
            "sui client object failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    serde_json::from_slice(&output.stdout).context("parsing object response")
}

/// Read dynamic fields of a Sui object via `sui client dynamic-field --json`.
fn sui_dynamic_fields(object_id: &str) -> Result<Value> {
    let output = Command::new("sui")
        .args(["client", "dynamic-field", object_id, "--json"])
        .output()
        .context("running sui client dynamic-field")?;

    if !output.status.success() {
        bail!(
            "sui client dynamic-field failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    serde_json::from_slice(&output.stdout).context("parsing dynamic-field response")
}

/// Format a byte slice as a Sui CLI vector<u8> argument: [b1,b2,b3,...].
fn format_vector_u8(bytes: &[u8]) -> String {
    let inner: Vec<String> = bytes.iter().map(|b| b.to_string()).collect();
    format!("[{}]", inner.join(","))
}

/// Decode a base64-encoded string to bytes.
fn base64_decode(input: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(input)
        .context("base64 decode failed")
}

/// Convert a Walrus blob ID (base64url-encoded, 32 bytes) to a hex u256 string
/// for the Sui CLI (`0x` prefix).
fn blob_id_to_u256(blob_id: &str) -> Result<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(blob_id)
        .context("decoding blob ID from base64url")?;
    Ok(format!("0x{}", hex::encode(&bytes)))
}

/// Convert a u256 decimal string (from Sui JSON) back to a Walrus base64url blob ID.
fn u256_to_blob_id(decimal_str: &str) -> Result<String> {
    use base64::Engine;
    let mut digits: Vec<u8> = decimal_str.bytes().map(|b| b - b'0').collect();
    let mut result = [0u8; 32];

    for i in (0..32).rev() {
        let mut rem = 0u16;
        let mut new_digits = Vec::new();
        let mut leading = true;
        for &d in &digits {
            let val = rem * 10 + d as u16;
            let q = val / 256;
            rem = val % 256;
            if q != 0 || !leading {
                new_digits.push(q as u8);
                leading = false;
            }
        }
        result[i] = rem as u8;
        digits = if new_digits.is_empty() { vec![0] } else { new_digits };
    }

    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(result))
}

/// Parse BCS-encoded Repository contents to extract Table UIDs and metadata.
///
/// BCS layout:
///   id: 32 bytes (UID)
///   name: uleb128 length + bytes (String)
///   owner: 32 bytes (address)
///   default_branch: uleb128 length + bytes (String)
///   refs: 40 bytes (Table = UID(32) + size(u64 LE))
///   packs: 40 bytes (Table = UID(32) + size(u64 LE))
///   pack_count: 8 bytes (u64, little-endian)
///   manifest_blob_id: 1 byte tag + optional 32 bytes (Option<u256>)
fn parse_repository_bcs(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>, u64, String)> {
    let mut pos = 0;

    // Skip id (32 bytes)
    if data.len() < 32 {
        bail!("BCS data too short for UID");
    }
    pos += 32;

    // Read name (String = uleb128 len + bytes)
    let (_, name_end) = read_bcs_string(data, pos)?;
    pos = name_end;

    // Skip owner (32 bytes)
    pos += 32;

    // Read default_branch
    let (default_branch, branch_end) = read_bcs_string(data, pos)?;
    pos = branch_end;

    // Read refs Table: UID (32 bytes) + size (8 bytes)
    if pos + 40 > data.len() {
        bail!("BCS data too short for refs Table");
    }
    let refs_uid = data[pos..pos + 32].to_vec();
    pos += 40; // skip UID + size

    // Read packs Table: UID (32 bytes) + size (8 bytes)
    if pos + 40 > data.len() {
        bail!("BCS data too short for packs Table");
    }
    let packs_uid = data[pos..pos + 32].to_vec();
    pos += 40; // skip UID + size

    // Read pack_count (u64 little-endian)
    if pos + 8 > data.len() {
        bail!("BCS data too short for pack_count");
    }
    let pack_count = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());

    Ok((refs_uid, packs_uid, pack_count, default_branch))
}

/// Read a BCS-encoded String (uleb128 length prefix + UTF-8 bytes).
/// Returns (string, end_position).
fn read_bcs_string(data: &[u8], start: usize) -> Result<(String, usize)> {
    let mut pos = start;
    let mut len: usize = 0;
    let mut shift = 0;

    // Read ULEB128 length
    loop {
        if pos >= data.len() {
            bail!("unexpected end of BCS data reading string length");
        }
        let byte = data[pos];
        pos += 1;
        len |= ((byte & 0x7f) as usize) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
    }

    if pos + len > data.len() {
        bail!("BCS string length exceeds data");
    }

    let s = String::from_utf8(data[pos..pos + len].to_vec())
        .context("invalid UTF-8 in BCS string")?;

    Ok((s, pos + len))
}
