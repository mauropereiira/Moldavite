//! MCP tool schemas and filesystem-backed tool dispatch.
//!
//! This is the MCP security boundary: every method name, JSON argument, note
//! path, and folder path is untrusted. Reads stay within the selected Forge and
//! reject symlinks; writes additionally re-read the persisted opt-in gate for
//! each request and use atomic persistence. The exposed tool set must match
//! [`ToolContext::call`], so a listed capability cannot bypass its validator.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use chrono::{Local, NaiveDate};
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::activity_log::Action;
use crate::commands::notes::{save_markdown_with_conflict_using, sha256_hex, with_note_write_lock};
use crate::commands::search::search_notes_content_in;
use crate::persist::write_atomic;
use crate::validation::{
    is_linkable_note_name, is_safe_existing_filename, is_safe_existing_note_path, is_safe_filename,
    validate_path_within_base,
};

const WRITE_DISABLED: &str =
    "MCP writes are disabled. Enable Settings → AI & Agents → Allow agents to write.";

#[derive(Clone)]
pub(super) struct ToolContext {
    forge_root: Arc<dyn Fn() -> Result<PathBuf, String> + Send + Sync>,
    write_gate: Arc<dyn Fn() -> bool + Send + Sync>,
    semantic_root: PathBuf,
    semantic_ready: bool,
    agent_write_spool: Option<PathBuf>,
    client_name: Arc<RwLock<Option<String>>>,
}

impl ToolContext {
    #[cfg(test)]
    pub(super) fn new(forge_root: PathBuf, writes_enabled: bool, semantic_ready: bool) -> Self {
        let semantic_root = forge_root.clone();
        Self {
            forge_root: Arc::new(move || Ok(forge_root.clone())),
            write_gate: Arc::new(move || writes_enabled),
            semantic_root,
            semantic_ready,
            agent_write_spool: None,
            client_name: Arc::new(RwLock::new(None)),
        }
    }

    /// Re-read the persisted setting for every request so disabling writes
    /// and switching the active Forge take effect in already-running MCP sessions.
    pub(super) fn dynamic(
        forge_root: Arc<dyn Fn() -> Result<PathBuf, String> + Send + Sync>,
        semantic_root: PathBuf,
        semantic_ready: bool,
    ) -> Self {
        Self {
            forge_root,
            write_gate: Arc::new(|| {
                crate::persist::read_config()
                    .mcp_writes_enabled
                    .unwrap_or(false)
            }),
            semantic_root,
            semantic_ready,
            agent_write_spool: crate::agent_writes::spool_dir(),
            client_name: Arc::new(RwLock::new(None)),
        }
    }

    #[cfg(test)]
    pub(super) fn with_write_gate(
        forge_root: PathBuf,
        write_gate: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let semantic_root = forge_root.clone();
        Self {
            forge_root: Arc::new(move || Ok(forge_root.clone())),
            write_gate,
            semantic_root,
            semantic_ready: false,
            agent_write_spool: None,
            client_name: Arc::new(RwLock::new(None)),
        }
    }

    #[cfg(test)]
    pub(super) fn with_forge_resolver(
        forge_root: Arc<dyn Fn() -> Result<PathBuf, String> + Send + Sync>,
        writes_enabled: bool,
    ) -> Self {
        Self {
            forge_root,
            write_gate: Arc::new(move || writes_enabled),
            semantic_root: PathBuf::new(),
            semantic_ready: false,
            agent_write_spool: None,
            client_name: Arc::new(RwLock::new(None)),
        }
    }

    #[cfg(test)]
    pub(super) fn with_agent_write_spool(mut self, spool: PathBuf) -> Self {
        self.agent_write_spool = Some(spool);
        self
    }

    pub(super) fn set_client_name(&self, client_name: Option<&str>) {
        let client_name = client_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        if let Ok(mut stored) = self.client_name.write() {
            *stored = client_name;
        }
    }

    fn client_name(&self) -> Option<String> {
        self.client_name.read().ok()?.clone()
    }

    fn writes_enabled(&self) -> bool {
        (self.write_gate)()
    }

    pub(super) fn tool_definitions(&self) -> Vec<Value> {
        let mut tools = read_tool_definitions();
        if self.writes_enabled() {
            tools.extend(write_tool_definitions());
        }
        tools
    }

    /// Whether `name` is one of the seven tools, regardless of the write gate.
    ///
    /// A gated write tool is a real tool the user has switched off, so it keeps
    /// answering with `isError` and an explanation. Only a name that exists
    /// nowhere is a caller mistake, which the spec asks us to report as
    /// `-32602` rather than as a successful result carrying an error.
    pub(super) fn is_known_tool(name: &str) -> bool {
        matches!(
            name,
            "search_notes"
                | "read_note"
                | "list_notes"
                | "get_backlinks"
                | "create_note"
                | "append_to_daily_note"
                | "write_note"
        )
    }

