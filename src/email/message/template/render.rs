//! Tera template rendering for email bodies and subjects.
//!
//! Loads template files and data files (YAML/JSON/CSV), renders with Tera.

use std::path::Path;

use color_eyre::{eyre::eyre, Result};
use serde_json::Value;

/// Render a template file with data from a data file.
pub fn render_template(
    template_path: &Path,
    data_path: &Path,
    extra_context: &[(&str, &str)],
) -> Result<String> {
    let tpl_content = std::fs::read_to_string(template_path)
        .map_err(|e| eyre!("failed to read template {}: {e}", template_path.display()))?;

    let data = load_data(data_path)?;

    let mut context = tera::Context::from_serialize(&data)
        .map_err(|e| eyre!("failed to build template context: {e}"))?;

    for (k, v) in extra_context {
        context.insert(*k, v);
    }

    let mut tera = tera::Tera::default();
    tera.add_raw_template("message", &tpl_content)
        .map_err(|e| eyre!("failed to parse template: {e}"))?;

    tera.render("message", &context)
        .map_err(|e| eyre!("failed to render template: {e}"))
}

/// Render a subject line string as a Tera template.
pub fn render_subject(subject: &str, data_path: &Path) -> Result<String> {
    if !subject.contains("{{") {
        return Ok(subject.to_owned());
    }

    let data = load_data(data_path)?;
    let context = tera::Context::from_serialize(&data)
        .map_err(|e| eyre!("failed to build subject context: {e}"))?;

    let mut tera = tera::Tera::default();
    tera.add_raw_template("subject", subject)
        .map_err(|e| eyre!("failed to parse subject template: {e}"))?;

    tera.render("subject", &context)
        .map_err(|e| eyre!("failed to render subject: {e}"))
}

/// Load data from YAML, JSON, or CSV file.
pub fn load_data(path: &Path) -> Result<Value> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| eyre!("failed to read data file {}: {e}", path.display()))?;

    match path.extension().and_then(|e| e.to_str()) {
        Some("yaml" | "yml") => {
            serde_yaml::from_str(&content).map_err(|e| eyre!("failed to parse YAML: {e}"))
        }
        Some("json") => {
            serde_json::from_str(&content).map_err(|e| eyre!("failed to parse JSON: {e}"))
        }
        Some("csv") => load_csv(&content),
        _ => Err(eyre!(
            "unsupported data file format: {}. Expected .yaml, .yml, .json, or .csv",
            path.display()
        )),
    }
}

