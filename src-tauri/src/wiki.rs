//! Wiki-link parsing, filename resolution, context extraction, and rename rewriting.
//!
//! Link targets resolve through a Unicode-aware, NFC-normalized slug contract:
//! lowercase, collapse whitespace to hyphens, retain alphanumerics and hyphens,
//! and fall back to `untitled.md`. [`note_name_to_filename`] must stay byte-for-
//! byte compatible with `slugifyNoteName` in `src/lib/fileSystem.ts`; the mirror
//! cases live in this module's tests and `src/lib/slugify.test.ts`.

use std::path::Path;

use lazy_static::lazy_static;
use regex::Regex;

use crate::paths::get_notes_dir;
use crate::validation::is_safe_existing_filename;

lazy_static! {
    // Matches [[Note Name]] or [[Display|note-name]]
    static ref WIKI_LINK_REGEX: Regex = Regex::new(r"\[\[([^\]|]+)(?:\|([^\]]+))?\]\]").unwrap();
    static ref PARSED_LINK_REGEX: Regex = Regex::new(&format!(
        r#"{}|(?i:<wiki-link(?:\s[^<>]*?)?\sdata-target\s*=\s*"([^"<>]+)"[^<>]*>)"#,
        WIKI_LINK_REGEX.as_str()
    )).unwrap();
}

/// Return link targets in source order, using the right side of piped links.
pub(crate) fn parse_wiki_links(content: &str) -> Vec<String> {
    let mut links = Vec::new();

    for cap in PARSED_LINK_REGEX.captures_iter(content) {
        let target = cap
            .get(2)
            .or_else(|| cap.get(1))
            .or_else(|| cap.get(3))
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();

        if !target.is_empty() {
            links.push(target);
        }
    }

    links
}

/// Apply the shared Rust/TypeScript slug contract and append `.md`.
///
/// Keep this implementation and its tests synchronized with `slugifyNoteName`
/// in `src/lib/fileSystem.ts` and `src/lib/slugify.test.ts`.
pub(crate) fn note_name_to_filename(note_name: &str) -> String {
    // Convert "Meeting Notes" -> "meeting-notes.md". Unicode-aware and NFC-
    // normalized so "Café" keeps its accent and resolves identically in the
    // frontend (which applies the same rule in slugifyNoteName).
    use unicode_normalization::UnicodeNormalization;
    let normalized: String = note_name.nfc().collect();
    let slug = normalized
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .replace(|c: char| !c.is_alphanumeric() && c != '-', "");

    if slug.is_empty() {
        return "untitled.md".to_string();
    }
    format!("{}.md", slug)
}

pub(crate) fn note_exists(note_name: &str) -> Result<(bool, String), String> {
    note_exists_in(&get_notes_dir()?, note_name)
}

/// Whether `dir` holds this note under either spelling of its address.
///
/// A locked note is on disk only as `<name>.md.locked`, so a bare `exists()`
/// reports it missing and the plaintext name it still owns looks free. The
/// plaintext name is what every caller keys on, so only the probe widens here;
/// the name handed back does not. `filename` is already validated as a bare
/// filename, and `.locked` adds no path separator, so this cannot leave `dir`.
fn note_file_exists(dir: &Path, filename: &str) -> bool {
    crate::persist::name_is_taken(dir, filename)
}

pub(crate) fn note_exists_in(notes_dir: &Path, note_name: &str) -> Result<(bool, String), String> {
    // Try as standalone note first
    let filename = note_name_to_filename(note_name);
    if note_file_exists(&notes_dir.join("notes"), &filename) {
        return Ok((true, filename));
    }

    // Try as daily (YYYY-MM-DD) or weekly (YYYY-Www) note. The raw note name
    // comes straight from a `[[wiki link]]`, so it must be validated as a bare
    // filename before it is joined onto either dir, otherwise `[[../../../x]]`
    // could probe for files outside the Forge.
    let daily_filename = if note_name.ends_with(".md") {
        note_name.to_string()
    } else {
        format!("{}.md", note_name)
    };
    if is_safe_existing_filename(&daily_filename) {
        for dir in ["daily", "weekly"] {
            if note_file_exists(&notes_dir.join(dir), &daily_filename) {
                return Ok((true, daily_filename));
            }
        }
    }

    Ok((false, filename))
}