    pub(super) fn call(&self, name: &str, arguments: &Value) -> Value {
        let result = match name {
            "create_note" | "append_to_daily_note" | "write_note" if !self.writes_enabled() => {
                Err(WRITE_DISABLED.to_string())
            }
            "search_notes"
            | "read_note"
            | "list_notes"
            | "get_backlinks"
            | "create_note"
            | "append_to_daily_note"
            | "write_note" => (self.forge_root)().and_then(|root| match name {
                "search_notes" => self.search_notes(&root, arguments),
                "read_note" => self.read_note(&root, arguments),
                "list_notes" => self.list_notes(&root, arguments),
                "get_backlinks" => self.get_backlinks(&root, arguments),
                "create_note" => self.create_note(&root, arguments),
                "append_to_daily_note" => self.append_to_daily_note(&root, arguments),
                "write_note" => self.write_note(&root, arguments),
                _ => unreachable!(),
            }),
            _ => Err(format!("Unknown tool: {name}")),
        };
        match result {
            Ok(value) => tool_result(value, false),
            Err(error) => tool_result(json!({ "error": error }), true),
        }
    }

    fn search_notes(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let query = required_string(arguments, "query")?;
        let limit = optional_u32(arguments, "limit")?
            .unwrap_or(20)
            .clamp(1, 100);
        if self.semantic_ready
            && forge_root == self.semantic_root
            && crate::semantic::service().is_ready()
        {
            if let Ok(results) =
                crate::semantic::service().search(forge_root, query, limit as usize)
            {
                return Ok(json!({ "mode": "semantic", "results": results }));
            }
        }
        let results = search_notes_content_in(forge_root, &forge_root.join(".trash"), query, limit);
        Ok(json!({ "mode": "keyword", "results": results }))
    }

    fn read_note(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let rel = validated_existing_note_path(required_string(arguments, "path")?)?;
        let path = self.checked_existing_note(forge_root, &rel)?;
        let content =
            fs::read_to_string(&path).map_err(|error| format!("Failed to read note: {error}"))?;
        // Conflict detection compares note bodies, so expose a hash in that same
        // space while keeping the raw MCP content response wire-compatible.
        let content_hash = sha256_hex(&crate::frontmatter::parse_note(&content).body);
        Ok(json!({ "path": rel, "content": content, "contentHash": content_hash }))
    }

