//! Serializable DTOs shared by Tauri commands, persistence, and the frontend.
//!
//! Serde's camel-case field names are part of the IPC contract. Note paths obey
//! the common addressing model (bare daily/weekly filename, Forge-relative
//! standalone path), while persisted configuration fields remain backward
//! compatible through defaults for options introduced after initial releases.

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoteFile {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) is_daily: bool,
    pub(crate) is_weekly: bool,
    pub(crate) date: Option<String>,
    pub(crate) week: Option<String>,
    pub(crate) is_locked: bool,
    pub(crate) folder_path: Option<String>,
    /// Unix timestamp (seconds) of last filesystem modification, if known.
    pub(crate) modified_at: Option<i64>,
    /// Unix timestamp (seconds) the file was created, where the file system keeps one.
    pub(crate) created_at: Option<i64>,
    /// Listed by iCloud in the synced Forge, but its contents are not on this device.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) not_downloaded: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderInfo {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) children: Vec<FolderInfo>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrashedNote {
    pub(crate) id: String,
    pub(crate) filename: String,
    pub(crate) original_path: String,
    pub(crate) is_daily: bool,
    pub(crate) is_weekly: bool,
    pub(crate) is_folder: bool,
    pub(crate) contained_files: Vec<String>,
    pub(crate) trashed_at: i64,
    pub(crate) days_remaining: i32,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub(crate) struct TrashMetadata {
    pub(crate) items: Vec<TrashedNoteMetadata>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub(crate) struct TrashedNoteMetadata {
    pub(crate) id: String,
    pub(crate) filename: String,
    pub(crate) original_path: String,
    pub(crate) is_daily: bool,
    #[serde(default)]
    pub(crate) is_weekly: bool,
    #[serde(default)]
    pub(crate) is_folder: bool,
    #[serde(default)]
    pub(crate) contained_files: Vec<String>,
    pub(crate) trashed_at: i64,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Template {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) icon: String,
    pub(crate) is_default: bool,
    pub(crate) content: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SaveTemplateInput {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) icon: String,
    pub(crate) content: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WikiLink {
    pub(crate) text: String,
    pub(crate) target: String,
    pub(crate) exists: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BacklinkInfo {
    /// Forge-relative (`notes/A/plan.md`); `from_note` is only the filename,
    /// which notes in different folders can share.
    pub(crate) from_path: String,
    pub(crate) from_note: String,
    pub(crate) from_title: String,
    pub(crate) context: String,
}

// App Configuration for custom notes directory + multi-Forge support.
//
// `forges_root` is the parent directory that holds one or more Forge
// directories. `active_forge` is the directory name (immediate child of
// `forges_root`) that should be treated as the live Forge.
//
// `notes_directory` is deprecated and retained for one release as a
// fallback for users upgrading from single-Forge layouts. New code reads
// `forges_root` + `active_forge`; the migration on startup wraps the
// legacy directory into a Forge and clears the deprecated field.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppConfig {
    pub(crate) notes_directory: Option<String>,
    pub(crate) forges_root: Option<String>,
    pub(crate) active_forge: Option<String>,
    /// Local selection is retained while the separate iCloud Forge is open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) active_synced_forge: bool,
    /// iOS: a Forge in a folder picked from Files (`folder:<location>[/<Forge>]`).
    /// The local selection is retained while it is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) active_folder_forge: Option<String>,
    /// Whether local semantic (vector) search is enabled. `None` means the
    /// user never enabled it — the embedding model is only downloaded once
    /// this flips to `Some(true)` via the explicit enable flow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) semantic_enabled: Option<bool>,
    /// Curated local embedding model id. Older configs deserialize to the
    /// default so model selection is transparent without a migration pass.
    #[serde(
        default = "default_semantic_model",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) semantic_model: Option<String>,
    /// MCP note mutation is opt-in. Missing values preserve the secure
    /// default for users upgrading from an older config.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mcp_writes_enabled: Option<bool>,
}

fn default_semantic_model() -> Option<String> {
    Some(crate::semantic::DEFAULT_MODEL_ID.to_string())
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            notes_directory: None,
            forges_root: None,
            active_forge: None,
            active_synced_forge: false,
            active_folder_forge: None,
            semantic_enabled: None,
            semantic_model: default_semantic_model(),
            mcp_writes_enabled: None,
        }
    }
}

// Public-facing struct returned by the `list_forges` command.
#[derive(Debug, Default, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForgeInfo {
    pub(crate) id: String,
    pub(crate) is_synced: bool,
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) is_active: bool,
    /// A local Forge that is also the open folder Forge, or holds it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) open_through_files: bool,
    /// The picked folder a folder Forge lives in, by name and id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) location_id: Option<String>,
    /// Why a picked folder can't be opened right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unavailable: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportResult {
    pub(crate) weekly_notes: u32,
    pub(crate) skipped: u32,
    pub(crate) bytes: u64,
    pub(crate) daily_notes: u32,
    pub(crate) standalone_notes: u32,
    pub(crate) templates: u32,
    pub(crate) images: u32,
}

/// Read result for a note: body content with frontmatter stripped, plus the
/// color (if any) parsed from frontmatter.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoteRead {
    pub(crate) content: String,
    pub(crate) color: Option<String>,
    /// SHA-256 hex of `content`. The frontend keeps this and sends it back
    /// as `base_hash` on save so external-edit conflicts can be detected.
    pub(crate) content_hash: String,
    /// The file is confirmed absent, as opposed to empty or unreadable.
    #[serde(default)]
    pub(crate) missing: bool,
}

/// Result of `write_note`: the hash of the body just written (the frontend
/// stores it as the new base for conflict detection) and, if the on-disk
/// note had diverged from that base, the relative path of the conflict copy
/// that preserved the external version.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NoteWriteResult {
    pub(crate) content_hash: String,
    pub(crate) conflict_copy: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentMatch {
    pub(crate) filename: String,
    pub(crate) path: String,
    pub(crate) snippet: String,
    pub(crate) line_number: usize,
    pub(crate) match_count: u32,
    pub(crate) is_daily: bool,
    pub(crate) is_weekly: bool,
    pub(crate) folder_path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_semantic_model_defaults_and_round_trips() {
        let upgraded: AppConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(
            upgraded.semantic_model.as_deref(),
            Some(crate::semantic::DEFAULT_MODEL_ID)
        );

        let config = AppConfig {
            semantic_model: Some("multilingual-e5-small".to_string()),
            ..AppConfig::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let restored: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            restored.semantic_model.as_deref(),
            Some("multilingual-e5-small")
        );
    }
}