pub(crate) fn same_note_name(a: &str, b: &str) -> bool {
    use unicode_normalization::UnicodeNormalization;
    let fold = |name: &str| name.nfc().collect::<String>().to_lowercase();
    fold(a) == fold(b)
}

/// Rewrite wiki-link targets that resolve to `old_stem` (a filename without
/// the `.md` extension) so they point at `new_stem` instead. Display text in
/// `[[Display|target]]` links is left untouched. Returns `Some(rewritten)`
/// when at least one link changed, `None` when the content is untouched.
///
/// `slug_shared` says another note still owns the old name's slug, as "Plan
/// copy" does beside "Plan (copy)". A link that only slugifies to it may mean
/// that note, so then only a link naming the old note itself is rewritten.
pub(crate) fn rewrite_links_for_rename(
    content: &str,
    old_stem: &str,
    new_stem: &str,
    slug_shared: bool,
) -> Option<String> {
    if !content.contains("[[") {
        return None;
    }
    let old_slug = note_name_to_filename(old_stem);
    let body = crate::frontmatter::parse_note(content).body;
    let mut out = String::new();
    let mut copied = 0;
    visit_prose(&body, |offset, span| {
        let start = content.len() - body.len() + offset;
        for caps in WIKI_LINK_REGEX.captures_iter(span) {
            if escaped(&span[..caps.get(0).unwrap().start()]) {
                continue;
            }
            let target = caps.get(2).unwrap_or_else(|| caps.get(1).unwrap());
            let effective = target.as_str().trim();
            let names_old =
                same_note_name(effective.strip_suffix(".md").unwrap_or(effective), old_stem);
            if !effective.is_empty()
                && (names_old || (!slug_shared && note_name_to_filename(effective) == old_slug))
            {
                out.push_str(&content[copied..start + target.start()]);
                out.push_str(new_stem);
                copied = start + target.end();
            }
        }
    });
    if copied == 0 {
        return None;
    }
    out.push_str(&content[copied..]);
    Some(out)
}

fn escaped(before: &str) -> bool {
    before.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

fn visit_inline(block: &str, offset: usize, visit: &mut impl FnMut(usize, &str)) {
    if !block.contains('`') {
        visit(offset, block);
        return;
    }
    lazy_static! {
        static ref TICKS: Regex = Regex::new(r"`+").unwrap();
    }
    let last: std::collections::HashMap<_, _> = TICKS
        .find_iter(block)
        .map(|run| (run.len(), run.start()))
        .collect();
    let mut runs = TICKS.find_iter(block);
    let mut start = 0;
    while let Some(open) = runs.next() {
        let at = open.start() + usize::from(escaped(&block[..open.start()]));
        let width = open.end() - at;
        if last.get(&width).is_none_or(|&end| end <= at) {
            continue;
        }
        if let Some(close) = runs.find(|run| run.len() == width) {
            visit(offset + start, &block[start..at]);
            start = close.end();
        }
    }
    visit(offset + start, &block[start..]);
}

fn indentation(line: &str) -> (usize, &str) {
    let text = line.trim_start_matches([' ', '\t']);
    let columns = line[..line.len() - text.len()]
        .bytes()
        .fold(0, |col, byte| {
            col + if byte == b'\t' { 4 - col % 4 } else { 1 }
        });
    (columns, text)
}

fn visit_prose(body: &str, mut visit: impl FnMut(usize, &str)) {
    lazy_static! {
        static ref ITEM: Regex = Regex::new(r"^(?:[-+*]|[0-9]{1,9}[.)])(?:[ \t]|$)").unwrap();
        static ref HEADING: Regex = Regex::new(r"^#{1,6}(?:[ \t]|$)").unwrap();
    }
    let mut fence = None;
    let mut margins = vec![0];
    let mut quotes = 0;
    let mut paragraph = None;
    let mut flush = |start: &mut Option<usize>, end| {
        if let Some(from) = start.take() {
            visit_inline(&body[from..end], from, &mut visit);
        }
    };
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        let begin = offset;
        offset += line.len();
        let (mut indent, mut text) = indentation(line.trim_end_matches(['\r', '\n']));
        let mut depth = 0;
        while indent < 4 && text.starts_with('>') && (fence.is_none() || depth < quotes) {
            depth += 1;
            let rest = &text[1..];
            (indent, text) = indentation(rest.strip_prefix(' ').unwrap_or(rest));
        }
        if depth != quotes {
            flush(&mut paragraph, begin);
            margins.truncate(1);
            quotes = depth;
            fence = None;
        }
        if text.is_empty() {
            flush(&mut paragraph, begin);
            continue;
        }
        if let Some((marker, width, margin)) = fence {
            if indent >= margin {
                let rest = text.trim_start_matches(marker);
                if indent < margin + 4 && text.len() - rest.len() >= width && rest.trim().is_empty()
                {
                    fence = None;
                }
                continue;
            }
            fence = None;
        }
        while indent < *margins.last().unwrap() {
            margins.pop();
        }
        while indent < margins.last().unwrap() + 4 {
            let Some(item) = ITEM.find(text) else { break };
            flush(&mut paragraph, begin);
            let marker = item.as_str().trim_end().len();
            let (spaces, rest) = indentation(&text[marker..]);
            let padding = if (1..=4).contains(&spaces) { spaces } else { 1 };
            margins.push(indent + marker + padding);
            indent += marker + spaces.max(1);
            text = rest;
        }
        let margin = *margins.last().unwrap();
        if indent >= margin + 4 && paragraph.is_none() {
            continue;
        }
        if let Some(marker @ ('`' | '~')) = text.chars().next() {
            let rest = text.trim_start_matches(marker);
            let width = text.len() - rest.len();
            if indent < margin + 4 && width >= 3 && (marker == '~' || !rest.contains('`')) {
                flush(&mut paragraph, begin);
                fence = Some((marker, width, margin));
                continue;
            }
        }
        if HEADING.is_match(text) || matches!(text.trim_end(), "---" | "***" | "___") {
            flush(&mut paragraph, begin);
            paragraph = Some(begin);
            flush(&mut paragraph, offset);
        } else {
            paragraph.get_or_insert(begin);
        }
    }
    flush(&mut paragraph, offset);
}

