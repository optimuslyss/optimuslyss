//! Versioned, immutable migrations tracked in `PRAGMA user_version`, and the
//! backup taken before migrating an existing database (ADR-04, RNF 7.3).

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior};

use crate::{StoreError, create_private_file, private_dir};

/// `(up, down)` per version; index 0 is v1. `down` is for development and tests:
/// in production the rollback is the backup.
pub(crate) const MIGRATIONS: &[(&str, &str)] = &[
    (
        include_str!("migrations/0001_m1.sql"),
        include_str!("migrations/0001_m1.down.sql"),
    ),
    (
        include_str!("migrations/0002_m2.sql"),
        include_str!("migrations/0002_m2.down.sql"),
    ),
    (
        include_str!("migrations/0003_work_taint.sql"),
        include_str!("migrations/0003_work_taint.down.sql"),
    ),
    (
        include_str!("migrations/0004_m3.sql"),
        include_str!("migrations/0004_m3.down.sql"),
    ),
    (
        include_str!("migrations/0005_workspaces.sql"),
        include_str!("migrations/0005_workspaces.down.sql"),
    ),
];
pub(crate) const LATEST: usize = MIGRATIONS.len();
/// Backups kept in `<dir>/backups`.
pub(crate) const KEEP_BACKUPS: usize = 3;

pub(crate) fn version(conn: &Connection) -> rusqlite::Result<usize> {
    conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
        .map(|v| v as usize)
}

/// Applies the pending migrations, one transaction each.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    migrate_to(conn, LATEST)
}

/// Moves the schema to `target`, up or down. Each step reads `user_version`
/// inside an `IMMEDIATE` transaction, so a step never runs twice.
pub(crate) fn migrate_to(conn: &mut Connection, target: usize) -> Result<(), StoreError> {
    loop {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let v = version(&tx)?;
        if v > LATEST {
            return Err(StoreError::SchemaTooNew {
                found: v,
                supported: LATEST,
            });
        }
        if v == target {
            return Ok(());
        }
        let next = if v < target {
            tx.execute_batch(MIGRATIONS[v].0)?;
            v + 1
        } else {
            tx.execute_batch(MIGRATIONS[v - 1].1)?;
            v - 1
        };
        // user_version lives in the database header, so it commits with the DDL.
        tx.pragma_update(None, "user_version", next as i64)?;
        tx.commit()?;
    }
}

/// `VACUUM INTO <dir>/backups/oly-<UTC>-v<from>.db`, into a file created 0600
/// beforehand, then keeps the [`KEEP_BACKUPS`] newest. The backup holds the
/// secrets table, encrypted (S-07).
pub(crate) fn backup(conn: &Connection, dir: &Path, from: usize) -> Result<PathBuf, StoreError> {
    let backups = dir.join("backups");
    private_dir(&backups)?;
    let stamp: String =
        conn.query_row("SELECT strftime('%Y%m%dT%H%M%fZ', 'now')", [], |r| r.get(0))?;
    let path = backups.join(format!("oly-{stamp}-v{from}.db"));
    create_private_file(&path, true)?;
    let target = path
        .to_str()
        .ok_or_else(|| StoreError::Io(std::io::Error::other("backup path is not UTF-8")))?;
    if let Err(e) = conn.execute("VACUUM INTO ?1", [target]) {
        let _ = fs::remove_file(&path);
        return Err(e.into());
    }
    // The backup is done; failing to delete old ones must not block the app.
    if let Err(e) = prune(&backups) {
        tracing::warn!(error = %e, "could not delete old database backups");
    }
    Ok(path)
}

/// `oly-<YYYYMMDDTHHMMSS.sssZ>-v<n>.db`, the names [`backup`] makes.
pub(crate) fn is_backup_name(name: &str) -> bool {
    let Some((stamp, v)) = name
        .strip_prefix("oly-")
        .and_then(|n| n.strip_suffix(".db"))
        .and_then(|n| n.split_once("-v"))
    else {
        return false;
    };
    let b = stamp.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            8 => *c == b'T',
            15 => *c == b'.',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
        && !v.is_empty()
        && v.bytes().all(|c| c.is_ascii_digit())
}

/// Deletes all but the newest backups; the fixed-width UTC stamp makes name order
/// time order. Files the store did not name are left alone.
fn prune(backups: &Path) -> std::io::Result<()> {
    let mut names: Vec<_> = fs::read_dir(backups)?
        .filter_map(|e| e.ok().map(|e| e.file_name()))
        .filter(|n| n.to_str().is_some_and(is_backup_name))
        .collect();
    names.sort();
    let extra = names.len().saturating_sub(KEEP_BACKUPS);
    for n in &names[..extra] {
        fs::remove_file(backups.join(n))?;
    }
    Ok(())
}
