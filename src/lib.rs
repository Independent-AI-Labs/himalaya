pub mod account;
pub mod cli;
pub mod completion;
pub mod config;
pub mod email;
pub mod folder;
pub mod manual;

#[cfg(feature = "batch")]
pub mod batch;

#[cfg(feature = "send-block")]
pub mod send_block;

#[cfg(feature = "domain-check")]
pub mod domain;

#[cfg(feature = "groups")]
pub mod group;

use std::path::PathBuf;

use shellexpand_utils::{canonicalize, expand};

#[doc(inline)]
pub use crate::email::{envelope, flag, message};

/// Parse the given [`str`] as [`PathBuf`].
///
/// The path is first shell expanded, then canonicalized (if
/// applicable).
fn dir_parser(path: &str) -> Result<PathBuf, String> {
    expand::try_path(path)
        .map(canonicalize::path)
        .map_err(|err| err.to_string())
}
