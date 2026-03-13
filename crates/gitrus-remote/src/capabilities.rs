use anyhow::Result;
use std::io::Write;

/// Respond to the `capabilities` command.
///
/// We advertise `import` and `export` which tells git to use the
/// fast-import/fast-export streaming protocol.
///
/// The refspec maps remote refs (refs/heads/*, refs/tags/*) to a
/// local tracking namespace (refs/walrus/<remote>/heads/*, etc.).
/// Using a distinct namespace is critical — an identity mapping like
/// refs/heads/*:refs/heads/* causes git to think the remote already
/// has all local refs, producing empty fast-export streams.
pub fn handle(out: &mut impl Write, remote_name: &str) -> Result<()> {
    writeln!(out, "import")?;
    writeln!(out, "export")?;
    writeln!(out, "refspec refs/heads/*:refs/walrus/{remote_name}/heads/*")?;
    writeln!(out, "refspec refs/tags/*:refs/walrus/{remote_name}/tags/*")?;
    writeln!(out)?; // empty line terminates capabilities
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_output() {
        let mut buf = Vec::new();
        handle(&mut buf, "origin").unwrap();
        let output = String::from_utf8(buf).unwrap();
        assert!(output.contains("import"));
        assert!(output.contains("export"));
        assert!(output.contains("refspec refs/heads/*:refs/walrus/origin/heads/*"));
        assert!(output.contains("refspec refs/tags/*:refs/walrus/origin/tags/*"));
        assert!(output.ends_with('\n'));
    }
}
