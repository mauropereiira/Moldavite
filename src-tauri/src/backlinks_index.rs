//! Shared in-memory backlinks index.
//!
//! Maintains an inverted index from target filename -> list of notes
//! that link to it, plus an outbound map from source path -> the index
//! keys it currently has entries under. This replaces O(n) full-disk scans
//! on every `get_backlinks` call.
//!
//! Sources are keyed by Forge-relative path (`notes/A/plan.md`) because notes in
//! different folders may share a filename. Targets stay bare filenames: a
//! `[[link]]` names a note, not a path, and passes through the wiki slug resolver.
//!
//! Both maps are updated under one write lock so they cannot disagree. Rebuilds
//! scan only visible Markdown files, never follow symlinks, and publish the new
//! state only after the scan completes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use crate::types::BacklinkInfo;
use crate::wiki::{get_link_context, note_exists_in, note_name_to_filename, parse_wiki_links};

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) from_path: String,
    pub(crate) from_note: String,
    pub(crate) from_title: String,
    pub(crate) context: String,
}

#[derive(Default)]
struct State {
    generation: u64,
    pending_root: Option<PathBuf>,
    ready: bool,
    /// Between a build's file listing and its publication, writes are queued
    /// as paths and replayed from disk, so the build cannot erase or outrun them.
    building: bool,
    queued: HashSet<String>,
    last_failure: Option<Instant>,
    /// Keyed by resolved target filename (e.g. "meeting-notes.md").
    by_target: HashMap<String, Vec<Entry>>,
    /// Keyed by source path: every `by_target` key it has entries under,
    /// resolved targets and `__stem__:` keys both, so replacing or removing a
    /// source visits only those keys. Each indexed source has an entry, even
    /// with no links.
    outbound: HashMap<String, HashSet<String>>,
    /// The Forge the published index was built from, and which directory it
    /// was then.
    root: Option<PathBuf>,
    root_identity: Option<(u64, u64)>,
    /// `(mtime, size)` of each source as last read from disk by a build or a
    /// reconcile. Any other write drops the entry, so the next reconcile reads
    /// that note again instead of trusting a stat it never saw.
    stats: HashMap<String, FileStat>,
}

type FileStat = (i64, i64);

#[cfg(unix)]
fn directory_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn directory_identity(_: &Path) -> Option<(u64, u64)> {
    None
}

fn file_stat(path: &Path) -> Option<FileStat> {
    let metadata = fs::metadata(path).ok()?;
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as i64);
    Some((mtime, metadata.len() as i64))
}

/// What a reconcile found: every note it stat'ed, and the ones it re-read or dropped.
#[derive(Debug, Default)]
pub(crate) struct ReconcileReport {
    /// The Forge reconciled, which a Forge switch may already have retired.
    pub(crate) root: PathBuf,
    pub(crate) checked: usize,
    pub(crate) reindexed: Vec<String>,
    pub(crate) removed: Vec<String>,
}

/// How long a query waits before trying again to build an index whose last
/// build failed, instead of rescanning the whole Forge on every call.
const FAILED_BUILD_RETRY_AFTER: Duration = Duration::from_secs(30);

pub(crate) struct BacklinksIndex {
    inner: RwLock<State>,
    build: Mutex<()>,
    reconcile: Mutex<()>,
}

/// Resolver converts a raw link name (e.g. "Meeting Notes" or "2026-01-02")
/// into a concrete filename. The real implementation uses `wiki::note_exists_in`
/// which hits disk; tests may inject a pure resolver.
pub(crate) type Resolver = dyn Fn(&str) -> String + Send + Sync;

#[cfg(test)]
thread_local! {
    static AFTER_COLLECT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static AFTER_RECONCILE_SCAN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Writes from a watcher or iCloud batch, which apply only while the index
/// still serves the Forge that was active when the batch began.
#[derive(Clone, Copy)]
pub(crate) struct ForgeBacklinks<'a> {
    index: &'a BacklinksIndex,
    generation: u64,
}

impl ForgeBacklinks<'_> {
    pub(crate) fn update_note(&self, path: &str, content: &str) {
        let entries = entries_for(path, content, &default_resolver);
        self.index
            .write_source(Some(self.generation), false, path, Some(entries), None);
    }

    pub(crate) fn remove_note(&self, path: &str) {
        self.index
            .write_source(Some(self.generation), false, path, None, None);
    }

    pub(crate) fn is_ready(&self) -> bool {
        let state = self.index.read();
        state.ready && state.generation == self.generation
    }

    pub(crate) fn sources_under(&self, dir: &str) -> Vec<String> {
        self.index.sources_under(dir)
    }
}

fn default_resolver(name: &str) -> String {
    match crate::paths::get_notes_dir() {
        Ok(root) => resolve_in(&root, name),
        Err(_) => note_name_to_filename(name),
    }
}

