//! `nifictl config use-context` and `delete-context`.

use std::path::Path;

use crate::error::CliError;
use crate::porcelain::token_cache;

fn read_config(path: &Path) -> Result<toml::Table, CliError> {
    toml::from_str(&std::fs::read_to_string(path)?)
        .map_err(|e| CliError::User(format!("invalid config: {e}")))
}

fn write_config(path: &Path, doc: &toml::Table) -> Result<(), CliError> {
    let output = toml::to_string_pretty(doc)
        .map_err(|e| CliError::User(format!("failed to serialize config: {e}")))?;
    Ok(std::fs::write(path, output)?)
}

fn has_name(context: &toml::Value, name: &str) -> bool {
    context.get("name").and_then(|n| n.as_str()) == Some(name)
}

pub fn use_context(config_path: &Path, name: &str) -> Result<(), CliError> {
    let mut doc = read_config(config_path)?;
    let contexts = doc
        .get("contexts")
        .and_then(|v| v.as_array())
        .ok_or_else(|| CliError::User("no contexts defined".to_string()))?;
    if !contexts.iter().any(|c| has_name(c, name)) {
        return Err(CliError::User(format!("unknown context: '{name}'")));
    }

    doc.insert(
        "current_context".to_string(),
        toml::Value::String(name.to_string()),
    );
    write_config(config_path, &doc)?;
    eprintln!("Switched to context '{name}'");
    Ok(())
}

/// Remove a context and its cached token, so that a new context with the
/// same name does not inherit the token.
pub fn delete_context(config_path: &Path, name: &str) -> Result<(), CliError> {
    let mut doc = read_config(config_path)?;
    let contexts = doc
        .get_mut("contexts")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| CliError::User("no contexts defined".to_string()))?;
    let before = contexts.len();
    contexts.retain(|c| !has_name(c, name));
    if contexts.len() == before {
        return Err(CliError::User(format!("unknown context: '{name}'")));
    }

    if doc.get("current_context").and_then(|v| v.as_str()) == Some(name) {
        doc.remove("current_context");
    }
    write_config(config_path, &doc)?;
    eprintln!("Deleted context '{name}'");

    // A name that is not a valid file name never had a token.
    if crate::dispatch::validate_context_name(name).is_ok() {
        token_cache::remove(&token_cache::cache_path(name))?;
    }
    Ok(())
}