/// Largest char boundary at or below `i`. The context window below is sized in
/// bytes, so without this a multi-byte character straddling the edge would make
/// the slice panic and abort the process.
fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Smallest char boundary at or above `i`.
fn ceil_char_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub(crate) fn get_link_context(content: &str, link_text: &str) -> String {
    let plain = format!("[[{link_text}]]");
    let alias = format!("[[{link_text}|");
    let range = content
        .find(&plain)
        .map(|pos| pos..pos + plain.len())
        .or_else(|| {
            let pos = content.find(&alias)?;
            let end = content[pos..].find("]]")?;
            Some(pos..pos + end + 2)
        })
        .or_else(|| {
            if !content.contains('<') {
                return None;
            }
            PARSED_LINK_REGEX.captures_iter(content).find_map(|cap| {
                (cap.get(3)?.as_str() == link_text).then(|| cap.get(0).unwrap().range())
            })
        });
    let Some(range) = range else {
        return String::new();
    };
    let start = floor_char_boundary(content, range.start.saturating_sub(50));
    let end = ceil_char_boundary(content, range.end + 50);
    let mut result = String::new();
    if start > 0 {
        result.push_str("...");
    }
    result.push_str(&content[start..end]);
    if end < content.len() {
        result.push_str("...");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_rename_nested_list() {
        assert_eq!(
            rewrite_links_for_rename("- parent\n    - [[plan]]", "plan", "cost", false),
            Some("- parent\n    - [[cost]]".into())
        );
    }

    #[test]
    fn safety_rename_unpaired_backticks() {
        let raw = "a ` [[plan]]\n\n[[plan]] `";
        assert_eq!(
            rewrite_links_for_rename(raw, "plan", "cost", false),
            Some("a ` [[cost]]\n\n[[cost]] `".into())
        );
    }

    #[test]
    fn safety_rename_list_fence() {
        let code = "- ```md\n  [[plan]]\n  ```\n";
        assert_eq!(
            rewrite_links_for_rename(&format!("{code}[[plan]]"), "plan", "cost", false),
            Some(format!("{code}[[cost]]"))
        );
    }

    #[test]
    fn safety_rename_malformed_frontmatter_is_prose() {
        let raw = "---\nbroken: [\n[[plan]]\n---\n";
        assert_eq!(crate::frontmatter::parse_note(raw).body, raw);
        assert_eq!(
            rewrite_links_for_rename(raw, "plan", "cost", false),
            Some(raw.replace("plan", "cost"))
        );
    }

    #[test]
    fn safety_rename_respects_list_and_heading_boundaries() {
        for raw in [
            "- one `\n- [[plan]] `",
            "# heading `\n[[plan]] `",
            "- one\n\n    - [[plan]]",
            "``x` [[plan]]",
            "a ` [[plan]]",
        ] {
            assert_eq!(
                rewrite_links_for_rename(raw, "plan", "cost", false),
                Some(raw.replace("plan", "cost")),
                "{raw}"
            );
        }
    }

    #[test]
    fn safety_rename_keeps_indented_code_and_quoted_fences() {
        for raw in [
            "Example:\n\n    [[plan]]",
            "- one\n\n      [[plan]]",
            "> ~~~\n> [[plan]]\n> ~~~",
            "~~~\n> [[plan]]\n~~~",
            "1. step\n   ```\n   [[plan]]\n   ```",
        ] {
            assert_eq!(
                rewrite_links_for_rename(raw, "plan", "cost", false),
                None,
                "{raw}"
            );
        }
    }

    #[test]
    fn safety_rename_preserves_escaped_examples_and_multiline_code() {
        let literals = "\\[[plan]] `code\n[[plan]]` and ";
        assert_eq!(
            rewrite_links_for_rename(&format!("{literals}[[plan]]"), "plan", "cost", false),
            Some(format!("{literals}[[cost]]"))
        );
    }

    #[test]
    fn safety_rename_preserves_yaml_and_code() {
        let literals = concat!(
            "\u{feff}---\r\ncustom: '[[plan]]'\r\n---\r\n",
            "~~~md\r\n[[plan]]\r\n~~~\r\n",
            "````\r\n```\r\n[[plan]]\r\n````\r\n",
            "`[[plan]]` and ``a ` [[plan]]`` "
        );
        let raw = format!("{literals}[[view|plan]]");
        assert_eq!(
            rewrite_links_for_rename(&raw, "plan", "cost", false),
            Some(format!("{literals}[[view|cost]]"))
        );
    }

    #[test]
    fn parse_wiki_links_plain() {
        let links = parse_wiki_links("See [[Meeting Notes]] and [[Project Plan]].");
        assert_eq!(links, vec!["Meeting Notes", "Project Plan"]);
    }

    #[test]
    fn parse_wiki_links_keeps_legacy_and_markdown_targets_in_source_order() {
        let links = parse_wiki_links(
            r#"[[first.md]] <wiki-link class="ref" data-target="target.md">Label</wiki-link>
               <span data-target="ignored"></span> [[Shown|last]]"#,
        );
        assert_eq!(links, ["first.md", "target.md", "last"]);
    }

    #[test]
    fn parse_wiki_links_with_display_alias() {
        // [[Display|target]] — the target (after the pipe) wins.
        let links = parse_wiki_links("Check [[click me|actual-target]] now.");
        assert_eq!(links, vec!["actual-target"]);
    }

    #[test]
    fn parse_wiki_links_ignores_empty_target() {
        // `[[]]` has an empty capture and must be dropped.
        let links = parse_wiki_links("Start [[]] then [[Real]] end.");
        assert_eq!(links, vec!["Real"]);
    }

    #[test]
    fn parse_wiki_links_does_not_panic_on_unclosed_brackets() {
        // Unclosed or garbled input must not panic; we don't over-specify
        // which links come back from greedy matching.
        let _ = parse_wiki_links("[[unclosed and [[ok]]");
    }

    #[test]
    fn parse_wiki_links_handles_none() {
        assert!(parse_wiki_links("plain text with no links").is_empty());
    }

    // Mirror `src/lib/slugify.test.ts`; update both suites with either slug implementation.
    #[test]
    fn note_name_to_filename_slugifies() {
        assert_eq!(note_name_to_filename("Meeting Notes"), "meeting-notes.md");
        assert_eq!(note_name_to_filename("  Padded  "), "padded.md");
        // Special chars stripped; spaces become hyphens.
        assert_eq!(note_name_to_filename("Q1 / Q2 plan!"), "q1--q2-plan.md");
        assert_eq!(note_name_to_filename("Untitled (3)"), "untitled-3.md");
    }

    #[test]
    fn note_name_to_filename_preserves_unicode() {
        // Accents survive (no more Café/Cafe collision) and NFC-normalization
        // makes decomposed input equal to precomposed.
        assert_eq!(note_name_to_filename("Café"), "café.md");
        assert_eq!(note_name_to_filename("Cafe\u{0301}"), "café.md");
        assert_eq!(note_name_to_filename("日本語ノート"), "日本語ノート.md");
    }

    #[test]
    fn note_name_to_filename_falls_back_when_slug_is_empty() {
        assert_eq!(note_name_to_filename("!!!"), "untitled.md");
        assert_eq!(note_name_to_filename("   "), "untitled.md");
    }

    #[test]
    fn rewrite_links_updates_plain_links_matching_by_slug() {
        let content = "See [[Meeting Notes]] and [[Other]].";
        let out = rewrite_links_for_rename(content, "meeting-notes", "q3-planning", false).unwrap();
        assert_eq!(out, "See [[q3-planning]] and [[Other]].");
    }

    #[test]
    fn rewrite_links_updates_exact_stem_matches() {
        let content = "Daily ref [[2026-07-01]] here.";
        let out = rewrite_links_for_rename(content, "2026-07-01", "2026-07-02", false).unwrap();
        assert_eq!(out, "Daily ref [[2026-07-02]] here.");
    }

    #[test]
    fn rewrite_links_preserves_display_text_in_piped_links() {
        let content = "Check [[the plan|meeting-notes]] now.";
        let out = rewrite_links_for_rename(content, "meeting-notes", "q3-planning", false).unwrap();
        assert_eq!(out, "Check [[the plan|q3-planning]] now.");
    }

    #[test]
    fn rewrite_links_returns_none_when_nothing_matches() {
        assert!(
            rewrite_links_for_rename("See [[Unrelated]].", "meeting-notes", "x", false).is_none()
        );
        assert!(rewrite_links_for_rename("no links", "meeting-notes", "x", false).is_none());
    }

    #[test]
    fn rewrite_links_does_not_touch_other_slugs_sharing_a_prefix() {
        let content = "See [[meeting-notes-archive]].";
        assert!(rewrite_links_for_rename(content, "meeting-notes", "x", false).is_none());
    }

    #[test]
    fn rewrite_links_leaves_a_slug_another_note_owns() {
        let content = "[[Plan copy]], [[plan (copy)]], [[a|Plan (copy)]] and [[QA]].";
        assert_eq!(
            rewrite_links_for_rename(content, "Plan (copy)", "Roadmap", true).unwrap(),
            "[[Plan copy]], [[Roadmap]], [[a|Roadmap]] and [[QA]]."
        );
        assert!(rewrite_links_for_rename("See [[QA]].", "Q&A", "Answers", true).is_none());
        assert_eq!(
            rewrite_links_for_rename("See [[Q&A]].", "Q&A", "Answers", true).unwrap(),
            "See [[Answers]]."
        );
    }

    #[test]
    fn rewrite_links_matches_the_old_name_across_case_and_normalisation() {
        let decomposed = "Cafe\u{301}";
        let content = format!("See [[{decomposed}]].");
        assert_eq!(
            rewrite_links_for_rename(&content, "café", "Bistro", true).unwrap(),
            "See [[Bistro]]."
        );
        assert_eq!(
            rewrite_links_for_rename("See [[PLAN (COPY)]].", "Plan (copy)", "Roadmap", true)
                .unwrap(),
            "See [[Roadmap]]."
        );
    }

    #[test]
    fn get_link_context_returns_surrounding_chars() {
        let content = "Some intro text before [[Target Note]] and some more stuff after it.";
        let context = get_link_context(content, "Target Note");
        assert!(context.contains("[[Target Note]]"));
        assert!(context.contains("before"));
        assert!(context.contains("after"));
    }

    #[test]
    fn get_link_context_supports_alias_syntax() {
        let content = "Start [[label|actual-target]] end.";
        let context = get_link_context(content, "label");
        assert!(context.contains("[[label|actual-target]]"));
    }

    #[test]
    fn get_link_context_returns_empty_when_missing() {
        assert_eq!(get_link_context("no matches here", "Nowhere"), "");
    }

    #[test]
    fn get_link_context_survives_multibyte_chars_at_the_window_edge() {
        // The window is sized in bytes. Walk a multi-byte character across both
        // edges so a boundary-unsafe slice would panic on at least one offset.
        for pad in 0..80 {
            let before = format!("{}{}", "✦".repeat(pad), "a".repeat(pad));
            let after = format!("{}{}", "a".repeat(pad), "✦".repeat(pad));
            let content = format!("{before}[[Target]]{after}");
            let context = get_link_context(&content, "Target");
            assert!(context.contains("[[Target]]"), "lost the link at pad {pad}");

            // The piped form is matched on its display half, so search "Target".
            let piped = format!("{before}[[Target|other-note]]{after}");
            assert!(get_link_context(&piped, "Target").contains("[[Target|other-note]]"));
        }
    }

    #[test]
    fn get_link_context_handles_multibyte_immediately_around_the_link() {
        let content = format!("{}[[Target]]{}", "é".repeat(200), "→".repeat(200));
        assert!(get_link_context(&content, "Target").contains("[[Target]]"));
    }

    fn tmp_forge(tag: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!(
            "moldavite-wiki-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(base.join("daily")).unwrap();
        std::fs::create_dir_all(base.join("notes")).unwrap();
        base
    }

    #[test]
    fn security_regression_note_exists_daily_traversal_never_escapes_forge() {
        // `note_exists` must never let a `[[../foo]]`-style link probe for
        // files outside the daily/ dir via the unvalidated daily-note branch.
        // Plant a neighbor file that a `..` escape would otherwise reach.
        let base = tmp_forge("note-exists-traversal");
        std::fs::write(base.join("foo.md"), "outside daily/").unwrap();

        let (exists, _) = note_exists_in(&base, "../foo").unwrap();
        assert!(!exists);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn regression_note_exists_in_finds_a_locked_standalone_note() {
        // A locked note is on disk only as `<name>.md.locked`. Reporting it
        // missing drew every `[[link]]` to it as a dead link, and clicking one
        // tried to create a note over it.
        let base = tmp_forge("note-exists-locked");
        std::fs::write(base.join("notes/secret.md.locked"), "ciphertext").unwrap();

        let (exists, filename) = note_exists_in(&base, "Secret").unwrap();
        assert!(exists, "a locked note is not a missing note");
        assert_eq!(
            filename, "secret.md",
            "callers key on the plaintext name, not the .locked spelling"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn regression_note_exists_in_finds_a_locked_daily_note() {
        let base = tmp_forge("note-exists-locked-daily");
        std::fs::write(base.join("daily/2026-01-01.md.locked"), "ciphertext").unwrap();

        let (exists, filename) = note_exists_in(&base, "2026-01-01").unwrap();
        assert!(exists, "a locked daily note is not a missing note");
        assert_eq!(filename, "2026-01-01.md");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn note_exists_in_still_resolves_plain_daily_notes() {
        let base = tmp_forge("note-exists-daily");
        std::fs::write(base.join("daily/2026-01-01.md"), "daily body").unwrap();

        let (exists, filename) = note_exists_in(&base, "2026-01-01").unwrap();
        assert!(exists);
        assert_eq!(filename, "2026-01-01.md");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn regression_note_exists_in_resolves_weekly_notes() {
        let base = tmp_forge("note-exists-weekly");
        std::fs::create_dir_all(base.join("weekly")).unwrap();
        for week in ["2026-W36", "2025-W01", "2026-W53", "2020-W53"] {
            std::fs::write(base.join(format!("weekly/{week}.md")), "weekly body").unwrap();
        }
        std::fs::write(base.join("weekly/2027-W02.md.locked"), "ciphertext").unwrap();

        for week in ["2026-W36", "2025-W01", "2026-W53", "2020-W53", "2027-W02"] {
            let (exists, filename) = note_exists_in(&base, week).unwrap();
            assert!(exists, "[[{week}]] is a weekly note, not a dead link");
            assert_eq!(filename, format!("{week}.md"));
        }

        let (exists, _) = note_exists_in(&base, "2026-W37").unwrap();
        assert!(!exists);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn security_regression_note_exists_weekly_traversal_never_escapes_forge() {
        let base = tmp_forge("note-exists-weekly-traversal");
        std::fs::create_dir_all(base.join("weekly")).unwrap();
        std::fs::write(base.join("foo.md"), "outside weekly/").unwrap();

        let (exists, _) = note_exists_in(&base, "../foo").unwrap();
        assert!(!exists);

        let _ = std::fs::remove_dir_all(&base);
    }
}