fn resolve_in(root: &Path, name: &str) -> String {
    match note_exists_in(root, name) {
        Ok((_, target)) if !target.is_empty() => target,
        _ => note_name_to_filename(name),
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Mirrors what a rebuild scans, so a watcher update cannot admit a note a
/// restart would drop.
pub(crate) fn is_indexed_path(rel: &str) -> bool {
    let Some((top, rest)) = rel.split_once('/') else {
        return false;
    };
    let flat = match top {
        "daily" | "weekly" => true,
        "notes" => false,
        _ => return false,
    };
    if !rest.ends_with(".md") || (flat && rest.contains('/')) {
        return false;
    }
    rest.split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.'))
}

/// `note_root` must be a Forge's `daily`, `weekly` or `notes` directory; its
/// name becomes the path's first component.
pub(crate) fn source_path_under(note_root: &Path, abs: &Path) -> Option<String> {
    let top = note_root.file_name()?.to_str()?;
    let rel = abs.strip_prefix(note_root).ok()?;
    let mut path = top.to_string();
    for part in rel.components() {
        path.push('/');
        path.push_str(part.as_os_str().to_str()?);
    }
    Some(path)
}

fn extract_title(content: &str, fallback: &str) -> String {
    content
        .lines()
        .find(|line| line.starts_with("# "))
        .map(|line| line.trim_start_matches("# ").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

impl BacklinksIndex {
    pub(crate) fn new() -> Self {
        Self {
            inner: RwLock::new(State::default()),
            build: Mutex::new(()),
            reconcile: Mutex::new(()),
        }
    }

    fn read(&self) -> RwLockReadGuard<'_, State> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn generation(&self) -> u64 {
        self.read().generation
    }

    pub(crate) fn for_generation(&self, generation: u64) -> ForgeBacklinks<'_> {
        ForgeBacklinks {
            index: self,
            generation,
        }
    }

    #[cfg(test)]
    pub(crate) fn current(&self) -> ForgeBacklinks<'_> {
        self.for_generation(self.generation())
    }

    #[cfg(test)]
    pub(crate) fn is_ready(&self) -> bool {
        self.read().ready
    }

    #[cfg(test)]
    pub(crate) fn mark_ready_for_test(&self) {
        self.inner.write().unwrap().ready = true;
    }

    pub(crate) fn prepare_rebuild(self: Arc<Self>, target: PathBuf) -> impl FnOnce() {
        let generation = {
            let mut state = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            state.generation += 1;
            state.pending_root = Some(target);
            state.ready = false;
            state.building = false;
            state.queued.clear();
            state.last_failure = None;
            state.root = None;
            state.root_identity = None;
            state.stats.clear();
            state.generation
        };
        move || {
            if self.read().generation == generation {
                drop(self.ensure_built_from(crate::paths::get_notes_dir));
            }
        }
    }

    pub(crate) fn rebuild_from_disk(&self) {
        self.rebuild_from(crate::paths::get_notes_dir);
    }

    fn rebuild_from(&self, notes_dir: impl FnOnce() -> Result<PathBuf, String>) {
        let _build = self.build.lock().unwrap_or_else(PoisonError::into_inner);
        self.rebuild_locked(notes_dir);
    }

    pub(crate) fn query(&self, filename: &str) -> Vec<BacklinkInfo> {
        self.ensure_built_from(crate::paths::get_notes_dir)
            .get(filename, crate::wiki::link_stem(filename))
    }

    fn ensure_built_from(
        &self,
        notes_dir: impl Fn() -> Result<PathBuf, String>,
    ) -> RwLockReadGuard<'_, State> {
        let _build = self.build.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let state = self.read();
            if state.ready
                && state.root.as_deref().map(directory_identity) != Some(state.root_identity)
            {
                drop(state);
                self.retire_replaced();
                continue;
            }
            if state.ready
                || state
                    .last_failure
                    .is_some_and(|at| at.elapsed() < FAILED_BUILD_RETRY_AFTER)
            {
                return state;
            }
            drop(state);
            self.rebuild_locked(&notes_dir);
        }
    }

    /// The Forge the index was built from was lost or replaced: nothing in it
    /// may answer for whatever is there now.
    fn retire_replaced(&self) {
        let mut state = self.inner.write().unwrap_or_else(PoisonError::into_inner);
        log::info!("backlinks index: its Forge was lost or replaced; rebuilding");
        state.generation += 1;
        state.ready = false;
        state.root = None;
        state.root_identity = None;
        state.last_failure = None;
        state.queued.clear();
        state.by_target.clear();
        state.outbound.clear();
        state.stats.clear();
    }

    fn rebuild_locked(&self, notes_dir: impl FnOnce() -> Result<PathBuf, String>) {
        let (generation, pending_root) = {
            let mut state = self.inner.write().unwrap_or_else(PoisonError::into_inner);
            state.ready = false;
            state.building = true;
            (state.generation, state.pending_root.clone())
        };
        let root = match pending_root.map_or_else(notes_dir, Ok) {
            Ok(root) => root,
            Err(error) => {
                log::warn!("backlinks index rebuild skipped: {error}");
                let mut state = self.inner.write().unwrap_or_else(PoisonError::into_inner);
                if state.generation == generation {
                    state.last_failure = Some(Instant::now());
                    state.building = false;
                    state.queued.clear();
                }
                return;
            }
        };
        let mut files = Vec::new();
        collect_md_files(&root.join("daily"), "daily", false, &mut files);
        collect_md_files(&root.join("weekly"), "weekly", false, &mut files);
        collect_md_files(&root.join("notes"), "notes", true, &mut files);
        #[cfg(test)]
        if let Some(hook) = AFTER_COLLECT.with(|hook| hook.borrow_mut().take()) {
            hook();
        }

        {
            let mut state = match self.inner.write() {
                Ok(g) => g,
                Err(poisoned) => {
                    log::warn!("backlinks index lock poisoned during rebuild; recovering");
                    poisoned.into_inner()
                }
            };
            if state.generation != generation {
                return;
            }
            state.by_target.clear();
            state.outbound.clear();
            state.stats.clear();
        }

        // Resolved against the root found above: `default_resolver` reads
        // config.json twice per link.
        let resolve_root = root.clone();
        let resolver = move |name: &str| resolve_in(&resolve_root, name);
        for (relative, path) in files {
            if self.read().generation != generation {
                return;
            }
            if crate::commands::notes::has_locked_sibling(&path)
                || !crate::cloud_forge::has_local_bytes(&path)
            {
                continue;
            }
            let stat = file_stat(&path);
            match fs::read_to_string(&path) {
                Ok(content) => {
                    let body = crate::frontmatter::parse_note(&content).body;
                    let entries = entries_for(&relative, &body, &resolver);
                    self.write_source(Some(generation), true, &relative, Some(entries), stat);
                }
                Err(err) => log::warn!("backlinks index: failed to read {:?}: {}", path, err),
            }
        }

        loop {
            let queued = {
                let mut state = self.inner.write().unwrap_or_else(PoisonError::into_inner);
                if state.generation != generation {
                    return;
                }
                if state.queued.is_empty() {
                    state.last_failure = None;
                    state.pending_root = None;
                    state.root_identity = directory_identity(&root);
                    state.root = Some(root.clone());
                    state.building = false;
                    state.ready = true;
                    return;
                }
                std::mem::take(&mut state.queued)
            };
            for relative in queued {
                let body = read_indexable(&root, &relative);
                let entries = body.map(|body| entries_for(&relative, &body, &resolver));
                self.write_source(Some(generation), true, &relative, entries, None);
            }
        }
    }

    /// `None` entries remove the source. A write from an older Forge is dropped,
    /// and reports `false`; one made while a build runs is queued for its replay.
    /// `stat` is the file state `entries` were read from, when they came from disk.
    fn write_source(
        &self,
        generation: Option<u64>,
        from_build: bool,
        path: &str,
        entries: Option<Vec<(String, Entry)>>,
        stat: Option<FileStat>,
    ) -> bool {
        let mut state = match self.inner.write() {
            Ok(g) => g,
            Err(poisoned) => {
                log::warn!("backlinks index lock poisoned during update; recovering");
                poisoned.into_inner()
            }
        };
        if generation.is_some_and(|generation| generation != state.generation) {
            return false;
        }
        if state.building && !from_build {
            state.queued.insert(path.to_string());
            return true;
        }
        remove_source(&mut state, path);
        match stat.filter(|_| entries.is_some()) {
            Some(stat) => state.stats.insert(path.to_string(), stat),
            None => state.stats.remove(path),
        };
        let Some(entries) = entries else {
            return true;
        };
        let mut keys = HashSet::new();
        for (key, entry) in entries {
            keys.insert(key.clone());
            state.by_target.entry(key).or_default().push(entry);
        }
        state.outbound.insert(path.to_string(), keys);
        true
    }

    /// `path` is Forge-relative, e.g. `notes/A/plan.md`. Uses the real on-disk resolver.
    pub(crate) fn update_note(&self, path: &str, content: &str) {
        self.update_note_with(path, content, &default_resolver);
    }

    /// Same as `update_note` but allows injecting a resolver for tests.
    pub(crate) fn update_note_with(&self, path: &str, content: &str, resolver: &Resolver) {
        let entries = entries_for(path, content, resolver);
        self.write_source(None, false, path, Some(entries), None);
    }

    pub(crate) fn remove_note(&self, path: &str) {
        self.write_source(None, false, path, None, None);
    }

    /// `old` and `new` are Forge-relative paths.
    pub(crate) fn rename_note(&self, old: &str, new: &str, new_content: &str) {
        self.remove_note(old);
        self.update_note(new, new_content);
    }

    /// Re-keys sources under `old_prefix` (e.g. `notes/A`). Filenames are
    /// unchanged, so no target moves.
    pub(crate) fn move_folder(&self, old_prefix: &str, new_prefix: &str) {
        let old_dir = format!("{}/", old_prefix.trim_end_matches('/'));
        let new_dir = format!("{}/", new_prefix.trim_end_matches('/'));
        let moved = |path: &str| {
            path.strip_prefix(&old_dir)
                .map(|rest| format!("{new_dir}{rest}"))
        };
        let mut state = match self.inner.write() {
            Ok(g) => g,
            Err(poisoned) => {
                log::warn!("backlinks index lock poisoned during folder move; recovering");
                poisoned.into_inner()
            }
        };
        for entries in state.by_target.values_mut() {
            for entry in entries.iter_mut() {
                if let Some(path) = moved(&entry.from_path) {
                    entry.from_path = path;
                }
            }
        }
        let mut outbound: HashMap<String, HashSet<String>> = HashMap::new();
        for (path, keys) in std::mem::take(&mut state.outbound) {
            outbound
                .entry(moved(&path).unwrap_or(path))
                .or_default()
                .extend(keys);
        }
        state.outbound = outbound;
        let stats = std::mem::take(&mut state.stats);
        state.stats = stats
            .into_iter()
            .map(|(path, stat)| (moved(&path).unwrap_or(path), stat))
            .collect();
    }

    /// Indexed source paths that start with `dir` (`notes/A/`).
    pub(crate) fn sources_under(&self, dir: &str) -> Vec<String> {
        let state = match self.inner.read() {
            Ok(g) => g,
            Err(poisoned) => {
                log::warn!("backlinks index lock poisoned during read; recovering");
                poisoned.into_inner()
            }
        };
        state
            .outbound
            .keys()
            .filter(|path| path.starts_with(dir))
            .cloned()
            .collect()
    }

    pub(crate) fn remove_all(&self) {
        let mut state = match self.inner.write() {
            Ok(g) => g,
            Err(poisoned) => {
                log::warn!("backlinks index lock poisoned during clear; recovering");
                poisoned.into_inner()
            }
        };
        state.by_target.clear();
        state.outbound.clear();
        state.stats.clear();
    }

    /// Bring a built index in line with disk without rebuilding it: one stat per
    /// note, a read only for notes whose `(mtime, size)` moved or that are new,
    /// and a drop for notes that are gone. Runs against the Forge the index was
    /// built from, and stops writing the moment a Forge switch retires that
    /// index. `None` when there was nothing to reconcile: no built index, a
    /// build already running, or a switch overtook this pass.
    pub(crate) fn reconcile_with_disk(&self) -> Option<ReconcileReport> {
        let _one = self
            .reconcile
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (generation, root, stats, sources) = {
            let state = self.read();
            if !state.ready || state.building {
                return None;
            }
            (
                state.generation,
                state.root.clone()?,
                state.stats.clone(),
                state.outbound.keys().cloned().collect::<HashSet<_>>(),
            )
        };
        let mut files = Vec::new();
        collect_md_files(&root.join("daily"), "daily", false, &mut files);
        collect_md_files(&root.join("weekly"), "weekly", false, &mut files);
        collect_md_files(&root.join("notes"), "notes", true, &mut files);
        #[cfg(test)]
        if let Some(hook) = AFTER_RECONCILE_SCAN.with(|hook| hook.borrow_mut().take()) {
            hook();
        }

        let resolve_root = root.clone();
        let resolver = move |name: &str| resolve_in(&resolve_root, name);
        let mut report = ReconcileReport {
            root: root.clone(),
            checked: files.len(),
            ..ReconcileReport::default()
        };
        let mut on_disk: HashSet<&str> = HashSet::with_capacity(files.len());
        for (relative, path) in &files {
            on_disk.insert(relative);
            let stat = file_stat(path);
            if stat.is_some() && stats.get(relative) == stat.as_ref() {
                continue;
            }
            if self.read().generation != generation {
                return None;
            }
            let body = read_indexable(&root, relative);
            // Locked, evicted or unreadable, and not indexed: nothing to undo.
            if body.is_none() && !sources.contains(relative) {
                continue;
            }
            let entries = body.map(|body| entries_for(relative, &body, &resolver));
            if !self.write_source(Some(generation), false, relative, entries, stat) {
                return None;
            }
            report.reindexed.push(relative.clone());
        }
        let gone: HashSet<&String> = stats
            .keys()
            .chain(sources.iter())
            .filter(|path| !on_disk.contains(path.as_str()))
            .collect();
        for path in gone {
            if !self.write_source(Some(generation), false, path, None, None) {
                return None;
            }
            report.removed.push(path.clone());
        }
        (self.read().generation == generation).then_some(report)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, target_filename: &str, note_stem: &str) -> Vec<BacklinkInfo> {
        self.read().get(target_filename, note_stem)
    }
}

