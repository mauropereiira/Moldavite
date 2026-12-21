//! Persistent keyword search index: one SQLite FTS5 database per Forge.
//!
//! # Why a file, and why not in the Forge
//!
//! Keyword search used to walk the whole Forge on every keystroke. This module
//! replaces that walk with an FTS5 index that answers in single-digit
//! milliseconds, ranks by BM25 instead of raw match count, and matches word
//! prefixes as the user types. The live scan in [`crate::commands::search`]
//! stays intact and is still the answer whenever this index is unavailable,
//! unbuilt or returns nothing.
//!
//! A SQLite database is written in place with a WAL sidecar, which is the
//! documented way to corrupt a database inside Dropbox or iCloud. The file
//! therefore lives outside the Forge, at
//! `<data_dir>/Moldavite/index/<sha256 of the canonical Forge path>/search.sqlite`,
//! next to the semantic model cache. A renamed or moved Forge hashes
//! differently and simply rebuilds; the orphan is harmless and
//! [`delete_for`] removes it with its Forge.
//!
//! # Schema
//!
//! `notes` holds one row per indexed note plus the stat pair reconcile
//! compares against, and `notes_fts` is an external-content FTS5 table kept in
//! step by the three standard triggers. `body` is stored so a hit can produce
//! the exact snippet, line number and match count the scan produces, by
//! running the same [`crate::commands::search::content_match_fields`] over it.
//! `is_daily`, `is_weekly` and `folder` are recorded for a future
//! filter-by-location query; the result mapping deliberately re-derives them
//! through `classify_note_path` so the two engines cannot disagree.
//!
//! # Lifecycle
//!
//! Modelled on [`crate::semantic`]. Note commands, the MCP tools and the
//! filesystem watcher call the cheap [`note_changed`] / [`note_removed`] /
//! [`note_renamed`] / [`folder_changed_in`] hooks, which hand the work to one
//! background worker thread so a save is never blocked. Startup, a Forge
//! switch, the rebuild command and a 24-hour timer run [`reconcile`], which
//! compares every note's `(mtime, size)` against the table and only hashes the
//! ones that differ. A missing file, a `schema_version` mismatch or a
//! `forge_root` mismatch drops the tables, and the index is not trusted again
//! until the next reconcile stamps `last_reconcile_ms`.
//!
//! # Two processes
//!
//! The MCP server is the same binary on the same Forge. It opens the file
//! read-write with a 250 ms `busy_timeout` and pushes its own writes through
//! the same hooks, but it never reconciles or rebuilds — that stays with the
//! app process, which owns the Forge's lifecycle. WAL means its reads never
//! block the app's writes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::commands::search::{build_snippet, classify_note_path, content_match_fields};
use crate::types::ContentMatch;

/// On-disk schema version. Bump on any change to [`SCHEMA_SQL`]; a stored
/// value that does not match drops the tables and forces a rebuild. Version 2
/// turned on secure delete, so a file from version 1, which still holds the
/// text of notes deleted from it, is scrubbed once.
const SCHEMA_VERSION: &str = "2";
/// How long either process waits for a lock the other one holds, in ms. Set by
/// pragma, not `Connection::busy_timeout`: since rusqlite 0.41 that calls
/// `sqlite3_set_clientdata`, which the system SQLite only has from iOS 26.
const BUSY_TIMEOUT_PRAGMA: &str = "PRAGMA busy_timeout = 250;";
/// Self-heal cadence for the app process.
const RECONCILE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Index file name inside the per-Forge directory.
const INDEX_FILE: &str = "search.sqlite";

/// Tables, the external-content FTS5 index, and the three triggers that keep
/// it in step with `notes`. Every statement is `IF NOT EXISTS`, so this runs
/// on every open.
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS notes (
  path       TEXT PRIMARY KEY,
  title      TEXT NOT NULL,
  body       TEXT NOT NULL,
  hash       TEXT NOT NULL,
  mtime_ms   INTEGER NOT NULL,
  size       INTEGER NOT NULL,
  is_daily   INTEGER NOT NULL,
  is_weekly  INTEGER NOT NULL,
  folder     TEXT
);
CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
  title, body, content='notes', content_rowid='rowid',
  tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS notes_ai AFTER INSERT ON notes BEGIN
  INSERT INTO notes_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;
CREATE TRIGGER IF NOT EXISTS notes_ad AFTER DELETE ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, body)
    VALUES ('delete', old.rowid, old.title, old.body);
END;
-- Scoped to the two indexed columns so reconcile can refresh a touched
-- file's `(mtime, size)` without rewriting its FTS rows.
CREATE TRIGGER IF NOT EXISTS notes_au AFTER UPDATE OF title, body ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, body)
    VALUES ('delete', old.rowid, old.title, old.body);
  INSERT INTO notes_fts(rowid, title, body) VALUES (new.rowid, new.title, new.body);
END;
"#;

/// Dropped in this order so no trigger outlives the table it writes to.
const DROP_SQL: &str = r#"
DROP TRIGGER IF EXISTS notes_ai;
DROP TRIGGER IF EXISTS notes_ad;
DROP TRIGGER IF EXISTS notes_au;
DROP TABLE IF EXISTS notes_fts;
DROP TABLE IF EXISTS notes;
DROP TABLE IF EXISTS meta;
"#;

/// Title matches weigh double. FTS5's `bm25()` returns smaller (more
/// negative) numbers for better matches, so the ordering is ascending.
const QUERY_SQL: &str = "SELECT notes.path, notes.body FROM notes_fts \
     JOIN notes ON notes.rowid = notes_fts.rowid \
     WHERE notes_fts MATCH ?1 ORDER BY bm25(notes_fts, 2.0, 1.0) LIMIT ?2 OFFSET ?3";

/// Snapshot of the index for Settings.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchIndexStatus {
    /// The index exists, matches this Forge and schema, and has been
    /// reconciled at least once — only then does [`query`] answer from it.
    pub(crate) ready: bool,
    pub(crate) building: bool,
    pub(crate) note_count: u64,
    pub(crate) last_reconcile_ms: Option<i64>,
    pub(crate) index_path: String,
}

/// Where every Forge's index directory lives in a real installation: the app
/// data dir, never a Forge.
fn default_index_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Moldavite")
        .join("index")
}

/// Tests get a per-process root under the temp dir so a test run never writes
/// into the developer's real app data directory.
#[cfg(test)]
fn index_root() -> PathBuf {
    std::env::temp_dir().join(format!("moldavite-test-index-{}", std::process::id()))
}

#[cfg(not(test))]
fn index_root() -> PathBuf {
    default_index_root()
}