    fn list_notes(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let folder = match arguments.get("folder") {
            None | Some(Value::Null) => None,
            Some(Value::String(folder)) => Some(validated_existing_folder(folder)?),
            Some(_) => return Err("folder must be a string".to_string()),
        };
        let mut notes = Vec::new();
        for entry in WalkDir::new(forge_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || (!entry.file_name().to_string_lossy().starts_with('.')
                        && (entry.depth() > 1
                            || matches!(
                                entry.file_name().to_string_lossy().as_ref(),
                                "daily" | "weekly" | "notes"
                            )))
            })
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(forge_root) else {
                continue;
            };
            let mut rel = rel.to_string_lossy().replace('\\', "/");
            let locked = rel.ends_with(".md.locked");
            if locked {
                rel.truncate(rel.len() - ".locked".len());
            } else if !rel.ends_with(".md") {
                continue;
            }
            if let Some(folder) = folder.as_deref() {
                if rel != folder && !rel.starts_with(&format!("{folder}/")) {
                    continue;
                }
            }
            notes.push(json!({ "path": rel, "isLocked": locked }));
        }
        // An interrupted lock or unlock leaves `<name>.md` beside its
        // `.md.locked` form. List that note once, as locked, which is how
        // every other tool here treats it.
        notes.sort_by(|a, b| {
            a["path"]
                .as_str()
                .cmp(&b["path"].as_str())
                .then(b["isLocked"].as_bool().cmp(&a["isLocked"].as_bool()))
        });
        notes.dedup_by(|later, earlier| later["path"] == earlier["path"]);
        Ok(json!({ "notes": notes }))
    }

    fn get_backlinks(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let target_rel = validated_existing_note_path(required_string(arguments, "path")?)?;
        self.checked_existing_note(forge_root, &target_rel)?;
        let target_filename = Path::new(&target_rel)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "Invalid note path".to_string())?;
        let target_stem = target_filename
            .strip_suffix(".md")
            .unwrap_or(target_filename);
        let mut seen = HashSet::new();
        let mut backlinks = Vec::new();
        for entry in WalkDir::new(forge_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
            })
            .flatten()
        {
            if !entry.file_type().is_file()
                || entry.path().extension().and_then(|ext| ext.to_str()) != Some("md")
                || entry.path().with_extension("md.locked").exists()
            {
                continue;
            }
            let Ok(source_rel) = entry.path().strip_prefix(forge_root) else {
                continue;
            };
            let source_rel = source_rel.to_string_lossy().replace('\\', "/");
            if source_rel == target_rel {
                continue;
            }
            let Ok(raw) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let content = crate::frontmatter::parse_note(&raw).body;
            let links = crate::wiki::parse_wiki_links(&content);
            if let Some(link) = links.iter().find(|link| {
                let stem = crate::wiki::link_stem(link);
                !stem.is_empty()
                    && (crate::wiki::stem_to_filename(stem) == target_filename
                        || stem == target_stem)
            }) {
                if seen.insert(source_rel.clone()) {
                    let fallback = source_rel
                        .rsplit('/')
                        .next()
                        .unwrap_or(source_rel.as_str())
                        .trim_end_matches(".md");
                    let title = content
                        .lines()
                        .find_map(|line| line.strip_prefix("# "))
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                        .unwrap_or(fallback);
                    backlinks.push(json!({
                        "fromNote": source_rel,
                        "fromTitle": title,
                        "context": crate::wiki::get_link_context(&content, link)
                    }));
                }
            }
        }
        Ok(json!({ "path": target_rel, "backlinks": backlinks }))
    }

    fn create_note(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let rel = validated_new_note_path(required_string(arguments, "path")?)?;
        let content = required_string(arguments, "content")?;
        let path = self.prepare_note_destination(forge_root, &rel)?;
        with_note_write_lock(forge_root, &path, || {
            if crate::persist::name_is_taken(forge_root, &rel) {
                return Err("Note already exists; use write_note to replace it".to_string());
            }
            self.write_agent_note(forge_root, &rel, content, || {
                if crate::persist::write_new(&path, content.as_bytes(), Some(0o600))? {
                    Ok(())
                } else {
                    Err("Note already exists; use write_note to replace it".to_string())
                }
            })
        })?;
        self.note_changed(forge_root, &rel, Action::Created);
        Ok(json!({ "path": rel, "created": true }))
    }

    fn append_to_daily_note(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let content = required_string(arguments, "content")?;
        let date = match arguments.get("date") {
            None | Some(Value::Null) => Local::now().date_naive(),
            Some(Value::String(date)) => {
                NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| {
                    "date must be a real calendar date in YYYY-MM-DD format".to_string()
                })?
            }
            Some(_) => return Err("date must be a string".to_string()),
        };
        let rel = format!("daily/{}.md", date.format("%Y-%m-%d"));
        let path = self.prepare_note_destination(forge_root, &rel)?;
        let created = with_note_write_lock(forge_root, &path, || {
            let (mut existing, created) = match fs::read_to_string(&path) {
                Ok(text) => (text, false),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (String::new(), true),
                Err(error) => return Err(format!("Failed to read daily note: {error}")),
            };
            if !existing.is_empty() && !existing.ends_with('\n') {
                existing.push('\n');
            }
            existing.push_str(content);
            self.write_agent_note(forge_root, &rel, &existing, || {
                write_atomic(&path, existing.as_bytes(), Some(0o600))
            })?;
            Ok(created)
        })?;
        self.note_changed(
            forge_root,
            &rel,
            if created {
                Action::Created
            } else {
                Action::Edited
            },
        );
        Ok(json!({ "path": rel, "created": created }))
    }

    fn write_note(&self, forge_root: &Path, arguments: &Value) -> Result<Value, String> {
        let rel = validated_existing_note_path(required_string(arguments, "path")?)?;
        let content = required_string(arguments, "content")?;
        let base_hash = optional_string(arguments, "baseHash")?;
        // Resolve through the permissive existing-note check: a note already on
        // disk may carry a name we would refuse to create today.
        let path = self.checked_existing_note(forge_root, &rel)?;
        let mut conflict_copy = save_markdown_with_conflict_using(
            forge_root,
            &path,
            base_hash,
            content,
            |path, serialized, publish| {
                self.write_agent_note(forge_root, &rel, serialized, || {
                    publish.write(path, serialized)
                })
            },
        )?
        .conflicts
        .into_iter()
        .map(|(conflict_name, _)| conflict_name)
        .collect::<Vec<_>>();
        self.note_changed(forge_root, &rel, Action::Edited);
        for conflict_name in &conflict_copy {
            let copy = match rel.rsplit_once('/') {
                Some((folder, _)) => format!("{folder}/{conflict_name}"),
                None => conflict_name.to_string(),
            };
            crate::activity_log::record_in(
                forge_root,
                Action::Created,
                &copy,
                None,
                crate::activity_log::Source::Agent,
            );
        }
        let conflict_copy = conflict_copy.pop();
        Ok(json!({ "path": rel, "written": true, "conflictCopy": conflict_copy }))
    }

    fn write_agent_note<T, F>(
        &self,
        forge_root: &Path,
        rel_path: &str,
        raw_content: &str,
        write: F,
    ) -> Result<T, String>
    where
        F: FnOnce() -> Result<T, String>,
    {
        let Some(spool) = self.agent_write_spool.as_deref() else {
            return write();
        };
        let client_name = self.client_name();
        crate::agent_writes::write_with_marker_at(
            spool,
            forge_root,
            rel_path,
            raw_content,
            client_name.as_deref(),
            write,
        )
    }

    fn checked_existing_note(&self, forge_root: &Path, rel: &str) -> Result<PathBuf, String> {
        let path = forge_root.join(rel);
        if locked_path(&path).exists() {
            return Err("This note is locked and cannot be accessed through MCP".to_string());
        }
        if !path.is_file() {
            return Err("Note not found".to_string());
        }
        reject_symlink(&path)?;
        validate_path_within_base(&path, forge_root)?;
        Ok(path)
    }

    fn prepare_note_destination(&self, forge_root: &Path, rel: &str) -> Result<PathBuf, String> {
        let path = forge_root.join(rel);
        let parent = path
            .parent()
            .ok_or_else(|| "Invalid note path".to_string())?;
        ensure_directory_tree(forge_root, parent)?;
        reject_symlink(&path)?;
        validate_path_within_base(&path, forge_root)?;
        Ok(path)
    }

    fn note_changed(&self, forge_root: &Path, rel: &str, action: Action) {
        crate::semantic::note_changed_in(rel, forge_root.to_path_buf());
        crate::search_index::note_changed_in(rel, forge_root.to_path_buf());
        crate::activity_log::record_in(
            forge_root,
            action,
            rel,
            None,
            crate::activity_log::Source::Agent,
        );
    }
}

