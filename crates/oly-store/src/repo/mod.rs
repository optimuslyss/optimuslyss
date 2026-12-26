//! Repositories: functions over `&Connection` (a `&Transaction` derefs to one).
//! Only static SQL with bound parameters (S-22); enums go in and out as their
//! serde snake_case names.

use rusqlite::types::Type;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// SQL expression for the current UTC time, ISO-8601 with milliseconds.
macro_rules! now {
    () => {
        "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')"
    };
}

pub mod agents;
pub mod approvals;
pub mod audit;
pub mod cli_runtimes;
pub mod grants;
pub mod instance;
pub mod mcp;
pub mod memory;
pub mod messages;
pub mod projects;
pub mod providers;
pub mod secrets;
pub mod settings;
pub mod tasks;
pub mod threads;
pub mod usage;
pub mod work_taint;
pub mod workspaces;

/// One page of a keyset-paginated list.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Opaque; pass it back for the next page. `None` on the last page.
    pub next_cursor: Option<String>,
}

/// Page size: default 50, at most 200 (SRS §7.1).
pub fn page_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(50).clamp(1, 200)
}

/// A cursor the store did not issue.
fn bad_cursor() -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName("cursor".into())
}

/// The serde name of a unit enum variant, e.g. `Vendor::OpenaiCompat` → `openai_compat`.
fn to_text<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => unreachable!("unit enum variants serialize to strings"),
    }
}

/// Parses column `idx` back into a unit enum.
fn from_text<T: DeserializeOwned>(idx: usize, s: String) -> rusqlite::Result<T> {
    serde_json::from_value(serde_json::Value::String(s))
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))
}

/// Parses a JSON text column.
fn from_json<T: DeserializeOwned>(idx: usize, s: &str) -> rusqlite::Result<T> {
    serde_json::from_str(s)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e)))
}

fn to_json<T: Serialize>(v: &T) -> rusqlite::Result<String> {
    serde_json::to_string(v).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}
