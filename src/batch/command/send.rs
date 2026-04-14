use std::{fmt, sync::Arc};

use clap::Parser;
use color_eyre::{eyre::eyre, Result};
use email::{backend::feature::BackendFeatureSource, config::Config};
use mml::MmlCompilerBuilder;
use pimalaya_tui::{
    himalaya::backend::BackendBuilder,
    terminal::{cli::printer::Printer, config::TomlConfig as _},
};
use serde::Serialize;
use tracing::info;

use crate::{
    account::arg::name::AccountNameFlag,
    config::TomlConfig,
    email::message::{
        arg::{attachment::AttachmentArgs, recipients::RecipientArgs, template_data::TemplateDataArgs},
        template::render::load_data,
    },
};

use super::super::arg::rate::{parse_rate_limit, RateLimit};

/// Send emails in batch, optionally using per-recipient template data.
#[derive(Debug, Parser)]
pub struct BatchSendCommand {
    #[command(flatten)]
    pub recipients: RecipientArgs,

    #[command(flatten)]
    pub template_data: TemplateDataArgs,

    #[command(flatten)]
    pub attachments: AttachmentArgs,

    #[command(flatten)]
    pub account: AccountNameFlag,

    /// Send as BCC (single message, all recipients hidden).
    #[arg(long)]
    pub bcc_mode: bool,

    /// Rate limit: N/sec, N/min, or N/hour.
    #[arg(long, value_name = "RATE", value_parser = parse_rate_limit)]
    pub rate: Option<RateLimit>,

    /// Maximum number of recipients per batch.
    #[arg(long, default_value = "1000", value_name = "N")]
    pub max_recipients: usize,

    /// Skip confirmation prompt for large batches.
    #[arg(long, short)]
    pub yes: bool,
}

impl BatchSendCommand {
    pub async fn execute(self, printer: &mut impl Printer, config: &TomlConfig) -> Result<()> {
        info!("executing batch send command");

        self.attachments
            .validate()
            .map_err(|e| eyre!("{e}"))?;

        let dry_run = self.template_data.dry_run;

        if self.bcc_mode {
            return self.execute_bcc(printer, config, dry_run).await;
        }

        self.execute_individual(printer, config, dry_run).await
    }

    /// BCC mode: resolve all recipients, render template once, send one message.
    async fn execute_bcc(
        self,
        printer: &mut impl Printer,
        config: &TomlConfig,
        dry_run: bool,
    ) -> Result<()> {
        info!("batch send: BCC mode");

        if !self.recipients.has_recipients() {
            return Err(eyre!("no recipients specified (use --to or --bcc)"));
        }

        // Render body from template if provided, otherwise use empty body.
        let body = if let (Some(tpl_path), Some(data_path)) =
            (&self.template_data.template_path, &self.template_data.data_path)
        {
            let tpl_content = std::fs::read_to_string(tpl_path)
                .map_err(|e| eyre!("failed to read template {}: {e}", tpl_path.display()))?;
            let data = load_data(data_path)?;
            let context = tera::Context::from_serialize(&data)
                .map_err(|e| eyre!("failed to build template context: {e}"))?;
            let mut tera = tera::Tera::default();
            tera.add_raw_template("message", &tpl_content)
                .map_err(|e| eyre!("failed to parse template: {e}"))?;
            tera.render("message", &context)
                .map_err(|e| eyre!("failed to render template: {e}"))?
        } else {
            String::new()
        };

        // Combine all To recipients into BCC for true BCC mode.
        let all_bcc: Vec<String> = self
            .recipients
            .to
            .iter()
            .chain(self.recipients.bcc.iter())
            .cloned()
            .collect();

        // Build MML.
        let mut mml = String::new();
        if !all_bcc.is_empty() {
            mml.push_str(&format!("Bcc: {}\n", all_bcc.join(", ")));
        }
        if !self.recipients.cc.is_empty() {
            mml.push_str(&format!("Cc: {}\n", self.recipients.cc.join(", ")));
        }
        if let Some(ref subject) = self.recipients.subject {
            mml.push_str(&format!("Subject: {subject}\n"));
        }
        mml.push('\n');

        let body_with_attachments = self.attachments.wrap_body_with_attachments(&body);
        mml.push_str(&body_with_attachments);

        let bcc_count = all_bcc.len();

        if dry_run {
            info!("dry run: would send BCC message to {bcc_count} recipients");
            let summary = BatchSummary {
                total: 1,
                sent: 1,
                failed: 0,
                results: vec![BatchResult {
                    email: format!("(BCC to {bcc_count} recipients)"),
                    status: "dry-run".to_owned(),
                    message_id: None,
                    error: None,
                }],
            };
            return printer.out(summary);
        }

        let (toml_account_config, account_config) = config
            .clone()
            .into_account_configs(self.account.name.as_deref(), |c: &Config, name| {
                c.account(name).ok()
            })?;

        let backend = BackendBuilder::new(
            Arc::new(toml_account_config),
            Arc::new(account_config),
            |builder| {
                builder
                    .without_features()
                    .with_send_message(BackendFeatureSource::Context)
                    .with_add_message(BackendFeatureSource::Context)
            },
        )
        .build()
        .await?;

        let mime = MmlCompilerBuilder::new()
            .build(&mml)?
            .compile()
            .await?
            .into_vec()?;

        backend.send_message_then_save_copy(&mime).await?;

        let summary = BatchSummary {
            total: 1,
            sent: 1,
            failed: 0,
            results: vec![BatchResult {
                email: format!("(BCC to {bcc_count} recipients)"),
                status: "sent".to_owned(),
                message_id: None,
                error: None,
            }],
        };

        printer.out(summary)
    }

