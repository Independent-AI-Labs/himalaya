use std::{fmt, sync::Arc, time::Duration};

use clap::Parser;
use color_eyre::{eyre::eyre, Result};
use email::{
    backend::feature::BackendFeatureSource,
    config::Config,
    envelope::list::ListEnvelopesOptions,
};
use mml::MmlCompilerBuilder;
use pimalaya_tui::{
    himalaya::backend::BackendBuilder,
    terminal::{cli::printer::Printer, config::TomlConfig as _},
};
use serde::Serialize;
use tokio::time::Instant;
use tracing::info;

use crate::{
    account::arg::name::AccountNameFlag,
    config::TomlConfig,
    email::message::arg::{
        attachment::AttachmentArgs, body::MessageRawBodyArg, header::HeaderRawArgs,
        recipients::RecipientArgs,
    },
    folder::arg::name::FolderNameOptionalFlag,
};

/// Send a message and block until a reply is received.
///
/// This command sends a message, then polls the specified folder for
/// an incoming reply that references the sent message via the
/// In-Reply-To header. Once a reply is found, its contents are
/// printed and the command exits.
#[derive(Debug, Parser)]
pub struct SendBlockCommand {
    #[command(flatten)]
    pub headers: HeaderRawArgs,

    #[command(flatten)]
    pub recipients: RecipientArgs,

    #[command(flatten)]
    pub attachments: AttachmentArgs,

    #[command(flatten)]
    pub body: MessageRawBodyArg,

    #[command(flatten)]
    pub account: AccountNameFlag,

    #[command(flatten)]
    pub folder: FolderNameOptionalFlag,

    /// Maximum time to wait for reply, in seconds.
    #[arg(long, default_value = "300", value_name = "SECONDS")]
    pub timeout: u64,

    /// Polling interval, in seconds.
    #[arg(long, default_value = "10", value_name = "SECONDS")]
    pub poll_interval: u64,
}

