#[cfg(feature = "template-vars")]
use std::path::PathBuf;

/// Template and data file arguments for Tera rendering.
#[cfg(feature = "template-vars")]
#[derive(Debug, Default, clap::Parser)]
pub struct TemplateDataArgs {
    /// Path to a Tera-compatible template file (HTML or TXT).
    /// If just a name (no path separator), searches template directories.
    #[arg(long = "template", value_name = "PATH")]
    pub template_path: Option<PathBuf>,

    /// Path to a data file (YAML, JSON, or CSV) providing template variables.
    #[arg(long = "data", value_name = "PATH")]
    pub data_path: Option<PathBuf>,

    /// Render and display without sending.
    #[arg(long)]
    pub dry_run: bool,
}