impl State {
    fn get(&self, target_filename: &str, note_stem: &str) -> Vec<BacklinkInfo> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<BacklinkInfo> = Vec::new();

        let push = |entries: &[Entry], seen: &mut HashSet<String>, out: &mut Vec<BacklinkInfo>| {
            for e in entries {
                // Don't include self-links
                if e.from_note == target_filename {
                    continue;
                }
                if seen.insert(e.from_path.clone()) {
                    out.push(BacklinkInfo {
                        from_path: e.from_path.clone(),
                        from_note: e.from_note.clone(),
                        from_title: e.from_title.clone(),
                        context: e.context.clone(),
                    });
                }
            }
        };

        if let Some(entries) = self.by_target.get(target_filename) {
            push(entries, &mut seen, &mut out);
        }
        let stem_key = format!("__stem__:{}", note_stem);
        if let Some(entries) = self.by_target.get(&stem_key) {
            push(entries, &mut seen, &mut out);
        }

        out
    }
}

fn remove_source(state: &mut State, from_path: &str) {
    let Some(keys) = state.outbound.remove(from_path) else {
        return;
    };
    for key in keys {
        if let Some(entries) = state.by_target.get_mut(&key) {
            entries.retain(|e| e.from_path != from_path);
            if entries.is_empty() {
                state.by_target.remove(&key);
            }
        }
    }
}