fn read_tool_definitions() -> Vec<Value> {
    vec![
        tool("search_notes", "Search unlocked notes. Uses the local semantic index when it is enabled and ready, otherwise performs keyword full-text search. The response always identifies the mode used.", json!({"type":"object","properties":{"query":{"type":"string","description":"Words or meaning to search for."},"limit":{"type":"integer","minimum":1,"maximum":100,"default":20}},"required":["query"],"additionalProperties":false})),
        tool("read_note", "Read one unlocked Markdown note using a Forge-relative path such as daily/2026-07-12.md or notes/Projects/foo.md.", note_path_schema(true)),
        tool("list_notes", "List notes and locked-note placeholders, optionally restricted to a Forge-relative folder such as daily, notes, or notes/Projects.", json!({"type":"object","properties":{"folder":{"type":"string","description":"Optional Forge-relative folder."}},"additionalProperties":false})),
        tool("get_backlinks", "Find unlocked notes that contain wiki-links to the specified note.", note_path_schema(true)),
    ]
}

fn write_tool_definitions() -> Vec<Value> {
    vec![
        tool("create_note", "Create a new Markdown note. Refuses to overwrite an existing or locked note.", content_path_schema()),
        tool("append_to_daily_note", "Append Markdown to a daily note, creating it when absent. Defaults to today's local date.", json!({"type":"object","properties":{"content":{"type":"string","description":"Markdown to append."},"date":{"type":"string","format":"date","description":"Optional YYYY-MM-DD date; defaults to today."}},"required":["content"],"additionalProperties":false})),
        tool("write_note", "Fully replace an existing unlocked Markdown note. Pass read_note's contentHash as baseHash to preserve a changed disk version as a conflict copy before replacement. The response's conflictCopy is that sibling filename when a conflict was preserved, or null after a clean write. Omitting baseHash keeps legacy overwrite behavior. Refuses missing and locked notes.", content_path_schema()),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": input_schema })
}

fn note_path_schema(required: bool) -> Value {
    let required = if required { json!(["path"]) } else { json!([]) };
    json!({"type":"object","properties":{"path":{"type":"string","description":"Forge-relative note path under daily/, weekly/, or notes/."}},"required":required,"additionalProperties":false})
}

fn content_path_schema() -> Value {
    json!({"type":"object","properties":{"path":{"type":"string","description":"Forge-relative .md note path."},"content":{"type":"string","description":"Complete Markdown file content."},"baseHash":{"type":"string","description":"For write_note, the contentHash returned by read_note. Omit it to keep legacy overwrite behavior."}},"required":["path","content"],"additionalProperties":false})
}

fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
        "isError": is_error
    })
}

