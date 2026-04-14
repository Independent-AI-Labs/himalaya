//! Recipient group resolution.
//!
//! Groups are defined in the himalaya TOML config under a `[groups]` section.
//! The `@group-name` syntax in recipient fields resolves to the group's member list.

use std::collections::HashMap;
use std::path::Path;

use color_eyre::{eyre::eyre, Result};
use serde::Deserialize;

/// Partial config struct that extracts only the `[groups]` section.
/// All other fields are ignored via serde's default handling.
#[derive(Debug, Default, Deserialize)]
struct GroupsConfig {
    #[serde(default)]
    groups: HashMap<String, Vec<String>>,
}

/// Load groups from himalaya TOML config file(s).
///
/// Searches config paths in order, returns groups from the first file
/// that contains a non-empty `[groups]` section.
pub fn load_groups(config_paths: &[impl AsRef<Path>]) -> Result<HashMap<String, Vec<String>>> {
    for path in config_paths {
        let path = path.as_ref();
        if !path.exists() {
            continue;
        }
        let content = std::fs::read_to_string(path)
            .map_err(|e| eyre!("failed to read config {}: {e}", path.display()))?;

        // Parse only the [groups] section, ignore everything else
        if let Ok(config) = toml::from_str::<GroupsConfig>(&content) {
            if !config.groups.is_empty() {
                return Ok(config.groups);
            }
        }
    }
    Ok(HashMap::new())
}

/// Resolve `@group` references in a list of addresses.
///
/// Addresses starting with `@` are looked up in the groups map.
/// If the group exists, it's expanded to its member list.
/// If not found, the original `@name` string is kept (will likely
/// cause an SMTP error, which is the correct behavior — not silent drop).
pub fn resolve_recipients(
    addresses: &[String],
    groups: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    addresses
        .iter()
        .flat_map(|addr| {
            if let Some(name) = addr.strip_prefix('@') {
                groups
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| vec![addr.clone()])
            } else {
                vec![addr.clone()]
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_config(name: &str, content: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("himalaya_test_groups_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        path
    }

    fn cleanup(name: &str) {
        let dir = std::env::temp_dir().join(format!("himalaya_test_groups_{}", std::process::id()));
        let _ = std::fs::remove_file(dir.join(name));
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn test_load_groups_basic() {
        let path = write_config(
            "config.toml",
            r#"
[groups]
team = ["alice@x.com", "bob@x.com"]
ops = ["oncall@x.com"]
"#,
        );
        let groups = load_groups(&[&path]).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups["team"], vec!["alice@x.com", "bob@x.com"]);
        assert_eq!(groups["ops"], vec!["oncall@x.com"]);
        cleanup("config.toml");
    }

    #[test]
    fn test_load_groups_empty_section() {
        let path = write_config("empty.toml", "[groups]\n");
        let groups = load_groups(&[&path]).unwrap();
        assert!(groups.is_empty());
        cleanup("empty.toml");
    }

    #[test]
    fn test_load_groups_no_section() {
        let path = write_config(
            "no_groups.toml",
            r#"
[accounts.test]
email = "test@x.com"
"#,
        );
        let groups = load_groups(&[&path]).unwrap();
        assert!(groups.is_empty());
        cleanup("no_groups.toml");
    }

    #[test]
    fn test_load_groups_missing_file() {
        let groups = load_groups(&[std::path::Path::new("/nonexistent/config.toml")]).unwrap();
        assert!(groups.is_empty());
    }

    #[test]
    fn test_load_groups_no_paths() {
        let empty: Vec<&Path> = Vec::new();
        let groups = load_groups(&empty).unwrap();
        assert!(groups.is_empty());
    }

    #[test]
    fn test_load_groups_first_match_wins() {
        let p1 = write_config(
            "first.toml",
            r#"
[groups]
team = ["a@x.com"]
"#,
        );
        let p2 = write_config(
            "second.toml",
            r#"
[groups]
team = ["b@x.com", "c@x.com"]
"#,
        );
        let groups = load_groups(&[&p1, &p2]).unwrap();
        assert_eq!(groups["team"], vec!["a@x.com"]);
        cleanup("first.toml");
        cleanup("second.toml");
    }

    #[test]
    fn test_load_groups_ignores_other_config() {
        // Config with accounts + groups — groups should parse fine
        let path = write_config(
            "mixed.toml",
            r#"
display-name = "Test"

[accounts.default]
email = "test@x.com"

[groups]
dev = ["dev1@x.com", "dev2@x.com"]
"#,
        );
        let groups = load_groups(&[&path]).unwrap();
        assert_eq!(groups["dev"], vec!["dev1@x.com", "dev2@x.com"]);
        cleanup("mixed.toml");
    }

    #[test]
    fn test_resolve_no_groups() {
        let groups = HashMap::new();
        let result = resolve_recipients(&["alice@x.com".into(), "bob@x.com".into()], &groups);
        assert_eq!(result, vec!["alice@x.com", "bob@x.com"]);
    }

    #[test]
    fn test_resolve_group_reference() {
        let mut groups = HashMap::new();
        groups.insert("team".into(), vec!["a@x.com".into(), "b@x.com".into()]);

        let result = resolve_recipients(&["@team".into()], &groups);
        assert_eq!(result, vec!["a@x.com", "b@x.com"]);
    }

    #[test]
    fn test_resolve_mixed() {
        let mut groups = HashMap::new();
        groups.insert("team".into(), vec!["a@x.com".into(), "b@x.com".into()]);

        let result = resolve_recipients(
            &["direct@x.com".into(), "@team".into(), "other@x.com".into()],
            &groups,
        );
        assert_eq!(
            result,
            vec!["direct@x.com", "a@x.com", "b@x.com", "other@x.com"]
        );
    }

    #[test]
    fn test_resolve_unknown_group_kept() {
        let groups = HashMap::new();
        let result = resolve_recipients(&["@nonexistent".into()], &groups);
        assert_eq!(result, vec!["@nonexistent"]);
    }

    #[test]
    fn test_resolve_empty_input() {
        let groups = HashMap::new();
        let result = resolve_recipients(&[], &groups);
        assert!(result.is_empty());
    }

    #[test]
    fn test_resolve_multiple_groups() {
        let mut groups = HashMap::new();
        groups.insert("dev".into(), vec!["d@x.com".into()]);
        groups.insert("ops".into(), vec!["o@x.com".into()]);

        let result = resolve_recipients(&["@dev".into(), "@ops".into()], &groups);
        assert_eq!(result, vec!["d@x.com", "o@x.com"]);
    }

    #[test]
    fn test_resolve_at_in_email_not_treated_as_group() {
        let groups = HashMap::new();
        // Normal email addresses have @ but not at the start
        let result = resolve_recipients(&["user@domain.com".into()], &groups);
        assert_eq!(result, vec!["user@domain.com"]);
    }
}