/// SHA-256 of the Forge's canonical path. Canonicalization is best-effort: a
/// Forge that no longer exists hashes by the path as given, which is exactly
/// what [`delete_for`] needs when it runs before the directory is removed.
/// A Windows `\\?\` prefix is stable across calls, so hashing it is fine.
pub(crate) fn forge_id(forge_root: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = fs::canonicalize(forge_root).unwrap_or_else(|_| forge_root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    crate::hex::lower_hex(&hasher.finalize())
}

/// `<root>/<forge id>/search.sqlite`.
fn index_file_at(root: &Path, id: &str) -> PathBuf {
    root.join(id).join(INDEX_FILE)
}

/// The canonical Forge path as stored in `meta`, so a directory reused under
/// a different Forge is detected and rebuilt.
fn canonical_root_string(forge_root: &Path) -> String {
    fs::canonicalize(forge_root)
        .unwrap_or_else(|_| forge_root.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// One lazily opened connection per Forge, behind a mutex. Both processes go
/// through this; the mutex only serializes this process's own access.
struct ForgeIndex {
    forge_root: PathBuf,
    /// The directory this index describes, so a different one put at the
    /// same path is never answered from it.
    identity: Option<String>,
    file: PathBuf,
    conn: Mutex<Option<Connection>>,
    building: AtomicBool,
}

static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<ForgeIndex>>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<String, Arc<ForgeIndex>>> {
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The device and inode of the Forge directory. Unknown where the platform
/// has none, which keeps the path as the only key.
pub(crate) fn directory_identity(forge_root: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(forge_root).ok()?;
        Some(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = forge_root;
        None
    }
}

fn handle(forge_root: &Path) -> Arc<ForgeIndex> {
    let id = forge_id(forge_root);
    let identity = directory_identity(forge_root);
    let replaced = {
        let map = registry().lock().unwrap_or_else(|e| e.into_inner());
        map.get(&id).is_some_and(|index| {
            identity.is_some() && index.identity.is_some() && index.identity != identity
        })
    };
    if replaced {
        log::info!(
            "[search index] {forge_root:?} is a different directory now; dropping its index"
        );
        delete_for(forge_root);
    }
    let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(id.clone())
        .or_insert_with(|| {
            Arc::new(ForgeIndex {
                forge_root: forge_root.to_path_buf(),
                identity,
                file: index_file_at(&index_root(), &id),
                conn: Mutex::new(None),
                building: AtomicBool::new(false),
            })
        })
        .clone()
}

impl ForgeIndex {
    /// Open the database, applying the pragmas and the schema, and dropping
    /// everything first when the stored schema version or Forge root does not
    /// match what this build expects.
    fn open(&self) -> Result<Connection, String> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("Failed to create index dir: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
        }
        let conn = Connection::open(&self.file).map_err(|e| e.to_string())?;
        conn.execute_batch(BUSY_TIMEOUT_PRAGMA)
            .map_err(|e| e.to_string())?;
        // Locking a note deletes it from the index. Without this its text
        // stays readable in the freed pages of the file.
        conn.execute_batch("PRAGMA secure_delete=ON;")
            .map_err(|e| e.to_string())?;
        // `journal_mode` answers with a row, so it cannot go through execute().
        let _: String = conn
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA synchronous=NORMAL;")
            .map_err(|e| e.to_string())?;

        let want_root = canonical_root_string(&self.forge_root);
        let version = meta_get(&conn, "schema_version");
        let root = meta_get(&conn, "forge_root");
        let identity = meta_get(&conn, "forge_identity");
        // An index that never recorded which directory it describes can't
        // vouch for this one either.
        let other_directory = self.identity.is_some() && identity != self.identity;
        let rebuild = version.as_deref() != Some(SCHEMA_VERSION)
            || root.as_deref() != Some(want_root.as_str())
            || other_directory;
        if rebuild {
            if version.is_some() || root.is_some() {
                log::info!(
                    "[search index] rebuilding {:?}: schema {:?} root {:?} did not match {} / {}",
                    self.file,
                    version,
                    root,
                    SCHEMA_VERSION,
                    want_root
                );
            }
            conn.execute_batch(DROP_SQL).map_err(|e| e.to_string())?;
            scrub(&conn)?;
            conn.execute_batch(SCHEMA_SQL).map_err(|e| e.to_string())?;
            // FTS5 otherwise keeps a deleted note's terms in its segments until
            // they happen to be merged. Needs SQLite 3.44; the system SQLite on
            // older iOS lacks it, and the page-level setting still applies.
            if let Err(error) = conn
                .execute_batch("INSERT INTO notes_fts(notes_fts, rank) VALUES('secure-delete', 1);")
            {
                log::warn!("[search index] FTS5 secure-delete unavailable: {error}");
            }
            meta_set(&conn, "schema_version", SCHEMA_VERSION).map_err(|e| e.to_string())?;
            meta_set(&conn, "forge_root", &want_root).map_err(|e| e.to_string())?;
        } else {
            conn.execute_batch(SCHEMA_SQL).map_err(|e| e.to_string())?;
        }
        // A rebuild dropped the record with the rest of the metadata.
        if let Some(current) = self
            .identity
            .as_deref()
            .filter(|_| rebuild || identity != self.identity)
        {
            meta_set(&conn, "forge_identity", current).map_err(|e| e.to_string())?;
        }
        Ok(conn)
    }

    /// Run `f` against this Forge's connection. `create` decides whether a
    /// missing database file is created: hooks and reconcile create, reads
    /// never do, so merely searching a Forge never leaves a file behind.
    fn with_conn<T>(
        &self,
        create: bool,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let mut slot = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            if !create && !self.file.exists() {
                return Err("search index has not been built yet".to_string());
            }
            *slot = Some(self.open()?);
        }
        let conn = slot
            .as_ref()
            .ok_or_else(|| "search index connection missing".to_string())?;
        f(conn).map_err(|e| e.to_string())
    }

    /// `(ready, note_count, last_reconcile_ms)`. Anything that goes wrong
    /// reads as "not ready", which sends callers to the scan.
    ///
    /// Readiness hangs on `last_reconcile_ms`, and only a reconcile writes it.
    /// A fresh file, or one the schema check just wiped, therefore stays
    /// untrusted even after a hook upserts a note or two into it — otherwise a
    /// two-note index would happily answer for a two-thousand-note Forge.
    fn snapshot(&self) -> (bool, u64, Option<i64>) {
        self.with_conn(false, |conn| {
            let count: i64 = conn.query_row("SELECT count(*) FROM notes", [], |row| row.get(0))?;
            let last = last_reconcile_ms(conn);
            Ok((last.is_some(), count.max(0) as u64, last))
        })
        .unwrap_or((false, 0, None))
    }

    /// The readiness half of [`snapshot`](Self::snapshot), without the row
    /// count — every keystroke goes through this, and counting the table is
    /// the expensive part on a large Forge.
    fn is_ready(&self) -> bool {
        self.with_conn(false, |conn| Ok(last_reconcile_ms(conn).is_some()))
            .unwrap_or(false)
    }
}

/// Return the zeroed pages of dropped tables to the filesystem and empty the
/// WAL, which can still hold images of pages from before the drop.
fn scrub(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("VACUUM;").map_err(|e| e.to_string())?;
    // Another process may hold a read open; the next checkpoint finishes it.
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(())
}

fn last_reconcile_ms(conn: &Connection) -> Option<i64> {
    meta_get(conn, "last_reconcile_ms").and_then(|value| value.parse::<i64>().ok())
}

fn meta_get(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

fn meta_set(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// One note as the index stores it.
struct NoteRow {
    path: String,
    title: String,
    body: String,
    hash: String,
    mtime_ms: i64,
    size: i64,
    is_daily: bool,
    is_weekly: bool,
    folder: Option<String>,
}

/// Read a note off disk into a row. `None` means "not indexable": gone,
/// locked, a symlink, unreadable, empty once frontmatter is stripped, or
/// outside `daily/`, `weekly/` and `notes/`.
fn read_row(forge_root: &Path, rel: &str) -> Option<NoteRow> {
    #[cfg(test)]
    tests::READS.set(tests::READS.get() + 1);
    let abs = forge_root.join(rel);
    crate::validation::validate_path_within_base(&abs, forge_root).ok()?;
    let metadata = fs::symlink_metadata(&abs).ok()?;
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || abs.with_extension("md.locked").exists()
        || crate::cloud_forge::is_evicted(&abs)
    {
        return None;
    }
    let raw = fs::read_to_string(&abs).ok()?;
    let body = crate::frontmatter::parse_note(&raw).body;
    if body.trim().is_empty() {
        return None;
    }
    let (path, is_daily, is_weekly, folder) = classify_note_path(forge_root, &abs)?;
    let title = Path::new(rel)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| rel.to_string());
    Some(NoteRow {
        hash: crate::semantic::content_hash(&body),
        mtime_ms: metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0),
        size: metadata.len() as i64,
        path,
        title,
        body,
        is_daily,
        is_weekly,
        folder,
    })
}

fn write_row(conn: &Connection, row: &NoteRow) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO notes(path, title, body, hash, mtime_ms, size, is_daily, is_weekly, folder) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(path) DO UPDATE SET title = excluded.title, body = excluded.body, \
         hash = excluded.hash, mtime_ms = excluded.mtime_ms, size = excluded.size, \
         is_daily = excluded.is_daily, is_weekly = excluded.is_weekly, folder = excluded.folder",
        params![
            row.path,
            row.title,
            row.body,
            row.hash,
            row.mtime_ms,
            row.size,
            row.is_daily as i64,
            row.is_weekly as i64,
            row.folder,
        ],
    )?;
    Ok(())
}

fn delete_row(conn: &Connection, path: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM notes WHERE path = ?1", params![path])?;
    Ok(())
}

enum Job {
    Changed(PathBuf, String),
    Removed(PathBuf, String),
    Renamed(PathBuf, String, String),
    Folder(PathBuf, String),
}

static WORKER: OnceLock<Option<Sender<Job>>> = OnceLock::new();

/// One background thread drains the queue, so a save only pays for a channel
/// send. The channel is unbounded; jobs carry only paths.
fn worker() -> Option<&'static Sender<Job>> {
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            match std::thread::Builder::new()
                .name("search-index".into())
                .spawn(move || {
                    while let Ok(job) = rx.recv() {
                        apply(job);
                    }
                }) {
                Ok(_) => Some(tx),
                Err(error) => {
                    log::warn!("[search index] worker thread failed to start: {error}");
                    None
                }
            }
        })
        .as_ref()
}