fn required_string<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{name} must be a string"))
}

fn optional_string<'a>(arguments: &'a Value, name: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(format!("{name} must be a string")),
    }
}

fn optional_u32(arguments: &Value, name: &str) -> Result<Option<u32>, String> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| format!("{name} must be a non-negative integer")),
    }
}

fn note_path_parts(path: &str) -> Result<(&str, &str), String> {
    let Some((top, rest)) = path.split_once('/') else {
        return Err("Invalid note path; expected daily/, weekly/, or notes/".to_string());
    };
    if !matches!(top, "daily" | "weekly" | "notes") || !rest.ends_with(".md") {
        return Err("Invalid note path".to_string());
    }
    Ok((top, rest))
}

fn validated_existing_note_path(path: &str) -> Result<String, String> {
    let (top, rest) = note_path_parts(path)?;
    let valid = if top == "notes" {
        is_safe_existing_note_path(rest)
    } else {
        is_safe_existing_filename(rest)
    };
    if !valid {
        return Err("Invalid note path".to_string());
    }
    Ok(path.to_string())
}

fn validated_new_note_path(path: &str) -> Result<String, String> {
    let (top, rest) = note_path_parts(path)?;
    let valid = if top == "notes" {
        is_safe_existing_note_path(rest)
            && rest
                .rsplit('/')
                .next()
                .is_some_and(|leaf| is_safe_filename(leaf) && is_linkable_note_name(leaf))
    } else {
        is_safe_filename(rest) && is_linkable_note_name(rest)
    };
    if !valid {
        return Err("Invalid note path".to_string());
    }
    Ok(path.to_string())
}

fn validated_existing_folder(folder: &str) -> Result<String, String> {
    if is_safe_filename(folder) && matches!(folder, "daily" | "weekly" | "notes") {
        return Ok(folder.to_string());
    }
    let Some((top, rest)) = folder.split_once('/') else {
        return Err("Invalid folder path".to_string());
    };
    if top != "notes" || !is_safe_existing_note_path(rest) {
        return Err("Invalid folder path".to_string());
    }
    Ok(folder.to_string())
}

fn locked_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.locked", path.to_string_lossy()))
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("Refusing to access a symlinked note".to_string());
    }
    Ok(())
}

fn ensure_directory_tree(base: &Path, destination: &Path) -> Result<(), String> {
    let relative = destination
        .strip_prefix(base)
        .map_err(|_| "Path traversal attempt detected".to_string())?;
    let mut current = base.to_path_buf();
    for component in relative.components() {
        let name = component.as_os_str().to_string_lossy();
        let next = current.join(component);
        let valid_name = if next.exists() {
            is_safe_existing_filename(&name)
        } else {
            is_safe_filename(&name)
        };
        if !valid_name {
            return Err("Invalid note path".to_string());
        }
        current = next;
        if current.exists() {
            let metadata = fs::symlink_metadata(&current)
                .map_err(|error| format!("Failed to inspect note folder: {error}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err("Refusing to traverse an unsafe note folder".to_string());
            }
        } else {
            fs::create_dir(&current)
                .map_err(|error| format!("Failed to create note folder: {error}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&current, fs::Permissions::from_mode(0o700))
                    .map_err(|error| format!("Failed to secure note folder: {error}"))?;
            }
        }
    }
    Ok(())
}

#[test]
fn wiki_mcp_backlinks_match_explicit_markdown_targets() {
    let root = std::env::temp_dir().join(format!("moldavite-mcp-links-{}", rand::random::<u64>()));
    let notes = root.join("notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("target.md"), "# Target").unwrap();
    fs::write(notes.join("targetmd.md"), "# Other").unwrap();
    fs::write(
        notes.join("source.md"),
        "[[target.md]] [[Label| target.MD ]]",
    )
    .unwrap();
    let context = ToolContext::new(root.clone(), false, false);
    let counts = ["notes/target.md", "notes/targetmd.md"].map(|path| {
        context.call("get_backlinks", &json!({"path": path}))["structuredContent"]["backlinks"]
            .as_array()
            .unwrap()
            .len()
    });
    fs::remove_dir_all(root).unwrap();
    assert_eq!(counts, [1, 0]);
}
