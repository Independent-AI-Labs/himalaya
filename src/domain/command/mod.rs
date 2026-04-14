pub mod check;

use clap::Subcommand;
use color_eyre::Result;
use pimalaya_tui::terminal::cli::printer::Printer;

use self::check::DomainCheckCommand;

/// Domain verification operations.
#[derive(Debug, Subcommand)]
pub enum DomainSubcommand {
    /// Check SPF and DMARC DNS records for a domain.
    Check(DomainCheckCommand),
}

impl DomainSubcommand {
    pub async fn execute(self, printer: &mut impl Printer) -> Result<()> {
        match self {
            Self::Check(cmd) => cmd.execute(printer).await,
        }
    }
}