/// The `by_target` keys and entries one source contributes: resolved targets
/// and raw `__stem__:` names both.
fn entries_for(path: &str, content: &str, resolver: &Resolver) -> Vec<(String, Entry)> {
    let filename = leaf(path);
    let title = extract_title(content, filename);
    let link_names = parse_wiki_links(content);

    // Resolve targets and compute contexts (both slug-style and raw-name keys).
    let mut new_entries: Vec<(String, Entry)> = Vec::new();

    for raw in &link_names {
        let stem = crate::wiki::link_stem(raw);
        if stem.is_empty() {
            continue;
        }
        let resolved = resolver(raw);
        let context = get_link_context(content, raw);

        let entry = Entry {
            from_path: path.to_string(),
            from_note: filename.to_string(),
            from_title: title.clone(),
            context,
        };

        if !resolved.is_empty() {
            new_entries.push((resolved, entry.clone()));
        }

        // Also key by the raw name stem (e.g. "Meeting Notes") so that
        // consumers searching by bare note-name stem can find entries
        // even when the target isn't resolvable on disk yet.
        let stem_key = format!("__stem__:{stem}");
        new_entries.push((stem_key, entry));
    }
    new_entries
}

/// A rebuild's guards for one Forge-relative path: the body to index, or
/// `None` when a rebuild would skip it.
fn read_indexable(root: &Path, relative: &str) -> Option<String> {
    let path = root.join(relative);
    let readable = is_indexed_path(relative)
        && fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
        && crate::validation::validate_path_within_base(&path, root).is_ok()
        && !crate::commands::notes::has_locked_sibling(&path)
        && crate::cloud_forge::has_local_bytes(&path);
    readable
        .then(|| fs::read_to_string(&path).ok())
        .flatten()
        .map(|raw| crate::frontmatter::parse_note(&raw).body)
}

