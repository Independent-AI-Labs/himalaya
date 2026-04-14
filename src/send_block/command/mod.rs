pub mod send;

use clap::Subcommand;
use color_eyre::Result;
use pimalaya_tui::terminal::cli::printer::Printer;

use crate::config::TomlConfig;

use self::send::SendBlockCommand;

/// Send-and-wait operations.
#[derive(Debug, Subcommand)]
pub enum SendBlockSubcommand {
    /// Send a message and block until a reply is received.
    Send(SendBlockCommand),
}

impl SendBlockSubcommand {
    pub async fn execute(self, printer: &mut impl Printer, config: &TomlConfig) -> Result<()> {
        match self {
            Self::Send(cmd) => cmd.execute(printer, config).await,
        }
    }
}
