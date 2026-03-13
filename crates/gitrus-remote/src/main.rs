use anyhow::{bail, Result};
use std::io::{self, Read};
use tracing::debug;

mod capabilities;
mod export;
mod import;
mod list;

/// Read a single line from stdin one byte at a time.
/// This avoids buffering ahead, which is critical: when the `export`
/// command fires, `git fast-import` must inherit stdin directly and
/// read the binary fast-import stream itself. Any buffering would
/// steal bytes from that stream.
fn read_line_unbuffered(stdin: &mut impl Read) -> Result<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stdin.read(&mut byte)?;
        if n == 0 {
            break; // EOF
        }
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
    }
    Ok(String::from_utf8(line)?)
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("git_remote_walrus=debug".parse()?),
        )
        .with_writer(io::stderr)
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        bail!("usage: git-remote-walrus <remote-name> <url>");
    }

    let remote_name = &args[1];
    let url = &args[2];

    debug!(url, "git-remote-walrus started");

    // Parse repo ID from walrus://<repo-id> URL
    let repo_id = url
        .strip_prefix("walrus://")
        .unwrap_or(url)
        .to_string();

    let mut stdin = io::stdin();
    let stdout = io::stdout();
    let mut stdout = stdout.lock();

    loop {
        let line = read_line_unbuffered(&mut stdin)?;
        let trimmed = line.trim().to_string();

        if trimmed.is_empty() {
            // Could be batch terminator or EOF (empty read)
            if line.is_empty() {
                break; // EOF — read_line_unbuffered returned empty
            }
            continue; // blank line = batch terminator
        }

        debug!(cmd = %trimmed, "received command");

        match trimmed.split_whitespace().next().unwrap_or("") {
            "capabilities" => {
                capabilities::handle(&mut stdout, remote_name)?;
            }
            "list" => {
                let for_push = trimmed.contains("for-push");
                list::handle(&mut stdout, &repo_id, for_push)?;
            }
            "import" => {
                // Collect all import refs (git may send multiple before blank line)
                let first_ref = trimmed
                    .strip_prefix("import ")
                    .unwrap_or("")
                    .to_string();
                let mut refs_to_import = vec![first_ref];

                loop {
                    let next = read_line_unbuffered(&mut stdin)?;
                    let next_trimmed = next.trim();
                    if next_trimmed.is_empty() {
                        break;
                    }
                    if let Some(refname) = next_trimmed.strip_prefix("import ") {
                        refs_to_import.push(refname.to_string());
                    }
                }

                import::handle(&mut stdout, &repo_id, &refs_to_import, remote_name)?;
            }
            "export" => {
                export::handle(&mut stdout, &repo_id)?;
            }
            "" => break,
            other => {
                debug!(cmd = other, "unknown command");
                bail!("unknown command: {}", other);
            }
        }
    }

    debug!("git-remote-walrus finished");
    Ok(())
}
