pub mod send;

use clap::Subcommand;
use color_eyre::Result;
use pimalaya_tui::terminal::cli::printer::Printer;

use crate::config::TomlConfig;

use self::send::BatchSendCommand;

/// Batch email operations.
#[derive(Debug, Subcommand)]
pub enum BatchSubcommand {
    /// Send emails in batch using per-recipient template data.
    Send(BatchSendCommand),
}

impl BatchSubcommand {
    pub async fn execute(self, printer: &mut impl Printer, config: &TomlConfig) -> Result<()> {
        match self {
            Self::Send(cmd) => cmd.execute(printer, config).await,
        }
    }
}