/// Parse CSV content into a JSON Value (array of objects).
fn load_csv(content: &str) -> Result<Value> {
    let mut reader = csv::Reader::from_reader(content.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| eyre!("failed to read CSV headers: {e}"))?
        .iter()
        .map(|h| h.to_owned())
        .collect();

    let mut rows = Vec::new();
    for result in reader.records() {
        let record = result.map_err(|e| eyre!("failed to read CSV record: {e}"))?;
        let mut row = serde_json::Map::new();
        for (i, field) in record.iter().enumerate() {
            if let Some(key) = headers.get(i) {
                row.insert(key.clone(), Value::String(field.to_owned()));
            }
        }
        rows.push(Value::Object(row));
    }

    Ok(Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Create an isolated temp directory per test invocation.
    fn test_dir() -> std::path::PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tid = std::thread::current().id();
        let dir = std::env::temp_dir().join(format!("himalaya_tpl_{tid:?}_{id}"));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn write_file(dir: &std::path::Path, name: &str, content: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        path
    }

    #[test]
    fn test_render_template_yaml() {
        let dir = test_dir();
        let tpl = write_file(&dir, "test.html", "Hello {{ name }}, your plan is {{ plan }}.");
        let data = write_file(&dir, "data.yaml", "name: Alice\nplan: pro\n");

        let result = render_template(&tpl, &data, &[]).unwrap();
        assert_eq!(result, "Hello Alice, your plan is pro.");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_json() {
        let dir = test_dir();
        let tpl = write_file(&dir, "test.html", "Hi {{ name }}!");
        let data = write_file(&dir, "data.json", r#"{"name": "Bob"}"#);

        let result = render_template(&tpl, &data, &[]).unwrap();
        assert_eq!(result, "Hi Bob!");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_with_extra_context() {
        let dir = test_dir();
        let tpl = write_file(
            &dir,
            "extra.html",
            "To: {{ to }}, Subject: {{ subject }}, Body: {{ name }}",
        );
        let data = write_file(&dir, "extra.yaml", "name: Alice\n");

        let result =
            render_template(&tpl, &data, &[("to", "bob@x.com"), ("subject", "Hi")]).unwrap();
        assert_eq!(result, "To: bob@x.com, Subject: Hi, Body: Alice");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_missing_file() {
        let dir = test_dir();
        let data = write_file(&dir, "data.yaml", "name: Alice\n");
        let result = render_template(Path::new("/nonexistent/tpl.html"), &data, &[]);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_missing_data() {
        let dir = test_dir();
        let tpl = write_file(&dir, "test.html", "{{ name }}");
        let result = render_template(&tpl, Path::new("/nonexistent/data.yaml"), &[]);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_bad_syntax() {
        let dir = test_dir();
        let tpl = write_file(&dir, "bad.html", "{{ unclosed");
        let data = write_file(&dir, "data.yaml", "name: x\n");
        let result = render_template(&tpl, &data, &[]);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_subject_no_vars() {
        let dir = test_dir();
        let data = write_file(&dir, "data.yaml", "name: Alice\n");
        let result = render_subject("Plain subject", &data).unwrap();
        assert_eq!(result, "Plain subject");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_subject_with_vars() {
        let dir = test_dir();
        let data = write_file(&dir, "subj.yaml", "name: Alice\nmonth: April\n");
        let result = render_subject("Hi {{ name }}, {{ month }} update", &data).unwrap();
        assert_eq!(result, "Hi Alice, April update");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_data_unsupported_format() {
        let dir = test_dir();
        let path = write_file(&dir, "data.xml", "<root/>");
        let result = load_data(&path);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unsupported"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_csv_basic() {
        let content = "name,email\nAlice,a@x.com\nBob,b@x.com\n";
        let result = load_csv(content).unwrap();
        let arr = result.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["name"], "Alice");
        assert_eq!(arr[0]["email"], "a@x.com");
        assert_eq!(arr[1]["name"], "Bob");
    }

    #[test]
    fn test_load_csv_empty() {
        let content = "name,email\n";
        let result = load_csv(content).unwrap();
        assert_eq!(result.as_array().unwrap().len(), 0);
    }

    // SPEC-MAIL §8: template injection. Data files are treated as untrusted
    // input; variable values must be interpolated as data, never evaluated
    // as template code. Only the template file itself may use `{% %}`/`{{ }}`.
    #[test]
    fn test_data_with_tera_syntax_not_executed() {
        let dir = test_dir();
        let tpl = write_file(&dir, "inj.html", "Hi {{ name }}!");
        // Attacker tries to smuggle a tera expression through the data file.
        let data = write_file(&dir, "inj.yaml", "name: \"{{ 7 * 7 }}\"\n");

        let result = render_template(&tpl, &data, &[]).unwrap();
        // The literal string must flow through unchanged — no evaluation.
        assert_eq!(result, "Hi {{ 7 * 7 }}!");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_data_with_tera_block_not_executed() {
        let dir = test_dir();
        let tpl = write_file(&dir, "blk.html", "[{{ payload }}]");
        let data = write_file(
            &dir,
            "blk.yaml",
            "payload: \"{% set x = 1 %}{{ x }}\"\n",
        );

        let result = render_template(&tpl, &data, &[]).unwrap();
        assert_eq!(result, "[{% set x = 1 %}{{ x }}]");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_template_missing_var_errors() {
        let dir = test_dir();
        let tpl = write_file(&dir, "uv.html", "Hi {{ absent }}!");
        let data = write_file(&dir, "uv.yaml", "name: Alice\n");
        let result = render_template(&tpl, &data, &[]);
        assert!(result.is_err(), "missing variable must surface an error");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_render_subject_missing_var_errors() {
        let dir = test_dir();
        let data = write_file(&dir, "subj_uv.yaml", "name: Alice\n");
        let result = render_subject("Hi {{ absent }}", &data);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