impl SendBlockCommand {
    pub async fn execute(self, printer: &mut impl Printer, config: &TomlConfig) -> Result<()> {
        info!("executing send-block command");

        if !self.recipients.has_recipients() {
            return Err(eyre!("no recipients specified (use --to, --cc, or --bcc)"));
        }

        self.attachments.validate().map_err(|e| eyre!("{e}"))?;

        let timeout = self.timeout;
        let poll_interval = self.poll_interval;
        let folder = self.folder.name.clone();

        let (toml_account_config, account_config) = config
            .clone()
            .into_account_configs(self.account.name.as_deref(), |c: &Config, name| {
                c.account(name).ok()
            })?;

        let account_config = Arc::new(account_config);

        let backend = BackendBuilder::new(
            Arc::new(toml_account_config),
            account_config.clone(),
            |builder| {
                builder
                    .without_features()
                    .with_add_message(BackendFeatureSource::Context)
                    .with_send_message(BackendFeatureSource::Context)
                    .with_list_envelopes(BackendFeatureSource::Context)
                    .with_peek_messages(BackendFeatureSource::Context)
            },
        )
        .build()
        .await?;

        // Assemble MML template from recipients + headers + body + attachments.
        let recipient_headers = self.recipients.into_headers();
        let mut all_headers = recipient_headers;
        all_headers.extend(self.headers.raw);

        let body_text = self.body.raw();
        let body_with_attachments = self.attachments.wrap_body_with_attachments(&body_text);

        let mml = assemble_mml(&all_headers, &body_with_attachments);

        // Compile MML to MIME.
        let mime = MmlCompilerBuilder::new()
            .build(&mml)?
            .compile()
            .await?
            .into_vec()?;

        // Extract the Message-ID from compiled MIME bytes.
        let sent_message_id = extract_message_id(&mime)
            .ok_or_else(|| eyre!("compiled message has no Message-ID header"))?;
        info!("sent message-id: {sent_message_id}");

        // Send the message.
        backend.send_message_then_save_copy(&mime).await?;
        info!("message sent, polling for reply");

        // Poll for a reply.
        let deadline = Instant::now() + Duration::from_secs(timeout);
        loop {
            if Instant::now() > deadline {
                return Err(eyre!("timeout: no reply received after {timeout}s"));
            }

            tokio::time::sleep(Duration::from_secs(poll_interval)).await;

            let opts = ListEnvelopesOptions {
                page: 0,
                page_size: 50,
                query: None,
            };
            let envelopes = backend.list_envelopes(&folder, opts).await?;

            // For each recent envelope, peek at its raw message to check
            // the In-Reply-To header against our sent Message-ID.
            for envelope in envelopes.iter() {
                let id: usize = match envelope.id.parse() {
                    Ok(id) => id,
                    Err(_) => continue,
                };

                let msgs = match backend.peek_messages(&folder, &[id]).await {
                    Ok(msgs) => msgs,
                    Err(_) => continue,
                };

                let msg = match msgs.first() {
                    Some(msg) => msg,
                    None => continue,
                };

                // Check In-Reply-To header from the raw message bytes.
                let raw_bytes = match msg.raw() {
                    Ok(bytes) => bytes,
                    Err(_) => continue,
                };

                if !is_reply_to(raw_bytes, &sent_message_id) {
                    continue;
                }
                let in_reply_to = extract_in_reply_to(raw_bytes).unwrap_or_default();

                info!("found reply envelope id={}", envelope.id);

                // Extract body text from the reply.
                let body = msg
                    .to_read_tpl(&account_config, |tpl| tpl.with_hide_all_headers())
                    .await
                    .map(|t| t.to_string())
                    .unwrap_or_default();

                let reply_message_id =
                    extract_message_id(raw_bytes).unwrap_or_default();

                let reply = SendBlockReply {
                    from: envelope_from_display(envelope),
                    subject: envelope.subject.clone(),
                    date: envelope.date.clone(),
                    body,
                    message_id: reply_message_id,
                    in_reply_to,
                };

                return printer.out(reply);
            }
        }
    }
}

/// Build a display string from an envelope's From field.
fn envelope_from_display(envelope: &pimalaya_tui::himalaya::config::Envelope) -> String {
    match &envelope.from.name {
        Some(name) => format!("{name} <{}>", envelope.from.addr),
        None => envelope.from.addr.clone(),
    }
}

/// Assemble an MML template string from headers and body.
pub(crate) fn assemble_mml(headers: &[(String, String)], body: &str) -> String {
    let mut mml = String::new();
    for (key, value) in headers {
        mml.push_str(&format!("{key}: {value}\n"));
    }
    mml.push('\n');
    mml.push_str(body);
    mml
}

/// Extract the Message-ID header value from RFC 2822 message bytes.
pub(crate) fn extract_message_id(msg: &[u8]) -> Option<String> {
    extract_header(msg, "message-id")
}

/// Extract the In-Reply-To header value from RFC 2822 message bytes.
pub(crate) fn extract_in_reply_to(msg: &[u8]) -> Option<String> {
    extract_header(msg, "in-reply-to")
}

/// Extract a header value by name (case-insensitive) from RFC 2822 bytes.
fn extract_header(msg: &[u8], header_name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(msg);
    let prefix = format!("{header_name}:");
    for line in text.lines() {
        if line.to_lowercase().starts_with(&prefix) {
            return Some(line.split_once(':')?.1.trim().to_owned());
        }
    }
    None
}

/// Does this raw RFC 2822 message reply to the given Message-ID?
///
/// Threading must key on `In-Reply-To` **only** — matching on subject alone is
/// unsafe (v1 did that; see SPEC-MAIL §8). This is the regression seam the
/// tests exercise.
pub(crate) fn is_reply_to(raw_reply: &[u8], sent_message_id: &str) -> bool {
    match extract_in_reply_to(raw_reply) {
        Some(irt) => irt == sent_message_id,
        None => false,
    }
}