    /// Individual mode: load per-recipient data, render and send one message per row.
    async fn execute_individual(
        self,
        printer: &mut impl Printer,
        config: &TomlConfig,
        dry_run: bool,
    ) -> Result<()> {
        info!("batch send: individual mode");

        let data_path = self
            .template_data
            .data_path
            .as_ref()
            .ok_or_else(|| eyre!("--data is required for batch individual mode"))?;

        let tpl_path = self
            .template_data
            .template_path
            .as_ref()
            .ok_or_else(|| eyre!("--template is required for batch individual mode"))?;

        let tpl_content = std::fs::read_to_string(tpl_path)
            .map_err(|e| eyre!("failed to read template {}: {e}", tpl_path.display()))?;

        let data = load_data(data_path)?;
        let rows = data
            .as_array()
            .ok_or_else(|| eyre!("data file must contain an array of recipient records (use CSV or JSON array)"))?;

        if rows.is_empty() {
            return Err(eyre!("data file contains no recipient records"));
        }

        if rows.len() > self.max_recipients {
            return Err(eyre!(
                "data file contains {} recipients, exceeding --max-recipients limit of {}",
                rows.len(),
                self.max_recipients
            ));
        }

        let mut tera = tera::Tera::default();
        tera.add_raw_template("message", &tpl_content)
            .map_err(|e| eyre!("failed to parse template: {e}"))?;

        // Prepare subject template if it has variables.
        let subject_tpl = self.recipients.subject.as_deref().unwrap_or("");
        let has_subject_vars = subject_tpl.contains("{{");
        if has_subject_vars {
            tera.add_raw_template("subject", subject_tpl)
                .map_err(|e| eyre!("failed to parse subject template: {e}"))?;
        }

        let delay = self.rate.as_ref().map(|r| r.delay());

        // Build backend only when actually sending.
        let backend = if dry_run {
            None
        } else {
            let (toml_account_config, account_config) = config
                .clone()
                .into_account_configs(self.account.name.as_deref(), |c: &Config, name| {
                    c.account(name).ok()
                })?;

            Some(
                BackendBuilder::new(
                    Arc::new(toml_account_config),
                    Arc::new(account_config),
                    |builder| {
                        builder
                            .without_features()
                            .with_send_message(BackendFeatureSource::Context)
                            .with_add_message(BackendFeatureSource::Context)
                    },
                )
                .build()
                .await?,
            )
        };

        let total = rows.len();
        let mut results = Vec::with_capacity(total);
        let mut sent_count: usize = 0;
        let mut failed_count: usize = 0;

        for (i, row) in rows.iter().enumerate() {
            let row_obj = row
                .as_object()
                .ok_or_else(|| eyre!("data row {i} is not an object"))?;

            // Extract email address from row.
            let email_addr = row_obj
                .get("email")
                .or_else(|| row_obj.get("Email"))
                .or_else(|| row_obj.get("to"))
                .or_else(|| row_obj.get("address"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    eyre!("data row {i} missing 'email' field (also tried 'Email', 'to', 'address')")
                })?;

            let context = tera::Context::from_serialize(row)
                .map_err(|e| eyre!("failed to build context for row {i}: {e}"))?;

            // Render body.
            let body = match tera.render("message", &context) {
                Ok(b) => b,
                Err(e) => {
                    failed_count += 1;
                    results.push(BatchResult {
                        email: email_addr.to_owned(),
                        status: "failed".to_owned(),
                        message_id: None,
                        error: Some(format!("template render error: {e}")),
                    });
                    continue;
                }
            };

            // Render subject.
            let rendered_subject = if has_subject_vars {
                match tera.render("subject", &context) {
                    Ok(s) => s,
                    Err(e) => {
                        failed_count += 1;
                        results.push(BatchResult {
                            email: email_addr.to_owned(),
                            status: "failed".to_owned(),
                            message_id: None,
                            error: Some(format!("subject render error: {e}")),
                        });
                        continue;
                    }
                }
            } else {
                subject_tpl.to_owned()
            };

            // Assemble MML.
            let mut mml = String::new();
            mml.push_str(&format!("To: {email_addr}\n"));
            if !rendered_subject.is_empty() {
                mml.push_str(&format!("Subject: {rendered_subject}\n"));
            }
            mml.push('\n');
            let body_with_attachments = self.attachments.wrap_body_with_attachments(&body);
            mml.push_str(&body_with_attachments);

            if dry_run {
                info!("dry run [{}/{}]: would send to {email_addr}", i + 1, total);
                sent_count += 1;
                results.push(BatchResult {
                    email: email_addr.to_owned(),
                    status: "dry-run".to_owned(),
                    message_id: None,
                    error: None,
                });
                continue;
            }

            // Compile MML to MIME.
            let mime = match compile_mml(&mml).await {
                Ok(v) => v,
                Err(e) => {
                    failed_count += 1;
                    results.push(BatchResult {
                        email: email_addr.to_owned(),
                        status: "failed".to_owned(),
                        message_id: None,
                        error: Some(format!("MML compile error: {e}")),
                    });
                    continue;
                }
            };

            // Send.
            if let Some(ref be) = backend {
                match be.send_message_then_save_copy(&mime).await {
                    Ok(()) => {
                        info!("sent [{}/{}]: {email_addr}", i + 1, total);
                        sent_count += 1;
                        results.push(BatchResult {
                            email: email_addr.to_owned(),
                            status: "sent".to_owned(),
                            message_id: None,
                            error: None,
                        });
                    }
                    Err(e) => {
                        info!("failed [{}/{}]: {email_addr}: {e}", i + 1, total);
                        failed_count += 1;
                        results.push(BatchResult {
                            email: email_addr.to_owned(),
                            status: "failed".to_owned(),
                            message_id: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
            }

            // Rate limiting delay.
            if let Some(d) = delay {
                if i + 1 < total {
                    tokio::time::sleep(d).await;
                }
            }
        }

        let summary = BatchSummary {
            total,
            sent: sent_count,
            failed: failed_count,
            results,
        };

        printer.out(summary)
    }
}

/// Compile an MML string to MIME bytes.
async fn compile_mml(mml: &str) -> Result<Vec<u8>> {
    MmlCompilerBuilder::new()
        .build(mml)?
        .compile()
        .await?
        .into_vec()
        .map_err(Into::into)
}

/// Result of sending a single message in a batch.
#[derive(Debug, Serialize)]
pub struct BatchResult {
    pub email: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Summary of a batch send operation.
#[derive(Debug, Serialize)]
pub struct BatchSummary {
    pub total: usize,
    pub sent: usize,
    pub failed: usize,
    pub results: Vec<BatchResult>,
}

impl fmt::Display for BatchSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Batch complete: {}/{} sent, {} failed",
            self.sent, self.total, self.failed
        )?;
        for r in &self.results {
            if r.status == "failed" {
                writeln!(
                    f,
                    "  FAILED: {} -- {}",
                    r.email,
                    r.error.as_deref().unwrap_or("unknown")
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_batch_result_construction() {
        let result = BatchResult {
            email: "alice@example.com".to_owned(),
            status: "sent".to_owned(),
            message_id: Some("abc123".to_owned()),
            error: None,
        };
        assert_eq!(result.email, "alice@example.com");
        assert_eq!(result.status, "sent");
        assert!(result.message_id.is_some());
        assert!(result.error.is_none());
    }

    #[test]
    fn test_batch_result_failed() {
        let result = BatchResult {
            email: "bob@example.com".to_owned(),
            status: "failed".to_owned(),
            message_id: None,
            error: Some("connection refused".to_owned()),
        };
        assert_eq!(result.status, "failed");
        assert_eq!(result.error.as_deref(), Some("connection refused"));
    }

    #[test]
    fn test_batch_summary_display_all_sent() {
        let summary = BatchSummary {
            total: 3,
            sent: 3,
            failed: 0,
            results: vec![
                BatchResult {
                    email: "a@x.com".to_owned(),
                    status: "sent".to_owned(),
                    message_id: None,
                    error: None,
                },
                BatchResult {
                    email: "b@x.com".to_owned(),
                    status: "sent".to_owned(),
                    message_id: None,
                    error: None,
                },
                BatchResult {
                    email: "c@x.com".to_owned(),
                    status: "sent".to_owned(),
                    message_id: None,
                    error: None,
                },
            ],
        };
        let output = format!("{summary}");
        assert!(output.contains("3/3 sent, 0 failed"));
        assert!(!output.contains("FAILED"));
    }

    #[test]
    fn test_batch_summary_display_with_failures() {
        let summary = BatchSummary {
            total: 2,
            sent: 1,
            failed: 1,
            results: vec![
                BatchResult {
                    email: "ok@x.com".to_owned(),
                    status: "sent".to_owned(),
                    message_id: None,
                    error: None,
                },
                BatchResult {
                    email: "fail@x.com".to_owned(),
                    status: "failed".to_owned(),
                    message_id: None,
                    error: Some("timeout".to_owned()),
                },
            ],
        };
        let output = format!("{summary}");
        assert!(output.contains("1/2 sent, 1 failed"));
        assert!(output.contains("FAILED: fail@x.com -- timeout"));
    }

    #[test]
    fn test_batch_summary_serialize() {
        let summary = BatchSummary {
            total: 1,
            sent: 1,
            failed: 0,
            results: vec![BatchResult {
                email: "a@x.com".to_owned(),
                status: "sent".to_owned(),
                message_id: None,
                error: None,
            }],
        };
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["total"], 1);
        assert_eq!(json["sent"], 1);
        assert_eq!(json["failed"], 0);
        assert_eq!(json["results"][0]["email"], "a@x.com");
        // message_id and error should be absent (skip_serializing_if)
        assert!(json["results"][0].get("message_id").is_none());
        assert!(json["results"][0].get("error").is_none());
    }

    #[test]
    fn test_batch_summary_serialize_with_error() {
        let summary = BatchSummary {
            total: 1,
            sent: 0,
            failed: 1,
            results: vec![BatchResult {
                email: "b@x.com".to_owned(),
                status: "failed".to_owned(),
                message_id: None,
                error: Some("refused".to_owned()),
            }],
        };
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["results"][0]["error"], "refused");
        assert!(json["results"][0].get("message_id").is_none());
    }
}