fn collect_md_files(dir: &Path, rel_dir: &str, recursive: bool, out: &mut Vec<(String, PathBuf)>) {
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(err) => {
            log::warn!("backlinks index: failed to read {:?}: {}", dir, err);
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if recursive && kind.is_dir() && !name.starts_with('.') {
            collect_md_files(&path, &format!("{rel_dir}/{name}"), true, out);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            out.push((format!("{rel_dir}/{name}"), path));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_indexes_explicit_and_legacy_links_under_the_bare_target() {
        let root = std::env::temp_dir().join(format!("moldavite-links-{}", rand::random::<u64>()));
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/target.md"), "# Target").unwrap();
        fs::write(root.join("notes/plain.md"), "See [[target.md]]").unwrap();
        fs::write(
            root.join("notes/legacy.md"),
            r#"See <wiki-link data-target="target.md">Label</wiki-link>"#,
        )
        .unwrap();
        fs::write(root.join("notes/both.md"), "[[target]] [[Label|target.MD]]").unwrap();
        let index = BacklinksIndex::new();
        index.rebuild_from(|| Ok(root.clone()));

        let mut rows = index
            .ensure_built_from(|| Ok(root.clone()))
            .get("target.md", "target");
        fs::remove_dir_all(root).unwrap();
        rows.sort_by_key(|row| row.from_path.clone());
        assert_eq!(
            rows.iter()
                .map(|row| row.from_path.as_str())
                .collect::<Vec<_>>(),
            ["notes/both.md", "notes/legacy.md", "notes/plain.md"]
        );
        assert!(rows[1].context.contains("Label"));
        assert!(rows[2].context.contains("[[target.md]]"));
        assert!(index.get("targetmd.md", "targetmd").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn medium_9_an_index_retires_when_its_forge_is_replaced_or_lost() {
        let base = std::env::temp_dir().join(format!("moldavite-retire-{}", rand::random::<u64>()));
        let root = base.join("Forge");
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/source.md"), "See [[target]]").unwrap();
        let index = BacklinksIndex::new();
        let links = |notes_dir: Result<PathBuf, String>| {
            index
                .ensure_built_from(|| notes_dir.clone())
                .get("target.md", "target")
                .len()
        };
        assert_eq!(links(Ok(root.clone())), 1);

        fs::rename(&root, base.join("Forge old")).unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/source.md"), "No links here").unwrap();
        assert_eq!(links(Ok(root.clone())), 0);

        fs::write(root.join("notes/source.md"), "See [[target]]").unwrap();
        index.rebuild_from(|| Ok(root.clone()));
        assert_eq!(links(Ok(root.clone())), 1);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(links(Err("The folder is unavailable".into())), 0);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn wiki_index_keeps_literal_md_in_file_stems() {
        let index = BacklinksIndex::new();
        index.mark_ready_for_test();
        index.update_note_with("notes/source.md", "[[target.md]]", &note_name_to_filename);
        assert!(index.query("target.md.md").is_empty());
        index.update_note_with(
            "notes/source.md",
            "[[target.md.md]]",
            &note_name_to_filename,
        );
        assert_eq!(index.query("targetmd.md").len(), 1);
        assert!(index.query("target.md").is_empty());
    }

    #[test]
    fn query_waits_for_a_forge_switch_even_when_the_previous_index_was_ready() {
        let root = std::env::temp_dir().join(format!("moldavite-switch-{}", rand::random::<u64>()));
        for forge in ["old", "new"] {
            let notes = root.join(forge).join("notes");
            fs::create_dir_all(&notes).unwrap();
            fs::write(notes.join(format!("{forge}.md")), "[[target]]").unwrap();
        }
        let index = BacklinksIndex::new();
        index.rebuild_from(|| Ok(root.join("old")));
        assert_eq!(sources(&index), ["notes/old.md"]);
        let (started, running) = std::sync::mpsc::channel();
        let (resume, paused) = std::sync::mpsc::channel();
        let rows = std::thread::scope(|scope| {
            let new = root.join("new");
            let index = &index;
            scope.spawn(move || {
                index.rebuild_from(|| {
                    started.send(()).unwrap();
                    paused.recv().unwrap();
                    Ok(new)
                })
            });
            running.recv().unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let rows = index.query("target.md");
                send.send(rows).unwrap();
            });
            let early = receive.recv_timeout(Duration::from_millis(100));
            resume.send(()).unwrap();
            early.unwrap_or_else(|_| receive.recv().unwrap())
        });
        fs::remove_dir_all(root).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].from_path, "notes/new.md");
    }

    #[test]
    fn only_the_latest_scheduled_forge_can_publish_backlinks() {
        let root = std::env::temp_dir().join(format!("moldavite-queued-{}", rand::random::<u64>()));
        for forge in ["first", "last"] {
            let notes = root.join(forge).join("notes");
            fs::create_dir_all(&notes).unwrap();
            fs::write(notes.join(format!("{forge}.md")), "[[target]]").unwrap();
        }
        let index = Arc::new(BacklinksIndex::new());
        index.rebuild_from(|| Ok(root.join("first")));
        let stale = index.clone().prepare_rebuild(root.join("first"));
        assert!(!index.is_ready());
        let latest = index.clone().prepare_rebuild(root.join("last"));
        stale();
        assert!(!index.is_ready());
        let rows = index.query("target.md");
        latest();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].from_path, "notes/last.md");
        assert_eq!(sources(&index), ["notes/last.md"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_switch_during_a_running_build_keeps_the_new_forge_pending() {
        let root =
            std::env::temp_dir().join(format!("moldavite-pending-{}", rand::random::<u64>()));
        fs::create_dir_all(root.join("new/notes")).unwrap();
        fs::write(root.join("new/notes/source.md"), "[[target]]").unwrap();
        let index = Arc::new(BacklinksIndex::new());
        let mut queued = None;
        index.rebuild_from(|| {
            queued = Some(index.clone().prepare_rebuild(root.join("new")));
            Ok(root.join("old"))
        });
        assert!(!index.is_ready());
        queued.unwrap()();
        fs::remove_dir_all(root).unwrap();
        assert!(index.is_ready());
        assert_eq!(sources(&index), ["notes/source.md"]);
    }

    #[test]
    fn safety_backlinks_collects_paths_without_bodies() {
        let root = std::env::temp_dir().join(format!("moldavite-paths-{}", rand::random::<u64>()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("plan.md"), "unlinked prose [[target]]").unwrap();
        let mut files = Vec::new();
        collect_md_files(&root, "daily", false, &mut files);
        collect_md_files(&root, "notes", true, &mut files);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|(_, path)| *path == root.join("plan.md")));
    }

    #[test]
    fn safety_rebuild_omits_interrupted_locks() {
        let root = std::env::temp_dir().join(format!("moldavite-twins-{}", rand::random::<u64>()));
        for dir in ["daily", "weekly", "notes/Projects"] {
            let folder = root.join(dir);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("plan.md"), "private [[target]]").unwrap();
            fs::write(folder.join("plan.md.locked"), "locked").unwrap();
        }
        let index = BacklinksIndex::new();
        index.rebuild_from(|| Ok(root.clone()));
        fs::remove_dir_all(root).unwrap();
        assert!(index.get("target.md", "target").is_empty());
    }

    /// Test resolver that slugifies using the same rule as `note_name_to_filename`.
    fn slug_resolver(name: &str) -> String {
        let slug = name
            .to_lowercase()
            .trim()
            .replace(' ', "-")
            .replace(|c: char| !c.is_alphanumeric() && c != '-', "");
        format!("{}.md", slug)
    }

    #[test]
    fn a_failed_build_is_not_repeated_by_every_query() {
        let idx = BacklinksIndex::new();
        let attempts = std::cell::Cell::new(0);
        for _ in 0..3 {
            let _state = idx.ensure_built_from(|| {
                attempts.set(attempts.get() + 1);
                Err("no Forge".to_string())
            });
        }
        assert_eq!(attempts.get(), 1);
        assert!(!idx.is_ready());
        assert!(idx.get("target.md", "Target").is_empty());
    }

    #[test]
    fn a_query_waits_for_the_running_build_instead_of_starting_another() {
        let idx = std::sync::Arc::new(BacklinksIndex::new());
        let empty_forge = std::env::temp_dir().join(format!(
            "moldavite-backlinks-wait-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let builder = {
            let idx = idx.clone();
            std::thread::spawn(move || {
                idx.rebuild_from(|| {
                    started_tx.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(100));
                    Ok(empty_forge)
                })
            })
        };
        started_rx.recv().unwrap();

        drop(idx.ensure_built_from(|| panic!("a second build started while one was running")));

        assert!(idx.is_ready());
        builder.join().unwrap();
    }

    #[test]
    fn update_note_indexes_outgoing_links() {
        let idx = BacklinksIndex::new();
        idx.update_note_with(
            "source.md",
            "# Source\nSee [[Meeting Notes]] and [[Project Plan]].",
            &slug_resolver,
        );

        let links = idx.get("meeting-notes.md", "Meeting Notes");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].from_note, "source.md");
        assert_eq!(links[0].from_title, "Source");
        assert!(links[0].context.contains("Meeting Notes"));

        let links = idx.get("project-plan.md", "Project Plan");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].from_note, "source.md");
    }

    #[test]
    fn update_note_replaces_previous_entries() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("a.md", "# A\n[[Target]]", &slug_resolver);
        assert_eq!(idx.get("target.md", "Target").len(), 1);

        // Rewrite source to no longer link to Target.
        idx.update_note_with("a.md", "# A\nno links here", &slug_resolver);
        assert_eq!(idx.get("target.md", "Target").len(), 0);
    }

    #[test]
    fn remove_note_drops_entries() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("a.md", "# A\n[[Target]]", &slug_resolver);
        idx.update_note_with("b.md", "# B\n[[Target]]", &slug_resolver);
        assert_eq!(idx.get("target.md", "Target").len(), 2);

        idx.remove_note("a.md");
        let remaining = idx.get("target.md", "Target");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].from_note, "b.md");
    }

    #[test]
    fn rename_note_leaves_incoming_links_until_the_source_changes() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("b.md", "[[a]]", &slug_resolver);
        idx.rename_note("a.md", "renamed.md", "# Renamed\n");
        assert!(idx.get("renamed.md", "renamed").is_empty());
        assert_eq!(idx.get("a.md", "a").len(), 1);
        idx.update_note_with("b.md", "[[renamed]]", &slug_resolver);
        assert!(idx.get("a.md", "a").is_empty());
        assert_eq!(idx.get("renamed.md", "renamed").len(), 1);
    }

    #[test]
    fn get_deduplicates_by_from_note() {
        let idx = BacklinksIndex::new();
        // Same source links to the same target twice.
        idx.update_note_with(
            "a.md",
            "# A\n[[Target]] and again [[Target]]",
            &slug_resolver,
        );
        let links = idx.get("target.md", "Target");
        assert_eq!(links.len(), 1);
    }

    #[test]
    fn self_links_are_excluded() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("a.md", "# A\n[[a]]", &slug_resolver);
        assert_eq!(idx.get("a.md", "a").len(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_flat_scan_never_follows_a_symlink() {
        // The recursive standalone walk already skipped symlinks; the flat
        // daily/weekly walk used `is_file()`, which follows them, so a link
        // planted in `daily/` pulled a file from outside the Forge into the
        // index (filename, title and a context snippet of its contents).
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!(
            "moldavite-backlinks-symlink-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let daily = root.join("daily");
        fs::create_dir_all(&daily).unwrap();
        let outside = root.join("outside.md");
        fs::write(&outside, "# Outside\nnot a note in this Forge\n").unwrap();
        symlink(&outside, daily.join("2026-01-01.md")).unwrap();
        fs::write(daily.join("2026-01-02.md"), "# Real\n").unwrap();

        let mut files = Vec::new();
        collect_md_files(&daily, "daily", false, &mut files);

        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["daily/2026-01-02.md"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn same_named_notes_in_different_folders_keep_their_own_links() {
        let root = std::env::temp_dir().join(format!(
            "moldavite-backlinks-same-name-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("notes/A")).unwrap();
        fs::create_dir_all(root.join("notes/B")).unwrap();
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::write(root.join("notes/A/plan.md"), "# Plan A\n[[Target]]\n").unwrap();
        fs::write(root.join("notes/B/plan.md"), "# Plan B\n[[Target]]\n").unwrap();
        fs::write(root.join("daily/2026-01-01.md"), "# Daily\n[[Target]]\n").unwrap();
        fs::write(
            root.join("notes/2026-01-01.md"),
            "# Standalone\n[[Target]]\n",
        )
        .unwrap();

        let idx = BacklinksIndex::new();
        idx.rebuild_from(|| Ok(root.clone()));

        assert_eq!(
            sources(&idx),
            [
                "daily/2026-01-01.md",
                "notes/2026-01-01.md",
                "notes/A/plan.md",
                "notes/B/plan.md"
            ]
        );

        idx.update_note_with("notes/A/plan.md", "# Plan A\nno links", &slug_resolver);
        idx.remove_note("daily/2026-01-01.md");
        assert_eq!(sources(&idx), ["notes/2026-01-01.md", "notes/B/plan.md"]);
        let links = idx.get("target.md", "Target");
        let plan = links.iter().find(|l| l.from_note == "plan.md").unwrap();
        assert_eq!(plan.from_path, "notes/B/plan.md");
        assert_eq!(plan.from_title, "Plan B");

        let _ = fs::remove_dir_all(&root);
    }

    fn sources(idx: &BacklinksIndex) -> Vec<String> {
        let mut paths: Vec<String> = idx
            .get("target.md", "Target")
            .into_iter()
            .map(|link| link.from_path)
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn moving_a_folder_rekeys_only_the_sources_inside_it() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("notes/A/plan.md", "[[Target]]", &slug_resolver);
        idx.update_note_with("notes/A/Deep/plan.md", "[[Target]]", &slug_resolver);
        idx.update_note_with("notes/AB/plan.md", "[[Target]]", &slug_resolver);

        idx.move_folder("notes/A", "notes/Archive/A");

        assert_eq!(
            sources(&idx),
            [
                "notes/AB/plan.md",
                "notes/Archive/A/Deep/plan.md",
                "notes/Archive/A/plan.md"
            ]
        );
        idx.update_note_with("notes/Archive/A/plan.md", "no links", &slug_resolver);
        idx.remove_note("notes/Archive/A/Deep/plan.md");
        assert_eq!(sources(&idx), ["notes/AB/plan.md"]);
    }

    #[test]
    fn indexed_paths_match_what_a_rebuild_scans() {
        assert!(is_indexed_path("daily/2026-01-01.md"));
        assert!(is_indexed_path("weekly/2026-W01.md"));
        assert!(is_indexed_path("notes/A/B/plan.md"));
        assert!(!is_indexed_path("daily/nested/2026-01-01.md"));
        assert!(!is_indexed_path("notes/.hidden/plan.md"));
        assert!(!is_indexed_path("templates/plan.md"));
        assert!(!is_indexed_path("notes/plan.md.locked"));
        assert!(!is_indexed_path("plan.md"));
    }

    /// The index before sources tracked their keys: every update scanned every
    /// key, and every link resolved through the active Forge's config.
    #[derive(Default)]
    struct OldIndex {
        by_target: HashMap<String, Vec<Entry>>,
    }

    impl OldIndex {
        fn remove(&mut self, path: &str) {
            for entries in self.by_target.values_mut() {
                entries.retain(|e| e.from_path != path);
            }
            self.by_target.retain(|_, entries| !entries.is_empty());
        }

        fn update(&mut self, path: &str, content: &str, resolver: &Resolver) {
            let filename = leaf(path);
            let title = extract_title(content, filename);
            let mut new_entries = Vec::new();
            for raw in parse_wiki_links(content) {
                let resolved = resolver(&raw);
                let entry = Entry {
                    from_path: path.to_string(),
                    from_note: filename.to_string(),
                    from_title: title.clone(),
                    context: get_link_context(content, &raw),
                };
                if !resolved.is_empty() {
                    new_entries.push((resolved, entry.clone()));
                }
                new_entries.push((format!("__stem__:{raw}"), entry));
            }
            self.remove(path);
            for (key, entry) in new_entries {
                self.by_target.entry(key).or_default().push(entry);
            }
        }

        fn rename(&mut self, old: &str, new: &str, content: &str, resolver: &Resolver) {
            self.remove(old);
            self.update(new, content, resolver);
        }

        fn move_folder(&mut self, old_prefix: &str, new_prefix: &str) {
            let old_dir = format!("{old_prefix}/");
            for entries in self.by_target.values_mut() {
                for entry in entries.iter_mut() {
                    if let Some(rest) = entry.from_path.strip_prefix(&old_dir) {
                        entry.from_path = format!("{new_prefix}/{rest}");
                    }
                }
            }
        }
    }

    fn old_resolver(root: &Path, name: &str) -> String {
        match note_exists_in(root, name) {
            Ok((_, target)) => {
                if target.is_empty() {
                    note_name_to_filename(name)
                } else {
                    target
                }
            }
            Err(_) => note_name_to_filename(name),
        }
    }

    type Snapshot = Vec<(String, Vec<(String, String, String, String)>)>;

    fn snapshot(by_target: &HashMap<String, Vec<Entry>>) -> Snapshot {
        let mut keys: Vec<_> = by_target
            .iter()
            .map(|(key, entries)| {
                let entries = entries
                    .iter()
                    .map(|e| {
                        (
                            e.from_path.clone(),
                            e.from_note.clone(),
                            e.from_title.clone(),
                            e.context.clone(),
                        )
                    })
                    .collect();
                (key.clone(), entries)
            })
            .collect();
        keys.sort();
        keys
    }

    fn index_snapshot(idx: &BacklinksIndex) -> Snapshot {
        let state = idx.inner.read().unwrap();
        for (path, keys) in &state.outbound {
            for key in keys {
                assert!(
                    state.by_target[key].iter().any(|e| &e.from_path == path),
                    "{path} lists {key} but has no entry there"
                );
            }
        }
        for (key, entries) in &state.by_target {
            for e in entries {
                assert!(
                    state.outbound[&e.from_path].contains(key),
                    "{} has an entry under {key} it does not list",
                    e.from_path
                );
            }
        }
        snapshot(&state.by_target)
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) % n as u64) as usize
        }
    }

    /// A Forge of `count` notes with links to existing notes by title and by
    /// slug, aliased links, daily and weekly links, links to a locked note and
    /// links to notes that do not exist.
    fn random_forge(rng: &mut Rng, count: usize) -> (PathBuf, Vec<String>) {
        let root = std::env::temp_dir().join(format!(
            "moldavite-backlinks-random-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        for dir in ["daily", "weekly", "notes/Work/Deep", "notes/Home"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("notes/secret-plan.md.locked"), "ciphertext").unwrap();
        let folders = ["", "Work/", "Work/Deep/", "Home/"];
        let titles: Vec<String> = (0..count).map(|i| format!("Note {i}")).collect();
        let mut paths = Vec::new();
        for i in 0..count {
            let path = match rng.below(10) {
                0 => format!("daily/2026-01-{:02}.md", i % 28 + 1),
                1 => format!("weekly/2026-W{:02}.md", i % 52 + 1),
                _ => format!("notes/{}note-{i}.md", folders[rng.below(folders.len())]),
            };
            let mut body = format!("# {}\n", titles[i]);
            for _ in 0..rng.below(6) {
                let target = &titles[rng.below(count)];
                let link = match rng.below(9) {
                    0 => format!("[[{target}]]"),
                    1 => format!("[[note-{}]]", rng.below(count)),
                    2 => format!("[[Shown text|note-{}]]", rng.below(count)),
                    3 => format!("[[2026-01-{:02}]]", rng.below(28) + 1),
                    4 => format!("[[2026-W{:02}]]", rng.below(52) + 1),
                    5 => "[[Secret Plan]]".to_string(),
                    6 => format!("[[Missing {}]]", rng.below(50)),
                    7 => "[[../outside]]".to_string(),
                    _ => format!("[[{target}|{target}]]"),
                };
                body.push_str(&format!("Some words before {link} and after.\n"));
            }
            fs::write(root.join(&path), &body).unwrap();
            paths.push(path);
        }
        (root, paths)
    }

    #[test]
    fn rebuild_matches_the_old_algorithm_on_a_random_forge() {
        for seed in [1, 7, 42] {
            let mut rng = Rng(seed);
            let (root, _) = random_forge(&mut rng, 400);

            let idx = BacklinksIndex::new();
            idx.rebuild_from(|| Ok(root.clone()));

            let mut files = Vec::new();
            collect_md_files(&root.join("daily"), "daily", false, &mut files);
            collect_md_files(&root.join("weekly"), "weekly", false, &mut files);
            collect_md_files(&root.join("notes"), "notes", true, &mut files);
            let resolver = {
                let root = root.clone();
                move |name: &str| old_resolver(&root, name)
            };
            let mut old = OldIndex::default();
            for (relative, path) in &files {
                let content = fs::read_to_string(path).unwrap();
                old.update(
                    relative,
                    &crate::frontmatter::parse_note(&content).body,
                    &resolver,
                );
            }

            assert!(!old.by_target.is_empty());
            assert_eq!(
                index_snapshot(&idx),
                snapshot(&old.by_target),
                "seed {seed}"
            );
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn incremental_updates_match_the_old_algorithm() {
        let mut rng = Rng(3);
        let (root, mut paths) = random_forge(&mut rng, 150);
        let resolver = {
            let root = root.clone();
            move |name: &str| old_resolver(&root, name)
        };
        let idx = BacklinksIndex::new();
        let mut old = OldIndex::default();
        let content = |rng: &mut Rng, title: &str| {
            let mut body = format!("# {title}\n");
            for _ in 0..rng.below(4) {
                body.push_str(&format!("see [[note-{}]] ", rng.below(150)));
            }
            body
        };
        for path in &paths {
            let body = fs::read_to_string(root.join(path)).unwrap();
            idx.update_note_with(path, &body, &resolver);
            old.update(path, &body, &resolver);
        }
        assert_eq!(index_snapshot(&idx), snapshot(&old.by_target));

        for step in 0..600 {
            let path = paths[rng.below(paths.len())].clone();
            match rng.below(5) {
                0 | 1 => {
                    let body = content(&mut rng, &format!("Step {step}"));
                    idx.update_note_with(&path, &body, &resolver);
                    old.update(&path, &body, &resolver);
                }
                2 => {
                    idx.remove_note(&path);
                    old.remove(&path);
                }
                3 => {
                    // No links in the renamed body, so the real resolver is
                    // never consulted; the update after it adds them back.
                    let renamed = format!("notes/renamed-{step}.md");
                    idx.rename_note(&path, &renamed, "# Renamed\n");
                    old.rename(&path, &renamed, "# Renamed\n", &resolver);
                    let body = content(&mut rng, "Renamed");
                    idx.update_note_with(&renamed, &body, &resolver);
                    old.update(&renamed, &body, &resolver);
                    paths.retain(|p| p != &path);
                    paths.push(renamed);
                }
                _ => {
                    let (from, to) = if rng.below(2) == 0 {
                        ("notes/Work", "notes/Home/Work")
                    } else {
                        ("notes/Home/Work", "notes/Work")
                    };
                    idx.move_folder(from, to);
                    old.move_folder(from, to);
                    for p in paths.iter_mut() {
                        if let Some(rest) = p.strip_prefix(&format!("{from}/")) {
                            *p = format!("{to}/{rest}");
                        }
                    }
                }
            }
            assert_eq!(
                index_snapshot(&idx),
                snapshot(&old.by_target),
                "step {step}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_all_clears_state() {
        let idx = BacklinksIndex::new();
        idx.update_note_with("a.md", "# A\n[[Target]]", &slug_resolver);
        idx.remove_all();
        assert_eq!(idx.get("target.md", "Target").len(), 0);
    }

    fn contexts(idx: &BacklinksIndex) -> Vec<String> {
        idx.get("target.md", "Target")
            .into_iter()
            .map(|link| link.context)
            .collect()
    }

    #[test]
    fn a_retired_forges_late_write_never_reaches_the_next_forge() {
        let root =
            std::env::temp_dir().join(format!("moldavite-retired-{}", rand::random::<u64>()));
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/source.md"), "next Forge [[Target]]").unwrap();
        let index = Arc::new(BacklinksIndex::new());
        let retired = index.generation();

        index.clone().prepare_rebuild(root.clone())();
        index
            .for_generation(retired)
            .update_note("notes/source.md", "private snippet [[Target]]");
        index.for_generation(retired).remove_note("notes/source.md");
        index
            .for_generation(retired)
            .update_note("notes/other.md", "private snippet [[Target]]");

        fs::remove_dir_all(&root).unwrap();
        assert_eq!(sources(&index), ["notes/source.md"]);
        assert!(contexts(&index)
            .iter()
            .all(|context| !context.contains("private")));
    }

    #[test]
    fn a_note_saved_while_the_index_builds_survives_the_build() {
        let root =
            std::env::temp_dir().join(format!("moldavite-mid-build-{}", rand::random::<u64>()));
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("notes/old.md"), "old [[Target]]").unwrap();
        let index = Arc::new(BacklinksIndex::new());
        let during = index.clone();
        let notes = root.join("notes");
        AFTER_COLLECT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::write(notes.join("new.md"), "new [[Target]]").unwrap();
                during.update_note("notes/new.md", "new [[Target]]");
                fs::remove_file(notes.join("old.md")).unwrap();
                during.remove_note("notes/old.md");
            }));
        });

        index.rebuild_from(|| Ok(root.clone()));

        fs::remove_dir_all(&root).unwrap();
        assert!(index.is_ready());
        assert_eq!(sources(&index), ["notes/new.md"]);
    }

    fn reconcile_forge(tag: &str, notes: &[(&str, &str)]) -> (PathBuf, BacklinksIndex) {
        let root = std::env::temp_dir().join(format!("moldavite-{tag}-{}", rand::random::<u64>()));
        fs::create_dir_all(root.join("notes")).unwrap();
        for (name, body) in notes {
            fs::write(root.join("notes").join(name), body).unwrap();
        }
        let index = BacklinksIndex::new();
        index.rebuild_from(|| Ok(root.clone()));
        (root, index)
    }

    #[test]
    fn reconcile_reads_nothing_when_nothing_changed() {
        let (root, index) = reconcile_forge("rec-same", &[("a.md", "[[target]]"), ("b.md", "x")]);
        let report = index
            .reconcile_with_disk()
            .expect("a built index reconciles");
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(report.checked, 2);
        assert_eq!((report.reindexed.len(), report.removed.len()), (0, 0));
        assert_eq!(sources(&index), ["notes/a.md"]);
    }

    #[test]
    fn reconcile_indexes_added_and_changed_notes_and_drops_removed_ones() {
        let (root, index) = reconcile_forge(
            "rec-diff",
            &[
                ("a.md", "[[target]]"),
                ("b.md", "[[target]]"),
                ("c.md", "plain"),
            ],
        );
        fs::remove_file(root.join("notes/a.md")).unwrap();
        fs::write(root.join("notes/b.md"), "no links any more").unwrap();
        fs::write(root.join("notes/c.md"), "now [[target]]").unwrap();
        fs::create_dir_all(root.join("notes/New")).unwrap();
        fs::write(root.join("notes/New/d.md"), "[[target]] too").unwrap();

        let report = index
            .reconcile_with_disk()
            .expect("a built index reconciles");
        fs::remove_dir_all(&root).unwrap();
        let mut reindexed = report.reindexed.clone();
        reindexed.sort();
        assert_eq!(reindexed, ["notes/New/d.md", "notes/b.md", "notes/c.md"]);
        assert_eq!(report.removed, ["notes/a.md"]);
        assert_eq!(sources(&index), ["notes/New/d.md", "notes/c.md"]);
    }

    #[test]
    fn reconcile_rechecks_a_note_last_written_by_a_watcher() {
        let (root, index) = reconcile_forge("rec-watch", &[("a.md", "plain")]);
        index
            .current()
            .update_note("notes/a.md", "[[target]] from the watcher");
        let report = index
            .reconcile_with_disk()
            .expect("a built index reconciles");
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(report.reindexed, ["notes/a.md"]);
        assert!(
            sources(&index).is_empty(),
            "disk, not the stale write, wins"
        );
    }

    #[test]
    fn a_forge_switch_during_reconcile_writes_nothing_into_the_new_index() {
        let (root, index) = reconcile_forge("rec-switch", &[("a.md", "plain")]);
        fs::write(root.join("notes/added.md"), "[[target]]").unwrap();
        let index = Arc::new(index);
        let other = root.join("other");
        fs::create_dir_all(other.join("notes")).unwrap();
        fs::write(other.join("notes/there.md"), "[[target]]").unwrap();
        let switch = index.clone();
        let target = other.clone();
        type Pending = std::rc::Rc<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>;
        let pending: Pending = Default::default();
        let slot = pending.clone();
        AFTER_RECONCILE_SCAN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                *slot.borrow_mut() = Some(Box::new(switch.prepare_rebuild(target)));
            }));
        });
        let report = index.reconcile_with_disk();
        let rebuild = pending
            .borrow_mut()
            .take()
            .expect("the hook switched Forge");
        assert!(
            report.is_none(),
            "a reconcile overtaken by a switch reports nothing"
        );
        assert!(sources(&index).is_empty());
        rebuild();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(sources(&index), ["notes/there.md"]);
    }

    #[test]
    fn reconcile_leaves_an_unbuilt_index_to_its_build() {
        let index = BacklinksIndex::new();
        assert!(index.reconcile_with_disk().is_none());
    }

    /// `cargo test --release -- --ignored --nocapture reconcile_cost`
    #[test]
    #[ignore]
    fn reconcile_cost_at_ten_thousand_notes() {
        let notes: Vec<(String, String)> = (0..10_000)
            .map(|i| {
                (
                    format!("n{i:05}.md"),
                    format!(
                        "# Note {i}\n\nLinks to [[n{:05}]] and [[target]].\n",
                        (i + 1) % 10_000
                    ),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = notes
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_str()))
            .collect();
        let (root, index) = reconcile_forge("rec-cost", &borrowed);
        let started = Instant::now();
        let same = index.reconcile_with_disk().unwrap();
        let unchanged = started.elapsed();
        for i in 0..50 {
            fs::write(
                root.join(format!("notes/n{:05}.md", i * 200)),
                "changed, longer body [[target]]",
            )
            .unwrap();
        }
        let started = Instant::now();
        let changed = index.reconcile_with_disk().unwrap();
        let fifty = started.elapsed();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!((same.checked, same.reindexed.len()), (10_000, 0));
        assert_eq!(changed.reindexed.len(), 50);
        eprintln!(
            "backlinks reconcile at 10,000 notes: unchanged {unchanged:?}, 50 changed {fifty:?}"
        );
    }
}