/// The reply received after a send-block operation.
#[derive(Debug, Serialize)]
pub struct SendBlockReply {
    pub from: String,
    pub subject: String,
    pub date: String,
    pub body: String,
    pub message_id: String,
    pub in_reply_to: String,
}

impl fmt::Display for SendBlockReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Reply received!")?;
        writeln!(f, "From: {}", self.from)?;
        writeln!(f, "Subject: {}", self.subject)?;
        writeln!(f, "Date: {}", self.date)?;
        writeln!(f, "---")?;
        write!(f, "{}", self.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_message_id_standard() {
        let msg = b"From: alice@example.com\r\nMessage-ID: <abc123@example.com>\r\nSubject: Hi\r\n\r\nBody";
        assert_eq!(
            extract_message_id(msg),
            Some("<abc123@example.com>".to_owned())
        );
    }

    #[test]
    fn test_extract_message_id_lowercase() {
        let msg = b"from: alice@example.com\r\nmessage-id: <low@example.com>\r\n\r\nBody";
        assert_eq!(
            extract_message_id(msg),
            Some("<low@example.com>".to_owned())
        );
    }

    #[test]
    fn test_extract_message_id_mixed_case() {
        let msg = b"Message-Id: <mixed@example.com>\r\n\r\nBody";
        assert_eq!(
            extract_message_id(msg),
            Some("<mixed@example.com>".to_owned())
        );
    }

    #[test]
    fn test_extract_message_id_missing() {
        let msg = b"From: alice@example.com\r\nSubject: Hi\r\n\r\nBody";
        assert_eq!(extract_message_id(msg), None);
    }

    #[test]
    fn test_extract_message_id_with_spaces() {
        let msg = b"Message-ID:   <spaced@example.com>  \r\n\r\n";
        assert_eq!(
            extract_message_id(msg),
            Some("<spaced@example.com>".to_owned())
        );
    }

    #[test]
    fn test_extract_in_reply_to() {
        let msg = b"From: bob@x.com\r\nIn-Reply-To: <orig@x.com>\r\n\r\nReply body";
        assert_eq!(
            extract_in_reply_to(msg),
            Some("<orig@x.com>".to_owned())
        );
    }

    #[test]
    fn test_extract_in_reply_to_missing() {
        let msg = b"From: bob@x.com\r\nSubject: Hi\r\n\r\nBody";
        assert_eq!(extract_in_reply_to(msg), None);
    }

    #[test]
    fn test_assemble_mml_basic() {
        let headers = vec![
            ("To".to_owned(), "bob@example.com".to_owned()),
            ("Subject".to_owned(), "Hello".to_owned()),
        ];
        let mml = assemble_mml(&headers, "Hi Bob!");
        assert_eq!(mml, "To: bob@example.com\nSubject: Hello\n\nHi Bob!");
    }

    #[test]
    fn test_assemble_mml_no_headers() {
        let mml = assemble_mml(&[], "Just a body");
        assert_eq!(mml, "\nJust a body");
    }

    #[test]
    fn test_assemble_mml_with_attachments() {
        let headers = vec![("To".to_owned(), "bob@example.com".to_owned())];
        let body = "<#multipart type=mixed>\n<#part type=text/plain>\nHello\n<#/part>\n<#part filename=/tmp/a.pdf><#/part>\n<#/multipart>";
        let mml = assemble_mml(&headers, body);
        assert!(mml.starts_with("To: bob@example.com\n\n"));
        assert!(mml.contains("<#multipart type=mixed>"));
    }

    #[test]
    fn test_send_block_reply_display() {
        let reply = SendBlockReply {
            from: "Alice <alice@example.com>".to_owned(),
            subject: "Re: Hello".to_owned(),
            date: "Mon, 01 Jan 2024 00:00:00 +0000".to_owned(),
            body: "Thanks for your message!".to_owned(),
            message_id: "<reply@example.com>".to_owned(),
            in_reply_to: "<original@example.com>".to_owned(),
        };
        let output = reply.to_string();
        assert!(output.contains("Reply received!"));
        assert!(output.contains("From: Alice <alice@example.com>"));
        assert!(output.contains("Subject: Re: Hello"));
        assert!(output.contains("Date: Mon, 01 Jan 2024 00:00:00 +0000"));
        assert!(output.contains("---"));
        assert!(output.contains("Thanks for your message!"));
    }

    #[test]
    fn test_send_block_reply_serialize() {
        let reply = SendBlockReply {
            from: "Alice <alice@example.com>".to_owned(),
            subject: "Re: Hello".to_owned(),
            date: "Mon, 01 Jan 2024 00:00:00 +0000".to_owned(),
            body: "Thanks!".to_owned(),
            message_id: "<reply@example.com>".to_owned(),
            in_reply_to: "<original@example.com>".to_owned(),
        };
        let json = serde_json::to_value(&reply).unwrap();
        assert_eq!(json["from"], "Alice <alice@example.com>");
        assert_eq!(json["subject"], "Re: Hello");
        assert_eq!(json["body"], "Thanks!");
        assert_eq!(json["message_id"], "<reply@example.com>");
        assert_eq!(json["in_reply_to"], "<original@example.com>");
    }

    #[test]
    fn test_send_block_reply_empty_body() {
        let reply = SendBlockReply {
            from: "Bob <bob@example.com>".to_owned(),
            subject: "Re: Test".to_owned(),
            date: "Tue, 02 Jan 2024 12:00:00 +0000".to_owned(),
            body: String::new(),
            message_id: "<r2@example.com>".to_owned(),
            in_reply_to: "<o2@example.com>".to_owned(),
        };
        let output = reply.to_string();
        assert!(output.contains("---\n"));
    }

    #[test]
    fn test_extract_header_case_insensitive() {
        let msg = b"MESSAGE-ID: <upper@example.com>\r\n\r\n";
        assert_eq!(
            extract_message_id(msg),
            Some("<upper@example.com>".to_owned())
        );
    }

    // SPEC-MAIL §8 regression guard. v1 matched replies by subject prefix
    // which silently accepted unrelated "Re: ..." messages into the reply
    // position. The fork's contract: only In-Reply-To == sent Message-ID.
    #[test]
    fn test_is_reply_to_same_message_id_matches() {
        let reply = b"From: bob@x.com\r\nSubject: Re: Hello\r\nIn-Reply-To: <orig@x.com>\r\n\r\nbody";
        assert!(is_reply_to(reply, "<orig@x.com>"));
    }

    #[test]
    fn test_is_reply_to_subject_match_without_message_id_rejected() {
        // v1 bug regression: same "Re: <subject>" must NOT be accepted as a
        // reply unless In-Reply-To is present and matches.
        let impostor = b"From: mallory@x.com\r\nSubject: Re: Hello\r\n\r\nunrelated";
        assert!(!is_reply_to(impostor, "<orig@x.com>"));
    }

    #[test]
    fn test_is_reply_to_different_message_id_rejected() {
        let unrelated = b"From: c@x.com\r\nSubject: Re: Hello\r\nIn-Reply-To: <other@x.com>\r\n\r\n";
        assert!(!is_reply_to(unrelated, "<orig@x.com>"));
    }

    #[test]
    fn test_is_reply_to_unrelated_subject_but_correct_in_reply_to_matches() {
        // Subject mismatch is irrelevant when In-Reply-To is correct — the
        // replying client may have edited the subject. Threading is a
        // strictly Message-ID concern.
        let reply = b"From: b@x.com\r\nSubject: FWD: different\r\nIn-Reply-To: <orig@x.com>\r\n\r\nbody";
        assert!(is_reply_to(reply, "<orig@x.com>"));
    }
}
