use std::fmt;

use clap::Parser;
use color_eyre::Result;
use hickory_resolver::TokioAsyncResolver;
use pimalaya_tui::terminal::cli::printer::Printer;
use serde::Serialize;
use tracing::info;

/// Check SPF and DMARC DNS records for a domain.
///
/// This command performs DNS lookups to verify that a domain has valid
/// SPF and DMARC records configured. No mail account is required.
#[derive(Debug, Parser)]
pub struct DomainCheckCommand {
    /// The domain to verify SPF and DMARC records for.
    #[arg(value_name = "DOMAIN")]
    pub domain: String,
}

impl DomainCheckCommand {
    pub async fn execute(self, printer: &mut impl Printer) -> Result<()> {
        info!("executing domain check command for {}", self.domain);

        let resolver = TokioAsyncResolver::tokio_from_system_conf()?;

        let spf = check_spf(&resolver, &self.domain).await;
        let dmarc = check_dmarc(&resolver, &self.domain).await;

        let result = DomainCheckResult {
            domain: self.domain,
            spf,
            dmarc,
        };

        printer.out(result)?;

        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct DomainCheckResult {
    pub domain: String,
    pub spf: DnsCheckResult,
    pub dmarc: DnsCheckResult,
}

#[derive(Debug, Serialize)]
pub struct DnsCheckResult {
    pub status: String,
    pub record: Option<String>,
    pub error: Option<String>,
}

impl fmt::Display for DomainCheckResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Domain: {}", self.domain)?;
        writeln!(
            f,
            "  SPF:   {} {}",
            if self.spf.status == "pass" {
                "\u{2713}"
            } else {
                "\u{2717}"
            },
            self.spf
                .record
                .as_deref()
                .unwrap_or(self.spf.error.as_deref().unwrap_or("not found"))
        )?;
        writeln!(
            f,
            "  DMARC: {} {}",
            if self.dmarc.status == "pass" {
                "\u{2713}"
            } else {
                "\u{2717}"
            },
            self.dmarc
                .record
                .as_deref()
                .unwrap_or(self.dmarc.error.as_deref().unwrap_or("not found"))
        )
    }
}

/// Classify a set of TXT records against the SPF v1 grammar.
///
/// Pure, synchronous, side-effect-free — the seam that the tests exercise.
pub fn evaluate_spf(records: &[String]) -> DnsCheckResult {
    for txt in records {
        if txt.starts_with("v=spf1") {
            return DnsCheckResult {
                status: "pass".into(),
                record: Some(txt.clone()),
                error: None,
            };
        }
    }
    DnsCheckResult {
        status: "fail".into(),
        record: None,
        error: Some("no SPF record found".into()),
    }
}

/// Classify a set of TXT records against the DMARC v1 grammar.
pub fn evaluate_dmarc(records: &[String]) -> DnsCheckResult {
    for txt in records {
        if txt.starts_with("v=DMARC1") {
            return DnsCheckResult {
                status: "pass".into(),
                record: Some(txt.clone()),
                error: None,
            };
        }
    }
    DnsCheckResult {
        status: "fail".into(),
        record: None,
        error: Some("no DMARC record found".into()),
    }
}

async fn check_spf(resolver: &TokioAsyncResolver, domain: &str) -> DnsCheckResult {
    match resolver.txt_lookup(domain).await {
        Ok(records) => {
            let txts: Vec<String> = records.iter().map(|r| r.to_string()).collect();
            evaluate_spf(&txts)
        }
        Err(e) => DnsCheckResult {
            status: "fail".into(),
            record: None,
            error: Some(format!("DNS lookup failed: {e}")),
        },
    }
}