fn apply(job: Job) {
    let (forge_root, work): (PathBuf, Vec<(String, bool)>) = match job {
        Job::Changed(root, rel) => (root, vec![(rel, true)]),
        Job::Removed(root, rel) => (root, vec![(rel, false)]),
        Job::Renamed(root, old, new) => (root, vec![(old, false), (new, true)]),
        Job::Folder(root, rel_dir) => {
            if let Err(error) = reconcile_now(&handle(&root), &root, Some(&rel_dir)) {
                log::warn!("[search index] folder update failed: {error}");
            }
            return;
        }
    };
    let index = handle(&forge_root);
    let result = index.with_conn(true, |conn| {
        for (rel, upsert) in &work {
            match upsert.then(|| read_row(&forge_root, rel)).flatten() {
                Some(row) => write_row(conn, &row)?,
                None => delete_row(conn, rel)?,
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        log::warn!("[search index] update failed: {error}");
    }
}

fn enqueue(job: Job) {
    if let Some(tx) = worker() {
        let _ = tx.send(job);
    }
}

fn indexable(rel: &str) -> bool {
    crate::semantic::is_valid_note_index_path(rel)
}

/// A note's content changed (save, restore, unlock, duplicate, …).
pub(crate) fn note_changed(rel_path: &str) {
    if let Ok(root) = crate::paths::get_notes_dir() {
        note_changed_in(rel_path, root);
    }
}

/// [`note_changed`] for an explicitly selected Forge. The MCP process has no
/// Forge switcher, so it must not resolve the active Forge again on the worker.
pub(crate) fn note_changed_in(rel_path: &str, forge_root: PathBuf) {
    if !indexable(rel_path) {
        return;
    }
    enqueue(Job::Changed(forge_root, rel_path.to_string()));
}

/// A note went away (delete, trash, lock, move-source).
pub(crate) fn note_removed(rel_path: &str) {
    if let Ok(root) = crate::paths::get_notes_dir() {
        note_removed_in(rel_path, root);
    }
}

pub(crate) fn note_removed_in(rel_path: &str, forge_root: PathBuf) {
    if !indexable(rel_path) {
        return;
    }
    enqueue(Job::Removed(forge_root, rel_path.to_string()));
}

/// A note moved: the old row goes and the new path is read fresh, both on the
/// same worker so the two can never race each other.
pub(crate) fn note_renamed(old_rel: &str, new_rel: &str) {
    if let Ok(root) = crate::paths::get_notes_dir() {
        note_renamed_in(old_rel, new_rel, root);
    }
}

pub(crate) fn note_renamed_in(old_rel: &str, new_rel: &str, forge_root: PathBuf) {
    if !indexable(old_rel) || !indexable(new_rel) {
        return;
    }
    enqueue(Job::Renamed(
        forge_root,
        old_rel.to_string(),
        new_rel.to_string(),
    ));
}

/// A folder (`notes/A`, `daily`) was renamed, moved or removed by another
/// process, which the watcher sees as one event for the folder and none for
/// the notes inside. Reconciling just that folder re-keys them.
pub(crate) fn folder_changed_in(rel_dir: &str, forge_root: PathBuf) {
    enqueue(Job::Folder(forge_root, rel_dir.to_string()));
}

/// Every note was deleted (`clear_all_notes`).
pub(crate) fn all_notes_removed_in(forge_root: PathBuf) {
    let index = handle(&forge_root);
    if let Err(error) = index.with_conn(false, |conn| {
        conn.execute_batch("DELETE FROM notes; INSERT INTO notes_fts(notes_fts) VALUES('rebuild');")
    }) {
        log::debug!("[search index] clear skipped: {error}");
    }
}

/// Turn the user's words into quoted FTS5 prefix tokens joined by the implicit
/// AND. Quoting is the whole point: it is what keeps `AND`, `OR`, `NOT`,
/// `NEAR`, `*`, `(` and `-` typed into the search box data rather than
/// operators. An inner `"` is doubled, the only escape FTS5 string literals have.
fn fts_match_expression(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

/// The snippet fields for one hit. The full query is tried first so a result
/// is identical to the scan's; failing that the individual terms, since FTS5
/// matched prefixes and the whole phrase need not appear. A hit that matched
/// only after diacritics folding contains no literal term at all, and falls
/// back to the note's opening line rather than being dropped.
fn hit_fields(body: &str, full_term: &str, terms: &[String]) -> (String, usize, u32) {
    if let Some(fields) = content_match_fields(body, full_term) {
        return fields;
    }
    for term in terms {
        if let Some(fields) = content_match_fields(body, term) {
            return fields;
        }
    }
    let line = body
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    (build_snippet(line, "", 120), 1, 1)
}

/// A row can outlive its plaintext: the MCP process never reconciles, and a
/// note locked on another synced machine changes here only when this process
/// notices. A locked note owns both spellings of its name, so a `.locked` twin
/// means the stored body must not be served either.
fn still_plaintext(forge_root: &Path, rel: &str) -> bool {
    let abs = forge_root.join(rel);
    let mut locked = abs.clone().into_os_string();
    locked.push(".locked");
    let locked = PathBuf::from(locked);
    fs::symlink_metadata(&abs).is_ok_and(|metadata| metadata.is_file())
        && fs::symlink_metadata(&locked).is_err()
        && !crate::cloud_forge::is_remote_name(&locked)
}

/// Answer a keyword search from the index.
///
/// `None` means "ask the scan instead": no index, not reconciled yet, a
/// locked or corrupt file, or a query FTS5 refused. It never panics and never
/// creates the database.
pub(crate) fn query(
    forge_root: &Path,
    notes_dir: &Path,
    query: &str,
    limit: u32,
) -> Option<Vec<ContentMatch>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let index = handle(forge_root);
    if !index.is_ready() {
        return None;
    }
    let expression = fts_match_expression(trimmed)?;
    let cap = limit.clamp(1, 500) as i64;
    let full_term = trimmed.to_lowercase();
    let terms: Vec<String> = trimmed.split_whitespace().map(str::to_lowercase).collect();
    let mut matches = Vec::with_capacity(cap as usize);
    let mut stale = Vec::new();
    // Pages, so hits dropped by `still_plaintext` do not leave the limit
    // unfilled. Stale rows are removed only after the last page: deleting
    // between pages would shift the offsets.
    let mut offset = 0;
    loop {
        let rows: Vec<(String, String)> = index
            .with_conn(false, |conn| {
                let mut stmt = conn.prepare(QUERY_SQL)?;
                let mapped = stmt.query_map(params![expression, cap, offset], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(|error| {
                log::debug!("[search index] query fell back to the scan: {error}");
                #[cfg(test)]
                eprintln!("[search index] query fell back to the scan: {error}");
            })
            .ok()?;
        let page_len = rows.len() as i64;
        for (rel, body) in rows {
            if matches.len() as i64 == cap {
                break;
            }
            if !still_plaintext(forge_root, &rel) {
                stale.push(rel);
                continue;
            }
            // Re-derive the addressing fields through the scan's own helper so a
            // hit is shaped identically whichever engine produced it.
            let Some((path, is_daily, is_weekly, folder_path)) =
                classify_note_path(notes_dir, &notes_dir.join(&rel))
            else {
                continue;
            };
            let filename = match rel.rsplit_once('/') {
                Some((_, leaf)) => leaf.to_string(),
                None => rel.clone(),
            };
            let (snippet, line_number, match_count) = hit_fields(&body, &full_term, &terms);
            matches.push(ContentMatch {
                filename,
                path,
                snippet,
                line_number,
                match_count,
                is_daily,
                is_weekly,
                folder_path,
            });
        }
        if matches.len() as i64 == cap || page_len < cap {
            break;
        }
        offset += cap;
    }
    for rel in stale {
        note_removed_in(&rel, forge_root.to_path_buf());
    }
    Some(matches)
}

/// Bring the index in line with disk. Only the app process calls this.
///
/// Every note's `(mtime, size)` is compared against the table and only the
/// ones that differ are read and hashed; a same-size edit is caught by the
/// hash, a vanished note by its row having no file. Returns the indexed count.
pub(crate) fn reconcile(forge_root: &Path) -> Result<u64, String> {
    let index = handle(forge_root);
    // One build at a time per Forge. A second caller gets the current count
    // rather than doing the same work twice.
    if index.building.swap(true, Ordering::SeqCst) {
        log::debug!("[search index] a build is already running for {forge_root:?}");
        return Ok(index.snapshot().1);
    }
    let started = SystemTime::now();
    let result = reconcile_now(&index, forge_root, None);
    index.building.store(false, Ordering::SeqCst);
    match &result {
        Ok(count) => log::info!(
            "[search index] reconciled {count} notes in {:?}",
            started.elapsed().unwrap_or_default()
        ),
        Err(error) => log::warn!("[search index] reconcile failed: {error}"),
    }
    result
}

/// Writes reconcile applies per lock acquisition, so a search or a save
/// waiting on the connection never waits for more than one batch.
const RECONCILE_BATCH: usize = 256;

/// `(mtime_ms, size)` of a file, the pair reconcile compares against.
fn file_stat(abs: &Path) -> Option<(i64, i64)> {
    let metadata = fs::metadata(abs).ok()?;
    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some((mtime_ms, metadata.len() as i64))
}

enum ReconcileWrite {
    Upsert(NoteRow),
    /// Same content behind a moved mtime — a sync client rewriting a file,
    /// say. Refresh the stat so the next reconcile skips it, but leave the
    /// FTS rows alone.
    Touch(NoteRow),
    Delete {
        path: String,
        seen: Option<(i64, i64)>,
    },
}

impl ReconcileWrite {
    /// The file state this write was computed from. A change hook may have
    /// indexed a newer version since, and the write must not undo it.
    fn is_current(&self, forge_root: &Path) -> bool {
        match self {
            Self::Upsert(row) | Self::Touch(row) => {
                file_stat(&forge_root.join(&row.path)) == Some((row.mtime_ms, row.size))
            }
            Self::Delete { path, seen } => file_stat(&forge_root.join(path)) == *seen,
        }
    }

    fn apply(&self, conn: &Connection) -> rusqlite::Result<()> {
        match self {
            Self::Upsert(row) => write_row(conn, row),
            Self::Touch(row) => {
                conn.execute(
                    "UPDATE notes SET mtime_ms = ?1, size = ?2 WHERE path = ?3",
                    params![row.mtime_ms, row.size, row.path],
                )?;
                Ok(())
            }
            Self::Delete { path, .. } => delete_row(conn, path),
        }
    }
}

/// Walking and reading the Forge happens without the connection lock, which
/// is taken only to read the stored stats and then once per write batch, so a
/// search during the reconcile of a large Forge is not stuck behind the walk.
///
/// `folder` limits the pass to the notes under one folder, and such a partial
/// pass does not mark the index as reconciled.
fn reconcile_now(
    index: &ForgeIndex,
    forge_root: &Path,
    folder: Option<&str>,
) -> Result<u64, String> {
    let existing: HashMap<String, (i64, i64, String)> = index.with_conn(true, |conn| {
        let sql = if folder.is_some() {
            "SELECT path, mtime_ms, size, hash FROM notes WHERE path >= ?1 AND path < ?2"
        } else {
            "SELECT path, mtime_ms, size, hash FROM notes"
        };
        let mut stmt = conn.prepare(sql)?;
        // In SQLite's binary ordering, '0' immediately follows '/'.
        let bounds = folder.map(|dir| [format!("{dir}/"), format!("{dir}0")]);
        let rows = stmt.query_map(
            rusqlite::params_from_iter(bounds.into_iter().flatten()),
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ),
                ))
            },
        )?;
        rows.collect()
    })?;

    let candidates = match folder {
        Some(rel_dir) => crate::semantic::scan_note_paths_in(forge_root, rel_dir),
        None => crate::semantic::scan_note_paths(forge_root),
    };
    let mut kept: HashSet<String> = HashSet::with_capacity(candidates.len());
    let flush = |writes: &mut Vec<ReconcileWrite>| {
        index.with_conn(true, |conn| {
            let tx = conn.unchecked_transaction()?;
            for write in writes.drain(..) {
                if write.is_current(forge_root) {
                    write.apply(&tx)?;
                }
            }
            tx.commit()
        })
    };
    let mut writes = Vec::with_capacity(RECONCILE_BATCH);
    for (abs, rel) in &candidates {
        let Some(stat) = file_stat(abs) else {
            continue;
        };
        let stored = existing.get(rel);
        if stored.is_some_and(|(mtime_ms, size, _)| (*mtime_ms, *size) == stat) {
            kept.insert(rel.clone());
            continue;
        }
        match read_row(forge_root, rel) {
            Some(row) => {
                kept.insert(row.path.clone());
                if stored.map(|(_, _, hash)| hash.as_str()) == Some(&row.hash) {
                    writes.push(ReconcileWrite::Touch(row));
                } else {
                    writes.push(ReconcileWrite::Upsert(row));
                }
            }
            // Emptied, locked between the walk and the read, or no longer
            // a plain file: it is not a note any more.
            None => writes.push(ReconcileWrite::Delete {
                path: rel.clone(),
                seen: file_stat(abs),
            }),
        }
        if writes.len() == RECONCILE_BATCH {
            flush(&mut writes)?;
        }
    }
    for path in existing.keys() {
        if !kept.contains(path) {
            writes.push(ReconcileWrite::Delete {
                path: path.clone(),
                seen: file_stat(&forge_root.join(path)),
            });
            if writes.len() == RECONCILE_BATCH {
                flush(&mut writes)?;
            }
        }
    }

    if !writes.is_empty() {
        flush(&mut writes)?;
    }
    if folder.is_none() {
        index.with_conn(true, |conn| {
            meta_set(conn, "last_reconcile_ms", &now_ms().to_string())
        })?;
    }
    Ok(kept.len() as u64)
}

/// Throw the index away and build it again from disk, reporting `building`
/// for the whole call.
pub(crate) fn rebuild(forge_root: &Path) -> Result<u64, String> {
    let index = handle(forge_root);
    if index.building.swap(true, Ordering::SeqCst) {
        return Err("A search index build is already running".to_string());
    }
    log::info!("[search index] rebuilding {forge_root:?} from disk");
    let result = index
        .with_conn(true, |conn| {
            conn.execute_batch(
                "DELETE FROM notes; \
                 INSERT INTO notes_fts(notes_fts) VALUES('rebuild'); \
                 DELETE FROM meta WHERE key = 'last_reconcile_ms';",
            )
        })
        .and_then(|()| reconcile_now(&index, forge_root, None));
    index.building.store(false, Ordering::SeqCst);
    result
}

/// Rebuild the Forge off the calling thread; the Settings button uses this.
pub(crate) fn spawn_rebuild(forge_root: PathBuf) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = rebuild(&forge_root) {
            log::warn!("[search index] rebuild failed: {error}");
        }
    });
}

