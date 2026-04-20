use std::path::PathBuf;

use clap::Parser;

/// Attachment flags for scripting UX. Auto-generates MML internally.
#[derive(Debug, Default, Parser)]
pub struct AttachmentArgs {
    /// Attach file(s). Repeatable. Auto-generates MML multipart.
    #[arg(long, short = 'A', value_name = "PATH")]
    pub attachment: Vec<PathBuf>,
}

impl AttachmentArgs {
    /// Wrap body text with MML multipart and attachment parts.
    /// If no attachments, returns body unchanged.
    ///
    /// The body is auto-detected as pre-wrapped MML when its first
    /// non-whitespace chars open a `<#part>` or `<#multipart>` tag — in
    /// that case we trust the caller to have declared the content type
    /// (e.g. `<#part type=text/html>`) and splice the attachments into
    /// the outer multipart without adding a redundant text/plain shim.
    pub fn wrap_body_with_attachments(&self, body: &str) -> String {
        if self.attachment.is_empty() {
            return body.to_owned();
        }

        let trimmed = body.trim_start();
        let body_is_pre_wrapped =
            trimmed.starts_with("<#part") || trimmed.starts_with("<#multipart");

        let mut mml = String::new();
        mml.push_str("<#multipart type=mixed>\n");
        if body_is_pre_wrapped {
            // The template already emitted its own <#part ...> block with
            // the correct content type and closing tag. Insert it verbatim.
            mml.push_str(body);
            if !body.ends_with('\n') {
                mml.push('\n');
            }
        } else {
            mml.push_str("<#part type=text/plain>\n");
            mml.push_str(body);
            mml.push_str("\n<#/part>\n");
        }

        for path in &self.attachment {
            let path_str = path.display();
            mml.push_str(&format!("<#part filename={path_str}><#/part>\n"));
        }

        mml.push_str("<#/multipart>");
        mml
    }

    /// Validate all attachment paths exist.
    pub fn validate(&self) -> Result<(), String> {
        for path in &self.attachment {
            if !path.exists() {
                return Err(format!("attachment not found: {}", path.display()));
            }
            if !path.is_file() {
                return Err(format!("attachment is not a file: {}", path.display()));
            }
        }
        Ok(())
    }