async fn check_dmarc(resolver: &TokioAsyncResolver, domain: &str) -> DnsCheckResult {
    let dmarc_domain = format!("_dmarc.{domain}");
    match resolver.txt_lookup(&dmarc_domain).await {
        Ok(records) => {
            let txts: Vec<String> = records.iter().map(|r| r.to_string()).collect();
            evaluate_dmarc(&txts)
        }
        Err(e) => DnsCheckResult {
            status: "fail".into(),
            record: None,
            error: Some(format!("DNS lookup failed: {e}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_check_result_pass() {
        let result = DnsCheckResult {
            status: "pass".into(),
            record: Some("v=spf1 include:example.com ~all".into()),
            error: None,
        };
        assert_eq!(result.status, "pass");
        assert!(result.record.is_some());
        assert!(result.error.is_none());
    }

    #[test]
    fn dns_check_result_fail() {
        let result = DnsCheckResult {
            status: "fail".into(),
            record: None,
            error: Some("no SPF record found".into()),
        };
        assert_eq!(result.status, "fail");
        assert!(result.record.is_none());
        assert!(result.error.is_some());
    }

    #[test]
    fn domain_check_result_display_pass() {
        let result = DomainCheckResult {
            domain: "example.com".into(),
            spf: DnsCheckResult {
                status: "pass".into(),
                record: Some("v=spf1 include:_spf.example.com ~all".into()),
                error: None,
            },
            dmarc: DnsCheckResult {
                status: "pass".into(),
                record: Some("v=DMARC1; p=reject; rua=mailto:dmarc@example.com".into()),
                error: None,
            },
        };
        let output = format!("{result}");
        assert!(output.contains("Domain: example.com"));
        assert!(output.contains("\u{2713}"));
        assert!(output.contains("v=spf1"));
        assert!(output.contains("v=DMARC1"));
    }

    #[test]
    fn domain_check_result_display_fail() {
        let result = DomainCheckResult {
            domain: "nodns.example".into(),
            spf: DnsCheckResult {
                status: "fail".into(),
                record: None,
                error: Some("no SPF record found".into()),
            },
            dmarc: DnsCheckResult {
                status: "fail".into(),
                record: None,
                error: Some("no DMARC record found".into()),
            },
        };
        let output = format!("{result}");
        assert!(output.contains("Domain: nodns.example"));
        assert!(output.contains("\u{2717}"));
        assert!(output.contains("no SPF record found"));
        assert!(output.contains("no DMARC record found"));
    }

    // SPEC-MAIL §8: seam test — evaluate_spf / evaluate_dmarc are the pure
    // pieces that the async DNS wrappers delegate to.
    #[test]
    fn test_evaluate_spf_present() {
        let records = vec!["v=spf1 include:_spf.google.com ~all".to_owned()];
        let r = evaluate_spf(&records);
        assert_eq!(r.status, "pass");
        assert_eq!(r.record.as_deref(), Some("v=spf1 include:_spf.google.com ~all"));
    }

    #[test]
    fn test_evaluate_spf_missing() {
        let records: Vec<String> = vec!["google-site-verification=xyz".to_owned()];
        let r = evaluate_spf(&records);
        assert_eq!(r.status, "fail");
        assert!(r.error.as_deref().unwrap().contains("no SPF"));
    }

    #[test]
    fn test_evaluate_spf_empty() {
        let r = evaluate_spf(&[]);
        assert_eq!(r.status, "fail");
    }

    #[test]
    fn test_evaluate_spf_malformed_v_prefix() {
        // Almost-but-not-quite SPF: case sensitivity is deliberate per RFC
        // 7208 §3.1 ("v=spf1" is lowercase). Treat mixed case as absent.
        let records = vec!["v=SPF1 -all".to_owned()];
        let r = evaluate_spf(&records);
        assert_eq!(r.status, "fail");
    }

    #[test]
    fn test_evaluate_dmarc_present() {
        let records = vec!["v=DMARC1; p=reject; rua=mailto:x@y".to_owned()];
        let r = evaluate_dmarc(&records);
        assert_eq!(r.status, "pass");
    }

    #[test]
    fn test_evaluate_dmarc_missing() {
        let records = vec!["not dmarc".to_owned()];
        let r = evaluate_dmarc(&records);
        assert_eq!(r.status, "fail");
    }

    #[test]
    fn test_evaluate_dmarc_first_match_wins() {
        // Multiple DMARC records is actually a misconfiguration per RFC 7489,
        // but the checker should still surface the first valid one for
        // operator visibility rather than flap.
        let records = vec![
            "v=DMARC1; p=none".to_owned(),
            "v=DMARC1; p=reject".to_owned(),
        ];
        let r = evaluate_dmarc(&records);
        assert_eq!(r.record.as_deref(), Some("v=DMARC1; p=none"));
    }

    #[test]
    fn domain_check_result_serialize() {
        let result = DomainCheckResult {
            domain: "example.com".into(),
            spf: DnsCheckResult {
                status: "pass".into(),
                record: Some("v=spf1 ~all".into()),
                error: None,
            },
            dmarc: DnsCheckResult {
                status: "fail".into(),
                record: None,
                error: Some("no DMARC record found".into()),
            },
        };
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["domain"], "example.com");
        assert_eq!(json["spf"]["status"], "pass");
        assert_eq!(json["spf"]["record"], "v=spf1 ~all");
        assert_eq!(json["dmarc"]["status"], "fail");
        assert!(json["dmarc"]["record"].is_null());
        assert_eq!(json["dmarc"]["error"], "no DMARC record found");
    }
}