/// Reconcile the active Forge off the calling thread. Startup and Forge
/// switches use this.
pub(crate) fn spawn_reconcile(forge_root: PathBuf) {
    tauri::async_runtime::spawn_blocking(move || {
        let _ = reconcile(&forge_root);
    });
}

/// Re-reconcile the active Forge every 24 hours, so an index that drifted
/// while the app was not watching heals on its own.
pub(crate) fn spawn_periodic_reconcile() {
    let spawned = std::thread::Builder::new()
        .name("search-index-heal".into())
        .spawn(|| loop {
            std::thread::sleep(RECONCILE_INTERVAL);
            if let Ok(root) = crate::paths::get_notes_dir() {
                let _ = reconcile(&root);
            }
        });
    if let Err(error) = spawned {
        log::warn!("[search index] periodic reconcile thread failed to start: {error}");
    }
}

/// Report the index for one Forge.
pub(crate) fn status(forge_root: &Path) -> SearchIndexStatus {
    let index = handle(forge_root);
    let (ready, note_count, last_reconcile_ms) = index.snapshot();
    SearchIndexStatus {
        ready,
        building: index.building.load(Ordering::SeqCst),
        note_count,
        last_reconcile_ms,
        index_path: index.file.to_string_lossy().to_string(),
    }
}

