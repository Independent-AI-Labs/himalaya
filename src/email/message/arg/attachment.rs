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
    pub fn wrap_body_with_attachments(&self, body: &str) -> String {
        if self.attachment.is_empty() {
            return body.to_owned();
        }

        let mut mml = String::new();
        mml.push_str("<#multipart type=mixed>\n");
        mml.push_str("<#part type=text/plain>\n");
        mml.push_str(body);
        mml.push_str("\n<#/part>\n");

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
}