    /// Validate that every attachment is contained within one of the supplied
    /// allow-list roots *after* canonicalisation (symlinks followed). This is
    /// the SPEC-MAIL §8 mitigation for path-traversal and sensitive-file
    /// exfiltration (e.g. `/etc/shadow`, `~/.ssh/id_rsa`).
    ///
    /// Paths that do not exist, are not files, contain `..`, or resolve
    /// outside every allow-list root are rejected.
    pub fn validate_with_allowlist(
        &self,
        allowed_roots: &[PathBuf],
    ) -> Result<(), String> {
        if allowed_roots.is_empty() {
            return Err("attachment allow-list is empty".to_owned());
        }
        // Syntactic traversal check runs *before* existence checks so that
        // audit logs capture the raw attacker-supplied path, not the file
        // the canonicalised resolution points at.
        for path in &self.attachment {
            if path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(format!(
                    "attachment contains '..' (path traversal): {}",
                    path.display()
                ));
            }
        }
        self.validate()?;
        let canon_roots: Vec<PathBuf> = allowed_roots
            .iter()
            .filter_map(|r| std::fs::canonicalize(r).ok())
            .collect();
        for path in &self.attachment {
            let canon = std::fs::canonicalize(path).map_err(|e| {
                format!("attachment not resolvable {}: {e}", path.display())
            })?;
            let ok = canon_roots.iter().any(|root| canon.starts_with(root));
            if !ok {
                return Err(format!(
                    "attachment outside allow-list: {}",
                    canon.display()
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_no_attachments_returns_body() {
        let args = AttachmentArgs::default();
        assert_eq!(args.wrap_body_with_attachments("hello"), "hello");
    }

    #[test]
    fn test_single_attachment_wraps_body() {
        let args = AttachmentArgs {
            attachment: vec![PathBuf::from("/tmp/report.pdf")],
        };
        let result = args.wrap_body_with_attachments("hello");
        assert!(result.contains("<#multipart type=mixed>"));
        assert!(result.contains("<#part type=text/plain>"));
        assert!(result.contains("hello"));
        assert!(result.contains("<#part filename=/tmp/report.pdf><#/part>"));
        assert!(result.contains("<#/multipart>"));
    }

    #[test]
    fn test_multiple_attachments() {
        let args = AttachmentArgs {
            attachment: vec![
                PathBuf::from("/tmp/a.pdf"),
                PathBuf::from("/tmp/b.csv"),
            ],
        };
        let result = args.wrap_body_with_attachments("body");
        assert!(result.contains("filename=/tmp/a.pdf"));
        assert!(result.contains("filename=/tmp/b.csv"));
    }

    #[test]
    fn test_validate_missing_file() {
        let args = AttachmentArgs {
            attachment: vec![PathBuf::from("/nonexistent/file.pdf")],
        };
        assert!(args.validate().is_err());
    }

    #[test]
    fn test_validate_existing_file() {
        let dir = std::env::temp_dir().join("himalaya_test_attachment");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test.txt");
        let mut f = std::fs::File::create(&file).unwrap();
        f.write_all(b"test").unwrap();

        let args = AttachmentArgs {
            attachment: vec![file.clone()],
        };
        assert!(args.validate().is_ok());

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn test_validate_directory_rejected() {
        let dir = std::env::temp_dir().join("himalaya_test_dir_attach");
        let _ = std::fs::create_dir_all(&dir);

        let args = AttachmentArgs {
            attachment: vec![dir.clone()],
        };
        assert!(args.validate().is_err());

        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn test_validate_empty_is_ok() {
        assert!(AttachmentArgs::default().validate().is_ok());
    }

    // SPEC-MAIL §8: attachment path traversal. The allow-list helper must
    // reject paths that resolve outside every configured root and paths that
    // smuggle `..` components, even if those components would otherwise
    // collapse under canonicalisation.
    fn allowlist_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "himalaya_allow_{label}_{:?}",
            std::thread::current().id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn test_validate_allowlist_accepts_inside_root() {
        let root = allowlist_dir("ok");
        let file = root.join("ok.txt");
        std::fs::write(&file, b"data").unwrap();
        let args = AttachmentArgs { attachment: vec![file.clone()] };
        assert!(args.validate_with_allowlist(std::slice::from_ref(&root)).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_validate_allowlist_rejects_outside_root() {
        let root = allowlist_dir("outside");
        let other = allowlist_dir("outside_other");
        let file = other.join("secret.txt");
        std::fs::write(&file, b"data").unwrap();
        let args = AttachmentArgs { attachment: vec![file.clone()] };
        let err = args
            .validate_with_allowlist(std::slice::from_ref(&root))
            .unwrap_err();
        assert!(err.contains("outside allow-list"), "got: {err}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn test_validate_allowlist_rejects_parent_dir_component() {
        let root = allowlist_dir("traversal");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let file = nested.join("f.txt");
        std::fs::write(&file, b"data").unwrap();
        // Build a path using `..` to step back out of nested/. Canonicalise
        // would collapse it, but validate_with_allowlist rejects the `..`
        // component first — audit logs must see what was attempted.
        let sneaky = nested.join("..").join("f.txt");
        let args = AttachmentArgs { attachment: vec![sneaky] };
        let err = args
            .validate_with_allowlist(std::slice::from_ref(&root))
            .unwrap_err();
        assert!(err.contains("path traversal"), "got: {err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_validate_allowlist_empty_allowlist_rejected() {
        let dir = allowlist_dir("empty_allow");
        let file = dir.join("f.txt");
        std::fs::write(&file, b"d").unwrap();
        let args = AttachmentArgs { attachment: vec![file.clone()] };
        assert!(args.validate_with_allowlist(&[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_allowlist_absolute_outside_project_rejected() {
        // /etc is the canonical "must never be attached" root. An empty
        // allow-list (supplied as project root = a temp dir) must block it.
        let root = allowlist_dir("etc_guard");
        let args = AttachmentArgs {
            attachment: vec![PathBuf::from("/etc/hostname")],
        };
        // /etc/hostname exists on Linux; if not, skip to avoid flake.
        if !std::path::Path::new("/etc/hostname").exists() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let err = args
            .validate_with_allowlist(std::slice::from_ref(&root))
            .unwrap_err();
        assert!(err.contains("outside allow-list"), "got: {err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