/// Drop a Forge's index. Must run before the Forge directory is removed, so
/// the path still canonicalizes to the id the index was filed under.
pub(crate) fn delete_for(forge_root: &Path) {
    let id = forge_id(forge_root);
    let dir = index_root().join(&id);
    let removed = {
        let mut map = registry().lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&id)
    };
    if let Some(index) = removed {
        // Close the connection first: Windows will not delete an open file.
        // A poisoned lock is recovered rather than skipped, as everywhere else
        // in this module — otherwise the handle stays open and the removal
        // below fails on Windows.
        index
            .conn
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
    if let Err(error) = fs::remove_dir_all(&dir) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::warn!("[search index] could not remove {dir:?}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::search::scan_notes_content_in;

    struct TempForge(PathBuf);

    #[test]
    fn interrupted_lock_plaintext_is_not_read_into_keyword_rows() {
        let forge = TempForge::new("interrupted-lock");
        forge.write("notes/secret.md", "confidential needle");
        assert!(read_row(forge.path(), "notes/secret.md").is_some());
        forge.write("notes/secret.md.locked", "ciphertext");
        assert!(read_row(forge.path(), "notes/secret.md").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_note_roots_cannot_be_read_into_keyword_rows() {
        let forge = TempForge::new("symlinked-root");
        let outside = TempForge::new("symlinked-root-outside");
        outside.write("notes/secret.md", "outside needle");
        fs::remove_dir_all(forge.path().join("notes")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("notes"), forge.path().join("notes"))
            .unwrap();
        assert!(read_row(forge.path(), "notes/secret.md").is_none());
    }

    impl TempForge {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "moldavite-index-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            for sub in ["notes", "notes/Projects", "daily", "weekly"] {
                fs::create_dir_all(base.join(sub)).unwrap();
            }
            Self(base)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, rel: &str, body: &str) {
            let path = self.0.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, body).unwrap();
        }
    }

    impl Drop for TempForge {
        fn drop(&mut self) {
            delete_for(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Put a different directory at the Forge's path, holding the same note
    /// with the same size and modification time but other words.
    #[cfg(unix)]
    fn replace_with_lookalike(forge: &TempForge, rel: &str, body: &str) {
        let old = forge.path().join(rel);
        let modified = fs::metadata(&old).unwrap().modified().unwrap();
        let aside = forge.path().with_extension("aside");
        fs::rename(forge.path(), &aside).unwrap();
        for sub in ["notes", "daily", "weekly"] {
            fs::create_dir_all(forge.path().join(sub)).unwrap();
        }
        forge.write(rel, body);
        fs::File::options()
            .write(true)
            .open(forge.path().join(rel))
            .unwrap()
            .set_modified(modified)
            .unwrap();
        fs::remove_dir_all(aside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_different_directory_at_the_same_path_never_answers_with_the_old_text() {
        let forge = TempForge::new("replaced-dir");
        forge.write("notes/plan.md", "alpha words");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "alpha"), ["notes/plan.md"]);

        replace_with_lookalike(&forge, "notes/plan.md", "bravo words");

        let served = query(forge.path(), forge.path(), "alpha", 10).unwrap_or_default();
        assert!(
            served.is_empty(),
            "{:?}",
            served.iter().map(|hit| &hit.path).collect::<Vec<_>>()
        );
        reconcile(forge.path()).unwrap();
        assert!(index_paths(&forge, "alpha").is_empty());
        assert_eq!(index_paths(&forge, "bravo"), ["notes/plan.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn medium_9_a_rebuild_keeps_the_directory_record_so_reopening_keeps_the_rows() {
        let forge = TempForge::new("rebuild-record");
        forge.write("notes/alpha.md", "durable needle");
        reconcile(forge.path()).unwrap();
        handle(forge.path())
            .with_conn(false, |conn| meta_set(conn, "schema_version", "0"))
            .unwrap();
        handle(forge.path()).conn.lock().unwrap().take();
        reconcile(forge.path()).unwrap();

        handle(forge.path()).conn.lock().unwrap().take();
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/alpha.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn medium_9_an_index_without_an_identity_is_rebuilt_before_it_answers() {
        let forge = TempForge::new("unbound");
        forge.write("notes/plan.md", "alpha words");
        reconcile(forge.path()).unwrap();
        // An index from before identities were recorded, found at launch.
        handle(forge.path())
            .with_conn(false, |conn| {
                conn.execute("DELETE FROM meta WHERE key = 'forge_identity'", [])
            })
            .unwrap();
        registry().lock().unwrap().remove(&forge_id(forge.path()));

        replace_with_lookalike(&forge, "notes/plan.md", "bravo words");

        let served = query(forge.path(), forge.path(), "alpha", 10).unwrap_or_default();
        assert!(served.is_empty());
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "bravo"), ["notes/plan.md"]);
    }

    /// Paths returned by the index, sorted, for set comparisons.
    fn index_paths(forge: &TempForge, query_text: &str) -> Vec<String> {
        let mut paths: Vec<String> = query(forge.path(), forge.path(), query_text, 100)
            .expect("index should answer")
            .into_iter()
            .map(|hit| hit.path)
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn default_index_root_sits_in_the_app_data_dir_not_a_forge() {
        let root = default_index_root();
        assert!(
            root.ends_with(Path::new("Moldavite").join("index")),
            "{root:?}"
        );
    }

    #[test]
    fn index_file_is_named_for_the_hash_of_the_canonical_forge_path() {
        let forge = TempForge::new("id");
        let root = std::env::temp_dir().join("moldavite-index-root-probe");
        let file = index_file_at(&root, &forge_id(forge.path()));
        assert_eq!(file.file_name().unwrap(), INDEX_FILE);
        let id = file
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy();
        assert_eq!(id.len(), 64, "expected a sha256 hex directory name");
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        // Stable across calls, and different for a different Forge.
        assert_eq!(id, forge_id(forge.path()));
        let other = TempForge::new("id-other");
        assert_ne!(id, forge_id(other.path()));
    }

    #[test]
    fn open_creates_the_schema_and_stamps_meta() {
        let forge = TempForge::new("open");
        forge.write("notes/alpha.md", "hello indexed world");
        reconcile(forge.path()).unwrap();

        let index = handle(forge.path());
        index
            .with_conn(false, |conn| {
                let tables: i64 = conn.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name IN ('meta','notes','notes_fts')",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(tables, 3);
                let triggers: i64 = conn.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'trigger'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(triggers, 3);
                assert_eq!(
                    meta_get(conn, "schema_version").as_deref(),
                    Some(SCHEMA_VERSION)
                );
                assert!(meta_get(conn, "forge_root").is_some());
                let journal: String =
                    conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
                assert_eq!(journal.to_lowercase(), "wal");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn query_is_none_until_a_reconcile_has_run() {
        let forge = TempForge::new("not-ready");
        forge.write("notes/alpha.md", "hello indexed world");
        assert!(query(forge.path(), forge.path(), "indexed", 10).is_none());
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "indexed"), vec!["notes/alpha.md"]);
    }

    #[test]
    fn upsert_remove_and_rename_move_the_row() {
        let forge = TempForge::new("crud");
        forge.write("notes/alpha.md", "the quick brown fox");
        reconcile(forge.path()).unwrap();

        // Upsert through the hook path.
        forge.write("notes/beta.md", "another quick note");
        apply(Job::Changed(forge.path().into(), "notes/beta.md".into()));
        assert_eq!(
            index_paths(&forge, "quick"),
            vec!["notes/alpha.md", "notes/beta.md"]
        );

        // Rename moves the row rather than duplicating it.
        fs::rename(
            forge.path().join("notes/beta.md"),
            forge.path().join("notes/gamma.md"),
        )
        .unwrap();
        apply(Job::Renamed(
            forge.path().into(),
            "notes/beta.md".into(),
            "notes/gamma.md".into(),
        ));
        assert_eq!(
            index_paths(&forge, "quick"),
            vec!["notes/alpha.md", "notes/gamma.md"]
        );

        // Remove drops it.
        apply(Job::Removed(forge.path().into(), "notes/gamma.md".into()));
        assert_eq!(index_paths(&forge, "quick"), vec!["notes/alpha.md"]);
    }

    #[test]
    fn an_emptied_note_is_removed_rather_than_indexed_empty() {
        let forge = TempForge::new("emptied");
        forge.write("notes/alpha.md", "sturdy content here");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "sturdy"), vec!["notes/alpha.md"]);

        forge.write("notes/alpha.md", "   \n\n");
        apply(Job::Changed(forge.path().into(), "notes/alpha.md".into()));
        assert!(query(forge.path(), forge.path(), "sturdy", 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn hooks_ignore_paths_outside_daily_weekly_and_notes() {
        let forge = TempForge::new("outside");
        forge.write("notes/alpha.md", "anchor note");
        reconcile(forge.path()).unwrap();
        let before = status(forge.path()).note_count;
        // These must not reach the worker at all.
        note_changed_in("templates/foo.md", forge.path().into());
        note_changed_in("../escape.md", forge.path().into());
        note_removed_in("notes/../../etc/passwd", forge.path().into());
        assert_eq!(status(forge.path()).note_count, before);
    }

    #[test]
    fn prefix_queries_match_as_you_type() {
        let forge = TempForge::new("prefix");
        forge.write("notes/alpha.md", "we discussed plugins at length");
        forge.write("notes/beta.md", "entirely unrelated writing");
        reconcile(forge.path()).unwrap();

        for typed in ["p", "plug", "plugin", "plugins"] {
            assert_eq!(
                index_paths(&forge, typed),
                vec!["notes/alpha.md"],
                "prefix {typed:?} should match"
            );
        }
        // A prefix is anchored at a token, not a substring anywhere.
        assert!(query(forge.path(), forge.path(), "ugin", 10)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn several_words_are_combined_with_and_not_or() {
        let forge = TempForge::new("and");
        forge.write("notes/both.md", "alpha and omega together");
        forge.write("notes/one.md", "alpha only here");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "alpha omega"), vec!["notes/both.md"]);
    }

    #[test]
    fn diacritics_are_folded_in_both_directions() {
        let forge = TempForge::new("diacritics");
        forge.write("notes/cafe.md", "we met at the café on Tuesday");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "cafe"), vec!["notes/cafe.md"]);
        assert_eq!(index_paths(&forge, "café"), vec!["notes/cafe.md"]);
        // The hit still carries usable snippet fields even though the literal
        // query text does not occur in the body.
        let hit = &query(forge.path(), forge.path(), "cafe", 10).unwrap()[0];
        assert!(!hit.snippet.is_empty());
        assert!(hit.line_number >= 1);
        assert!(hit.match_count >= 1);
    }

    #[test]
    fn fts5_operators_typed_by_the_user_are_data_not_operators() {
        let forge = TempForge::new("operators");
        forge.write("notes/ops.md", "this note says AND and OR and NOT and NEAR");
        forge.write("notes/alpha.md", "alpha lives here");
        forge.write("notes/omega.md", "omega lives here");
        reconcile(forge.path()).unwrap();

        // A bare operator word matches the note that literally contains it.
        assert_eq!(index_paths(&forge, "AND"), vec!["notes/ops.md"]);
        assert_eq!(index_paths(&forge, "NOT"), vec!["notes/ops.md"]);
        assert_eq!(index_paths(&forge, "NEAR"), vec!["notes/ops.md"]);
        // `OR` between two terms must not widen the search into a union.
        assert!(query(forge.path(), forge.path(), "alpha OR omega", 10)
            .unwrap()
            .is_empty());
        // `-` must not exclude, `*` and `(` must not be parsed.
        assert_eq!(index_paths(&forge, "alpha -omega"), Vec::<String>::new());
        for hostile in [
            "alpha*",
            "(alpha",
            "alpha)",
            "\"alpha",
            "alpha\"\"",
            "^alpha",
        ] {
            let hits = query(forge.path(), forge.path(), hostile, 10);
            assert!(
                hits.is_some(),
                "{hostile:?} should be answered, not error out"
            );
        }
        // Terms that tokenize to nothing are allowed to defeat the index —
        // the caller falls back to the scan. What they must never do is panic.
        for empty in ["-", "*", "()", "^", "\""] {
            let _ = query(forge.path(), forge.path(), empty, 10);
        }
    }

    #[test]
    fn expressions_quote_every_term_and_double_inner_quotes() {
        assert_eq!(fts_match_expression("plug"), Some("\"plug\"*".to_string()));
        assert_eq!(
            fts_match_expression("a OR b"),
            Some("\"a\"* \"OR\"* \"b\"*".to_string())
        );
        assert_eq!(
            fts_match_expression("say \"hi\""),
            Some("\"say\"* \"\"\"hi\"\"\"*".to_string())
        );
        assert_eq!(fts_match_expression("   "), None);
    }

    #[test]
    fn locked_trashed_and_internal_files_are_never_indexed() {
        let forge = TempForge::new("excluded");
        forge.write("notes/visible.md", "shared needle here");
        forge.write("notes/secret.md.locked", "shared needle here");
        forge.write(".trash/old.md", "shared needle here");
        forge.write(".plugins/thing.md", "shared needle here");
        forge.write(".index/sneaky.md", "shared needle here");
        forge.write("notes/.hidden.md", "shared needle here");
        forge.write("templates/tpl.md", "shared needle here");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/visible.md"]);
    }

    #[test]
    fn locking_removes_the_note_and_unlocking_puts_it_back() {
        let forge = TempForge::new("lock");
        forge.write("notes/secret.md", "confidential needle");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "confidential"), vec!["notes/secret.md"]);

        // Locking replaces the plaintext with a `.locked` ciphertext.
        fs::rename(
            forge.path().join("notes/secret.md"),
            forge.path().join("notes/secret.md.locked"),
        )
        .unwrap();
        note_removed_in("notes/secret.md", forge.path().into());
        eventually("dropped the locked note", || {
            status(forge.path()).note_count == 0
        });

        fs::rename(
            forge.path().join("notes/secret.md.locked"),
            forge.path().join("notes/secret.md"),
        )
        .unwrap();
        note_changed_in("notes/secret.md", forge.path().into());
        eventually("restored the unlocked note", || {
            !index_paths(&forge, "confidential").is_empty()
        });
        assert_eq!(index_paths(&forge, "confidential"), vec!["notes/secret.md"]);
    }

    /// A note locked on another synced machine reaches this one as a rename the
    /// index never hears about, and the MCP process never reconciles.
    #[test]
    fn a_note_locked_since_indexing_is_not_served_from_its_stale_row() {
        let forge = TempForge::new("locked-elsewhere");
        forge.write("notes/secret.md", "confidential needle");
        forge.write("notes/twin.md", "confidential needle");
        forge.write("notes/open.md", "confidential needle");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "confidential").len(), 3);

        fs::rename(
            forge.path().join("notes/secret.md"),
            forge.path().join("notes/secret.md.locked"),
        )
        .unwrap();
        // An interrupted lock leaves both spellings; the locked one wins.
        forge.write("notes/twin.md.locked", "ciphertext");

        assert_eq!(index_paths(&forge, "confidential"), vec!["notes/open.md"]);
    }

    #[test]
    fn the_limit_is_still_filled_when_many_hits_are_locked() {
        let forge = TempForge::new("locked-many");
        for i in 0..60 {
            forge.write(&format!("notes/n{i:02}.md"), "needle needle needle");
        }
        reconcile(forge.path()).unwrap();
        for i in 0..45 {
            fs::rename(
                forge.path().join(format!("notes/n{i:02}.md")),
                forge.path().join(format!("notes/n{i:02}.md.locked")),
            )
            .unwrap();
        }

        let hits = query(forge.path(), forge.path(), "needle", 10).unwrap();
        assert_eq!(hits.len(), 10);
        let all = query(forge.path(), forge.path(), "needle", 100).unwrap();
        assert_eq!(all.len(), 15);
        for hit in all {
            let n: usize = hit.path["notes/n".len().."notes/n".len() + 2]
                .parse()
                .unwrap();
            assert!(n >= 45, "{} is locked", hit.path);
        }
        eventually("dropped the stale rows", || {
            status(forge.path()).note_count == 15
        });
    }

    /// The hooks hand their work to a background thread, so a hook's effect
    /// lands shortly after the call rather than during it.
    fn eventually(what: &str, mut check: impl FnMut() -> bool) {
        for _ in 0..200 {
            if check() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the index never {what} (waited 5s)");
    }

    #[test]
    fn reconcile_picks_up_a_changed_file_by_mtime_and_size() {
        let forge = TempForge::new("reconcile-stat");
        forge.write("notes/alpha.md", "original wording");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "original"), vec!["notes/alpha.md"]);

        forge.write("notes/alpha.md", "replacement wording that is much longer");
        reconcile(forge.path()).unwrap();
        assert!(query(forge.path(), forge.path(), "original", 10)
            .unwrap()
            .is_empty());
        assert_eq!(index_paths(&forge, "replacement"), vec!["notes/alpha.md"]);
    }

    /// `cargo test --release -- --ignored --nocapture reconcile_cost`
    #[test]
    #[ignore]
    fn reconcile_cost_at_ten_thousand_notes() {
        let forge = TempForge::new("reconcile-cost");
        for i in 0..10_000 {
            forge.write(
                &format!("notes/n{i:05}.md"),
                &format!("# Note {i}\n\nLinks to [[n{:05}]].\n", (i + 1) % 10_000),
            );
        }
        reconcile(forge.path()).unwrap();
        READS.set(0);
        let started = std::time::Instant::now();
        assert_eq!(reconcile(forge.path()).unwrap(), 10_000);
        let unchanged = started.elapsed();
        assert_eq!(READS.get(), 0, "nothing changed, so nothing is read");
        for i in 0..50 {
            forge.write(&format!("notes/n{:05}.md", i * 200), "changed, longer body");
        }
        let started = std::time::Instant::now();
        reconcile(forge.path()).unwrap();
        let fifty = started.elapsed();
        assert_eq!(READS.get(), 50);
        eprintln!(
            "search reconcile at 10,000 notes: unchanged {unchanged:?}, 50 changed {fifty:?}"
        );
    }

    thread_local! {
        pub(super) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn first_batch_is_written_before_reading_more_bodies() {
        let forge = TempForge::new("batch-bound");
        for i in 0..=RECONCILE_BATCH {
            forge.write(&format!("notes/{i}.md"), "needle");
        }
        let index = handle(forge.path());
        index
            .with_conn(true, |conn| {
                conn.execute_batch(
                    "CREATE TRIGGER stop BEFORE INSERT ON notes
                     BEGIN SELECT RAISE(ABORT, 'first write'); END;",
                )
            })
            .unwrap();
        READS.set(0);
        let error = reconcile_now(&index, forge.path(), None).unwrap_err();
        assert!(error.contains("first write"));
        assert_eq!(READS.get(), RECONCILE_BATCH);
        assert!(!index.is_ready());
    }

    #[test]
    fn folder_reconcile_does_not_read_sibling_stats() {
        let forge = TempForge::new("folder-range");
        forge.write("notes/Projects/sub/old.md", "old");
        forge.write("notes/Projects0/other.md", "sibling");
        reconcile(forge.path()).unwrap();
        let index = handle(forge.path());
        index
            .with_conn(true, |conn| {
                conn.execute(
                    "UPDATE notes SET hash = x'ff' WHERE path = 'notes/Projects0/other.md'",
                    [],
                )
            })
            .unwrap();
        fs::remove_file(forge.path().join("notes/Projects/sub/old.md")).unwrap();
        forge.write("notes/Projects/new.md", "new");
        assert_eq!(
            reconcile_now(&index, forge.path(), Some("notes/Projects")).unwrap(),
            1
        );
        assert_eq!(index.snapshot().1, 2);
        assert_eq!(index_paths(&forge, "new"), ["notes/Projects/new.md"]);
        assert_eq!(index_paths(&forge, "sibling"), ["notes/Projects0/other.md"]);
    }

    #[test]
    fn reconcile_writes_a_forge_larger_than_one_batch() {
        let forge = TempForge::new("reconcile-batches");
        let total = RECONCILE_BATCH * 2 + 3;
        for i in 0..total {
            forge.write(&format!("notes/note-{i}.md"), &format!("body {i}"));
        }
        assert_eq!(reconcile(forge.path()).unwrap(), total as u64);
        let status = status(forge.path());
        assert!(status.ready);
        assert_eq!(status.note_count, total as u64);
    }

    #[test]
    fn a_reconcile_write_computed_from_an_older_file_is_dropped() {
        let forge = TempForge::new("reconcile-stale");
        forge.write("notes/alpha.md", "first version");
        let upsert = ReconcileWrite::Upsert(read_row(forge.path(), "notes/alpha.md").unwrap());
        let delete = ReconcileWrite::Delete {
            path: "notes/beta.md".to_string(),
            seen: None,
        };
        assert!(upsert.is_current(forge.path()));
        assert!(delete.is_current(forge.path()));

        forge.write("notes/alpha.md", "a newer and longer version");
        forge.write("notes/beta.md", "created after the scan");
        assert!(!upsert.is_current(forge.path()));
        assert!(!delete.is_current(forge.path()));
    }

    /// One column of the stored row for `notes/alpha.md`.
    fn stored<T: rusqlite::types::FromSql>(forge: &TempForge, column: &str) -> T {
        handle(forge.path())
            .with_conn(false, |conn| {
                conn.query_row(
                    &format!("SELECT {column} FROM notes WHERE path = 'notes/alpha.md'"),
                    [],
                    |row| row.get(0),
                )
            })
            .unwrap()
    }

    #[test]
    fn reconcile_catches_a_same_size_edit_through_the_hash() {
        let forge = TempForge::new("reconcile-hash");
        forge.write("notes/alpha.md", "aaaa bbbb");
        reconcile(forge.path()).unwrap();
        let first_hash: String = stored(&forge, "hash");
        let size_before: i64 = stored(&forge, "size");

        // A different body of exactly the same length: the `size` half of the
        // stat pair cannot see this, so only the hash can.
        forge.write("notes/alpha.md", "cccc dddd");
        assert_eq!(
            fs::metadata(forge.path().join("notes/alpha.md"))
                .unwrap()
                .len() as i64,
            size_before,
            "the edit must be the same size for this test to mean anything"
        );
        reconcile(forge.path()).unwrap();
        assert!(query(forge.path(), forge.path(), "aaaa", 10)
            .unwrap()
            .is_empty());
        assert_eq!(index_paths(&forge, "cccc"), vec!["notes/alpha.md"]);
        assert_ne!(stored::<String>(&forge, "hash"), first_hash);
    }

    #[test]
    fn a_touched_but_unchanged_file_only_refreshes_the_stat() {
        let forge = TempForge::new("reconcile-touch");
        forge.write("notes/alpha.md", "unchanged content");
        reconcile(forge.path()).unwrap();
        let hash_before: String = stored(&forge, "hash");

        // Pretend the file was rewritten with identical bytes, the way a sync
        // client does: the stat no longer matches, so reconcile must read and
        // hash it, find nothing changed, and update only the stat.
        handle(forge.path())
            .with_conn(false, |conn| {
                conn.execute(
                    "UPDATE notes SET mtime_ms = 1 WHERE path = 'notes/alpha.md'",
                    [],
                )
            })
            .unwrap();
        reconcile(forge.path()).unwrap();

        assert_ne!(
            stored::<i64>(&forge, "mtime_ms"),
            1,
            "the stat was refreshed"
        );
        assert_eq!(stored::<String>(&forge, "hash"), hash_before);
        assert_eq!(index_paths(&forge, "unchanged"), vec!["notes/alpha.md"]);
    }

    #[test]
    fn reconcile_drops_a_deleted_file() {
        let forge = TempForge::new("reconcile-delete");
        forge.write("notes/alpha.md", "vanishing needle");
        forge.write("notes/beta.md", "surviving needle");
        reconcile(forge.path()).unwrap();
        assert_eq!(status(forge.path()).note_count, 2);

        fs::remove_file(forge.path().join("notes/alpha.md")).unwrap();
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/beta.md"]);
        assert_eq!(status(forge.path()).note_count, 1);
    }

    #[test]
    fn a_schema_version_mismatch_wipes_and_rebuilds() {
        let forge = TempForge::new("schema-mismatch");
        forge.write("notes/alpha.md", "durable needle");
        reconcile(forge.path()).unwrap();
        assert!(status(forge.path()).ready);

        // Stamp a version this build does not know, then force a reopen.
        handle(forge.path())
            .with_conn(false, |conn| meta_set(conn, "schema_version", "0"))
            .unwrap();
        close_connections();

        let after = status(forge.path());
        assert!(!after.ready, "a stale schema must not be trusted");
        assert_eq!(after.note_count, 0);
        assert!(after.last_reconcile_ms.is_none());
        assert!(query(forge.path(), forge.path(), "needle", 10).is_none());

        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/alpha.md"]);
    }

    #[test]
    fn a_forge_root_mismatch_wipes_and_rebuilds() {
        let forge = TempForge::new("root-mismatch");
        forge.write("notes/alpha.md", "durable needle");
        reconcile(forge.path()).unwrap();

        handle(forge.path())
            .with_conn(false, |conn| {
                meta_set(conn, "forge_root", "somewhere-else-entirely")
            })
            .unwrap();
        close_connections();

        assert_eq!(status(forge.path()).note_count, 0);
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/alpha.md"]);
    }

    /// Every byte of the index's files, so a test can look for text that
    /// should be gone. The WAL is included: it can hold old page images.
    fn index_bytes(forge: &TempForge) -> Vec<u8> {
        let file = handle(forge.path()).file.clone();
        let mut bytes = fs::read(&file).unwrap();
        let mut wal = file.into_os_string();
        wal.push("-wal");
        if let Ok(more) = fs::read(PathBuf::from(wal)) {
            bytes.extend(more);
        }
        bytes
    }

    fn contains(haystack: &[u8], needle: &str) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    }

    fn filler(forge: &TempForge) {
        for i in 0..50 {
            forge.write(
                &format!("notes/filler{i}.md"),
                &format!("ordinary body text number {i}"),
            );
        }
    }

    #[test]
    fn a_locked_note_leaves_no_text_behind_in_the_index_file() {
        let forge = TempForge::new("scrub");
        reconcile(forge.path()).unwrap();
        // One save hook per note, so each lands in its own FTS segment and
        // automerge folds them together, the way an index grows in use.
        filler(&forge);
        for i in 0..50 {
            note_changed_in(&format!("notes/filler{i}.md"), forge.path().into());
        }
        forge.write(
            "notes/secret.md",
            "pin ZEBRAQUARTZ4417 passphrase hunter2lemon",
        );
        note_changed_in("notes/secret.md", forge.path().into());
        eventually("indexed the note", || status(forge.path()).note_count == 51);
        close_connections();
        assert!(contains(&index_bytes(&forge), "ZEBRAQUARTZ4417"));

        fs::rename(
            forge.path().join("notes/secret.md"),
            forge.path().join("notes/secret.md.locked"),
        )
        .unwrap();
        note_removed_in("notes/secret.md", forge.path().into());
        eventually("dropped the locked note", || {
            status(forge.path()).note_count == 50
        });
        close_connections();

        let bytes = index_bytes(&forge);
        assert!(!contains(&bytes, "ZEBRAQUARTZ4417"));
        assert!(!contains(&bytes, "zebraquartz4417"));
        assert!(!contains(&bytes, "hunter2lemon"));
        assert_eq!(index_paths(&forge, "ordinary").len(), 50);
    }

    #[test]
    fn an_index_written_before_secure_delete_is_scrubbed_once_on_open() {
        let forge = TempForge::new("scrub-upgrade");
        filler(&forge);
        reconcile(forge.path()).unwrap();
        close_connections();

        // What an older build left behind: a deleted note's text still in
        // free pages and FTS segments, under the previous schema version.
        {
            let conn = Connection::open(&handle(forge.path()).file).unwrap();
            conn.execute_batch(
                "PRAGMA secure_delete=OFF; \
                 INSERT INTO notes_fts(notes_fts, rank) VALUES('secure-delete', 0); \
                 INSERT INTO notes(path, title, body, hash, mtime_ms, size, is_daily, is_weekly, folder) \
                   VALUES ('notes/old.md', 'old', 'pin ZEBRAQUARTZ4417', 'x', 0, 0, 0, 0, NULL); \
                 DELETE FROM notes WHERE path = 'notes/old.md'; \
                 UPDATE meta SET value = '1' WHERE key = 'schema_version';",
            )
            .unwrap();
        }
        assert!(contains(&index_bytes(&forge), "ZEBRAQUARTZ4417"));

        assert!(!status(forge.path()).ready, "the old index is rebuilt");
        close_connections();
        assert!(!contains(&index_bytes(&forge), "ZEBRAQUARTZ4417"));
        assert!(!contains(&index_bytes(&forge), "zebraquartz4417"));

        reconcile(forge.path()).unwrap();
        close_connections();
        // Reopening the upgraded file keeps it: no second rebuild.
        assert!(status(forge.path()).ready);
        assert_eq!(index_paths(&forge, "ordinary").len(), 50);
        handle(forge.path())
            .with_conn(false, |conn| {
                let on: i64 = conn.query_row("PRAGMA secure_delete", [], |row| row.get(0))?;
                assert_eq!(on, 1);
                let fts: i64 = conn.query_row(
                    "SELECT v FROM notes_fts_config WHERE k = 'secure-delete'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(fts, 1);
                Ok(())
            })
            .unwrap();
    }

    /// Force every cached connection shut so the next access reopens and
    /// re-runs the schema and meta checks.
    fn close_connections() {
        let map = registry().lock().unwrap_or_else(|e| e.into_inner());
        for index in map.values() {
            if let Ok(mut slot) = index.conn.lock() {
                slot.take();
            }
        }
    }

    #[test]
    fn status_reports_readiness_count_and_path() {
        let forge = TempForge::new("status");
        let before = status(forge.path());
        assert!(!before.ready);
        assert!(!before.building);
        assert_eq!(before.note_count, 0);
        assert!(before.last_reconcile_ms.is_none());
        assert!(before.index_path.ends_with(INDEX_FILE));

        forge.write("notes/alpha.md", "one");
        forge.write("daily/2026-01-01.md", "two");
        reconcile(forge.path()).unwrap();

        let after = status(forge.path());
        assert!(after.ready);
        assert!(!after.building);
        assert_eq!(after.note_count, 2);
        assert!(after.last_reconcile_ms.unwrap() > 0);
        assert_eq!(after.index_path, before.index_path);
    }

    #[test]
    fn rebuild_discards_everything_and_indexes_from_disk_again() {
        let forge = TempForge::new("rebuild");
        forge.write("notes/alpha.md", "needle one");
        reconcile(forge.path()).unwrap();

        // A row the index believes in but disk has never had.
        handle(forge.path())
            .with_conn(false, |conn| {
                conn.execute(
                    "INSERT INTO notes(path, title, body, hash, mtime_ms, size, is_daily, is_weekly, folder) \
                     VALUES ('notes/ghost.md', 'ghost', 'needle two', 'x', 0, 0, 0, 0, NULL)",
                    [],
                )
            })
            .unwrap();
        assert_eq!(status(forge.path()).note_count, 2);

        rebuild(forge.path()).unwrap();
        assert_eq!(status(forge.path()).note_count, 1);
        assert_eq!(index_paths(&forge, "needle"), vec!["notes/alpha.md"]);
    }

    #[test]
    fn delete_for_removes_the_index_directory() {
        let forge = TempForge::new("delete");
        forge.write("notes/alpha.md", "needle");
        reconcile(forge.path()).unwrap();
        let file = PathBuf::from(status(forge.path()).index_path);
        assert!(file.exists());

        delete_for(forge.path());
        assert!(!file.exists());
        assert!(!file.parent().unwrap().exists());
        // Deleting an index that is already gone is not an error.
        delete_for(forge.path());
    }

    #[test]
    fn a_gui_write_reaches_the_index_through_the_hook() {
        let forge = TempForge::new("gui-write");
        forge.write("notes/anchor.md", "anchor");
        reconcile(forge.path()).unwrap();

        // What `save_note` does: write the file, then call the hook. The hook
        // returns immediately and the worker catches up.
        forge.write("notes/Projects/fresh.md", "a brand new thought");
        note_changed_in("notes/Projects/fresh.md", forge.path().into());
        eventually("indexed the new note", || {
            !index_paths(&forge, "thought").is_empty()
        });
        let hit = &query(forge.path(), forge.path(), "thought", 10).unwrap()[0];
        assert_eq!(hit.path, "notes/Projects/fresh.md");
        assert_eq!(hit.filename, "fresh.md");
        assert_eq!(hit.folder_path.as_deref(), Some("Projects"));
        assert!(!hit.is_daily && !hit.is_weekly);
    }

    #[test]
    fn trashing_removes_the_note_and_restoring_puts_it_back() {
        let forge = TempForge::new("trash");
        forge.write("notes/doomed.md", "perishable needle");
        reconcile(forge.path()).unwrap();
        assert_eq!(index_paths(&forge, "perishable"), vec!["notes/doomed.md"]);

        // Trash moves the file under `.trash/`, which the walk never visits.
        fs::create_dir_all(forge.path().join(".trash")).unwrap();
        fs::rename(
            forge.path().join("notes/doomed.md"),
            forge.path().join(".trash/doomed.md"),
        )
        .unwrap();
        note_removed_in("notes/doomed.md", forge.path().into());
        // The stored row, not a query: a query already hides a row whose file
        // is gone, so it can pass before the removal lands and let that
        // removal arrive after the restore below.
        eventually("dropped the trashed note", || {
            status(forge.path()).note_count == 0
        });

        fs::rename(
            forge.path().join(".trash/doomed.md"),
            forge.path().join("notes/doomed.md"),
        )
        .unwrap();
        note_changed_in("notes/doomed.md", forge.path().into());
        eventually("re-indexed the restored note", || {
            !index_paths(&forge, "perishable").is_empty()
        });
        assert_eq!(index_paths(&forge, "perishable"), vec!["notes/doomed.md"]);
    }

    #[test]
    fn the_rename_hook_moves_the_row_rather_than_copying_it() {
        let forge = TempForge::new("rename-hook");
        forge.write("daily/2026-01-01.md", "movable needle");
        reconcile(forge.path()).unwrap();

        fs::rename(
            forge.path().join("daily/2026-01-01.md"),
            forge.path().join("daily/2026-01-02.md"),
        )
        .unwrap();
        note_renamed_in(
            "daily/2026-01-01.md",
            "daily/2026-01-02.md",
            forge.path().into(),
        );
        eventually("moved the renamed row", || {
            index_paths(&forge, "movable") == vec!["daily/2026-01-02.md".to_string()]
        });
        assert_eq!(status(forge.path()).note_count, 1);
        let hit = &query(forge.path(), forge.path(), "movable", 10).unwrap()[0];
        assert!(hit.is_daily);
    }

    /// A corpus with a deliberately shared vocabulary, so most queries hit
    /// many notes and the two engines have plenty to disagree about.
    fn parity_corpus(forge: &TempForge) {
        const NOUNS: [&str; 10] = [
            "moldavite",
            "forge",
            "plugin",
            "calendar",
            "backlink",
            "template",
            "trash",
            "weekly",
            "graph",
            "encryption",
        ];
        const VERBS: [&str; 6] = [
            "renders",
            "indexes",
            "publishes",
            "migrates",
            "validates",
            "watches",
        ];
        for i in 0..200 {
            let noun = NOUNS[i % NOUNS.len()];
            let other = NOUNS[(i * 7 + 3) % NOUNS.len()];
            let verb = VERBS[i % VERBS.len()];
            // "section", not "paragraph": the scan matches substrings while
            // the index matches token prefixes, so a query like "graph" would
            // find "paragraph" in one engine only. The corpus deliberately
            // holds no word that a query term sits inside.
            let body = format!(
                "# Note {i}\n\nThe {noun} {verb} the {other} every morning.\n\n\
                 A second section about {noun} and its {other} neighbour.\n\n\
                 Closing line mentioning {verb} once more.\n"
            );
            let rel = match i % 4 {
                0 => format!("daily/2026-01-{i:03}.md"),
                1 => format!("weekly/2026-W{i:03}.md"),
                2 => format!("notes/Projects/note-{i}.md"),
                _ => format!("notes/note-{i}.md"),
            };
            forge.write(&rel, &body);
        }
    }

    #[test]
    fn parity_scan_and_index_agree_on_hits_and_fields() {
        let forge = TempForge::new("parity");
        parity_corpus(&forge);
        reconcile(forge.path()).unwrap();

        let queries = [
            "moldavite",
            "forge",
            "plugin",
            "calendar",
            "backlink",
            "template",
            "trash",
            "weekly",
            "graph",
            "encryption",
            "renders",
            "indexes",
            "publishes",
            "migrates",
            "validates",
            "watches",
            "moldav",
            "plugi",
            "calen",
            "backl",
            "templ",
            "encry",
            "morning",
            "section",
            "neighbour",
            "closing",
            "second",
            "note",
            "mentioning",
            "every",
        ];
        let trash = forge.path().join(".trash");
        for text in queries {
            let scanned = scan_notes_content_in(forge.path(), &trash, text, 500);
            let indexed = query(forge.path(), forge.path(), text, 500).expect("index answers");

            let scanned_paths: HashSet<&str> =
                scanned.iter().map(|hit| hit.path.as_str()).collect();
            let indexed_paths: HashSet<&str> =
                indexed.iter().map(|hit| hit.path.as_str()).collect();
            assert_eq!(
                scanned_paths, indexed_paths,
                "different hit set for {text:?}"
            );
            assert!(!scanned_paths.is_empty(), "{text:?} matched nothing");

            let by_path: HashMap<&str, &ContentMatch> =
                indexed.iter().map(|hit| (hit.path.as_str(), hit)).collect();
            for hit in &scanned {
                let other = by_path[hit.path.as_str()];
                assert_eq!(hit.filename, other.filename, "{text:?} {}", hit.path);
                assert_eq!(hit.snippet, other.snippet, "{text:?} {}", hit.path);
                assert_eq!(hit.line_number, other.line_number, "{text:?} {}", hit.path);
                assert_eq!(hit.match_count, other.match_count, "{text:?} {}", hit.path);
                assert_eq!(hit.is_daily, other.is_daily, "{text:?} {}", hit.path);
                assert_eq!(hit.is_weekly, other.is_weekly, "{text:?} {}", hit.path);
                assert_eq!(hit.folder_path, other.folder_path, "{text:?} {}", hit.path);
            }
        }
    }

    #[test]
    fn the_limit_the_caller_asks_for_is_respected() {
        let forge = TempForge::new("limit");
        parity_corpus(&forge);
        reconcile(forge.path()).unwrap();
        let hits = query(forge.path(), forge.path(), "note", 7).unwrap();
        assert_eq!(hits.len(), 7);
    }
}
