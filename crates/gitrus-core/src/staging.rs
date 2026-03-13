use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::{debug, info};

/// Manages a bare git staging repository used to mirror remote state.
pub struct StagingRepo {
    path: PathBuf,
}

impl StagingRepo {
    /// Open an existing staging repo or initialize a new bare one.
    pub fn open_or_init(path: &Path) -> Result<Self> {
        if !path.join("HEAD").exists() {
            info!(path = %path.display(), "initializing staging repo");
            std::fs::create_dir_all(path)?;
            let output = Command::new("git")
                .args(["init", "--bare"])
                .arg(path)
                .output()
                .context("running git init --bare")?;
            if !output.status.success() {
                bail!(
                    "git init --bare failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Run `git fast-import` on the staging repo with the given stream data.
    pub fn fast_import(&self, stream: &[u8]) -> Result<()> {
        info!("running fast-import on staging repo");
        let mut child = Command::new("git")
            .args(["--git-dir", &self.path.to_string_lossy()])
            .args(["fast-import", "--quiet"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("spawning git fast-import")?;

        use std::io::Write;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(stream)
            .context("writing to fast-import stdin")?;

        let output = child.wait_with_output().context("waiting for fast-import")?;
        if !output.status.success() {
            bail!(
                "git fast-import failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        debug!("fast-import completed");
        Ok(())
    }

    /// Run `git fast-export --all` on the staging repo.
    /// Optionally uses import/export marks files for incremental exports.
    pub fn fast_export(
        &self,
        import_marks: Option<&Path>,
        export_marks: Option<&Path>,
    ) -> Result<Vec<u8>> {
        info!("running fast-export on staging repo");
        let mut args = vec![
            "--git-dir".to_string(),
            self.path.to_string_lossy().to_string(),
            "fast-export".to_string(),
            "--all".to_string(),
        ];

        if let Some(path) = import_marks {
            if path.exists() {
                args.push(format!("--import-marks={}", path.display()));
            }
        }
        if let Some(path) = export_marks {
            args.push(format!("--export-marks={}", path.display()));
        }

        let output = Command::new("git")
            .args(&args)
            .output()
            .context("running git fast-export")?;

        if !output.status.success() {
            bail!(
                "git fast-export failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        debug!(size = output.stdout.len(), "fast-export completed");
        Ok(output.stdout)
    }

    /// Run `git repack -ad` to consolidate objects into pack files.
    pub fn repack(&self) -> Result<()> {
        info!("running git repack on staging repo");
        let output = Command::new("git")
            .args(["--git-dir", &self.path.to_string_lossy()])
            .args(["repack", "-a", "-d"])
            .output()
            .context("running git repack")?;

        if !output.status.success() {
            bail!(
                "git repack failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        debug!("repack completed");
        Ok(())
    }

    /// List all pack files in the staging repo.
    /// Returns pairs of (pack_path, idx_path).
    pub fn list_packs(&self) -> Result<Vec<(PathBuf, PathBuf)>> {
        let pack_dir = self.path.join("objects").join("pack");
        if !pack_dir.exists() {
            return Ok(vec![]);
        }

        let mut packs = Vec::new();
        for entry in std::fs::read_dir(&pack_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("pack") {
                let idx_path = path.with_extension("idx");
                if idx_path.exists() {
                    packs.push((path, idx_path));
                }
            }
        }
        Ok(packs)
    }

    /// Copy a pack + idx file pair into the staging repo's objects/pack directory.
    pub fn install_pack(&self, pack_data: &[u8], idx_data: &[u8], name: &str) -> Result<()> {
        let pack_dir = self.path.join("objects").join("pack");
        std::fs::create_dir_all(&pack_dir)?;

        let pack_path = pack_dir.join(format!("pack-{}.pack", name));
        let idx_path = pack_dir.join(format!("pack-{}.idx", name));

        std::fs::write(&pack_path, pack_data)?;
        std::fs::write(&idx_path, idx_data)?;

        // Verify the pack is valid
        let output = Command::new("git")
            .args(["--git-dir", &self.path.to_string_lossy()])
            .args(["verify-pack", &pack_path.to_string_lossy()])
            .output()
            .context("verifying installed pack")?;

        if !output.status.success() {
            // Clean up invalid pack
            let _ = std::fs::remove_file(&pack_path);
            let _ = std::fs::remove_file(&idx_path);
            bail!(
                "installed pack is invalid: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        debug!(name, "pack installed");
        Ok(())
    }

    /// Set a ref in the staging repo to a specific OID.
    pub fn update_ref(&self, refname: &str, oid_hex: &str) -> Result<()> {
        let output = Command::new("git")
            .args(["--git-dir", &self.path.to_string_lossy()])
            .args(["update-ref", refname, oid_hex])
            .output()
            .context("running git update-ref")?;

        if !output.status.success() {
            bail!(
                "git update-ref {} {} failed: {}",
                refname,
                oid_hex,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        debug!(refname, oid_hex, "ref set in staging repo");
        Ok(())
    }

    /// Read refs from the staging repo.
    pub fn list_refs(&self) -> Result<Vec<(String, String)>> {
        let output = Command::new("git")
            .args(["--git-dir", &self.path.to_string_lossy()])
            .args(["for-each-ref", "--format=%(objectname) %(refname)"])
            .output()
            .context("running git for-each-ref")?;

        if !output.status.success() {
            bail!(
                "git for-each-ref failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let refs: Vec<(String, String)> = stdout
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(2, ' ');
                let oid = parts.next()?;
                let refname = parts.next()?;
                Some((oid.to_string(), refname.to_string()))
            })
            .collect();

        Ok(refs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_import_export_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let repo = StagingRepo::open_or_init(dir.path()).unwrap();

        // Create a minimal fast-import stream
        let stream = b"blob\nmark :1\ndata 6\nhello\n\ncommit refs/heads/main\nmark :2\ncommitter Test User <test@example.com> 1000000000 +0000\ndata 12\ntest commit\nM 100644 :1 file.txt\n";

        repo.fast_import(stream).unwrap();

        // Verify we can read refs
        let refs = repo.list_refs().unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].1, "refs/heads/main");

        // Repack and verify packs exist
        repo.repack().unwrap();
        let packs = repo.list_packs().unwrap();
        assert_eq!(packs.len(), 1);

        // Fast-export and verify content
        let exported = repo.fast_export(None, None).unwrap();
        let exported_str = String::from_utf8_lossy(&exported);
        assert!(exported_str.contains("hello"));
        assert!(exported_str.contains("test commit"));
        assert!(exported_str.contains("file.txt"));
    }

    #[test]
    fn list_packs_empty_repo() {
        let dir = tempfile::tempdir().unwrap();
        let repo = StagingRepo::open_or_init(dir.path()).unwrap();
        let packs = repo.list_packs().unwrap();
        assert!(packs.is_empty());
    }
}
