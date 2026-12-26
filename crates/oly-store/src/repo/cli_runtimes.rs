//! `cli_runtimes`: what the app last found of each connected agent CLI (M3, HUB-03).

use oly_domain::{CliAuthState, CliIntegrity};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{from_text, to_text};

#[derive(Debug, Clone, PartialEq)]
pub struct CliRuntime {
    pub provider_id: String,
    /// Canonical path of the executable, as hashed.
    pub exe_path: String,
    pub version: Option<String>,
    pub sha256: Option<String>,
    pub integrity: CliIntegrity,
    pub auth_state: CliAuthState,
    /// Terms `read_at` the owner saw when connecting.
    pub terms_read_at: Option<String>,
    pub checked_at: String,
}

const COLUMNS: &str = "SELECT provider_id, exe_path, version, sha256, integrity, auth_state, terms_read_at, checked_at FROM cli_runtimes";

fn row(r: &Row) -> rusqlite::Result<CliRuntime> {
    Ok(CliRuntime {
        provider_id: r.get(0)?,
        exe_path: r.get(1)?,
        version: r.get(2)?,
        sha256: r.get(3)?,
        integrity: from_text(4, r.get(4)?)?,
        auth_state: from_text(5, r.get(5)?)?,
        terms_read_at: r.get(6)?,
        checked_at: r.get(7)?,
    })
}

/// Inserts or replaces the row of `c.provider_id`; `checked_at` is now.
pub fn put(conn: &Connection, c: &CliRuntime) -> rusqlite::Result<()> {
    conn.execute(
        concat!(
            "INSERT INTO cli_runtimes (provider_id, exe_path, version, sha256, integrity, auth_state, terms_read_at, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ",
            now!(),
            ")
             ON CONFLICT(provider_id) DO UPDATE SET exe_path = excluded.exe_path,
               version = excluded.version, sha256 = excluded.sha256,
               integrity = excluded.integrity, auth_state = excluded.auth_state,
               terms_read_at = excluded.terms_read_at, checked_at = excluded.checked_at"
        ),
        params![
            c.provider_id,
            c.exe_path,
            c.version,
            c.sha256,
            to_text(&c.integrity),
            to_text(&c.auth_state),
            c.terms_read_at,
        ],
    )?;
    Ok(())
}

pub fn get(conn: &Connection, provider_id: &str) -> rusqlite::Result<Option<CliRuntime>> {
    conn.query_row(
        &format!("{COLUMNS} WHERE provider_id = ?1"),
        [provider_id],
        row,
    )
    .optional()
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<CliRuntime>> {
    let mut stmt = conn.prepare(&format!("{COLUMNS} ORDER BY provider_id"))?;
    stmt.query_map([], row)?.collect()
}
