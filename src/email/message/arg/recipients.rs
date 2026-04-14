use clap::Parser;

/// Dedicated recipient and subject flags for scripting UX.
#[derive(Debug, Default, Parser)]
pub struct RecipientArgs {
    /// Primary recipient(s). Repeatable.
    #[arg(long, short = 't', value_name = "ADDR")]
    pub to: Vec<String>,

    /// Carbon copy recipient(s). Repeatable.
    #[arg(long, value_name = "ADDR")]
    pub cc: Vec<String>,

    /// Blind carbon copy recipient(s). Repeatable.
    #[arg(long, value_name = "ADDR")]
    pub bcc: Vec<String>,

    /// Email subject line.
    #[arg(long, short = 's', value_name = "TEXT")]
    pub subject: Option<String>,
}

impl RecipientArgs {
    /// Convert into a vec of (key, value) header tuples, compatible with HeaderRawArgs.
    pub fn into_headers(self) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        if !self.to.is_empty() {
            headers.push(("To".to_owned(), self.to.join(", ")));
        }
        if !self.cc.is_empty() {
            headers.push(("Cc".to_owned(), self.cc.join(", ")));
        }
        if !self.bcc.is_empty() {
            headers.push(("Bcc".to_owned(), self.bcc.join(", ")));
        }
        if let Some(subject) = self.subject {
            headers.push(("Subject".to_owned(), subject));
        }
        headers
    }

    /// Check if any recipients were specified.
    pub fn has_recipients(&self) -> bool {
        !self.to.is_empty() || !self.cc.is_empty() || !self.bcc.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_recipients_no_headers() {
        let args = RecipientArgs::default();
        assert!(args.into_headers().is_empty());
    }

    #[test]
    fn test_single_to() {
        let args = RecipientArgs {
            to: vec!["alice@example.com".into()],
            ..Default::default()
        };
        let headers = args.into_headers();
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0], ("To".into(), "alice@example.com".into()));
    }

    #[test]
    fn test_multiple_to() {
        let args = RecipientArgs {
            to: vec!["alice@example.com".into(), "bob@example.com".into()],
            ..Default::default()
        };
        let headers = args.into_headers();
        assert_eq!(headers[0].1, "alice@example.com, bob@example.com");
    }

    #[test]
    fn test_all_fields() {
        let args = RecipientArgs {
            to: vec!["to@x.com".into()],
            cc: vec!["cc@x.com".into()],
            bcc: vec!["bcc@x.com".into()],
            subject: Some("Test Subject".into()),
        };
        let headers = args.into_headers();
        assert_eq!(headers.len(), 4);
        assert_eq!(headers[0].0, "To");
        assert_eq!(headers[1].0, "Cc");
        assert_eq!(headers[2].0, "Bcc");
        assert_eq!(headers[3], ("Subject".into(), "Test Subject".into()));
    }

    #[test]
    fn test_has_recipients_empty() {
        assert!(!RecipientArgs::default().has_recipients());
    }

    #[test]
    fn test_has_recipients_to() {
        let args = RecipientArgs {
            to: vec!["a@b.com".into()],
            ..Default::default()
        };
        assert!(args.has_recipients());
    }

    #[test]
    fn test_has_recipients_bcc_only() {
        let args = RecipientArgs {
            bcc: vec!["a@b.com".into()],
            ..Default::default()
        };
        assert!(args.has_recipients());
    }

    #[test]
    fn test_subject_only_no_recipients() {
        let args = RecipientArgs {
            subject: Some("Hi".into()),
            ..Default::default()
        };
        assert!(!args.has_recipients());
        let headers = args.into_headers();
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].0, "Subject");
    }
}
