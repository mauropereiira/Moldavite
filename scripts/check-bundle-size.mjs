#!/usr/bin/env node
/**
 * Enforce per-asset size budgets on `dist/`.
 *
 * Fails the build if any produced asset (post-minify, pre-gzip) is larger
 * than the matching budget. Budgets are chosen from current sizes plus
 * modest headroom so we notice regressions early.
 */
import { readdir, stat } from 'node:fs/promises';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';

const DIST = 'dist/assets';

// Pattern → raw KB, gzip KB. Headroom is ~20% above current sizes so the
// check catches regressions but tolerates small organic growth.
const BUDGETS = [
  // 260 / 80 (2026-12-21): React and react-dom 19.3 for the 2.13 dependency
  // round. react-dom's production client grew 17% from 19.2 (536 to 625 KB
  // before minifying). Measured 256.5 KB / 78.7 KB gz.
  { pattern: /^react-vendor-.*\.js$/, rawKb: 260, gzipKb: 80 },
  { pattern: /^tiptap-vendor-.*\.js$/, rawKb: 500, gzipKb: 160 },
  { pattern: /^markdown-vendor-.*\.js$/, rawKb: 180, gzipKb: 75 },
  { pattern: /^date-vendor-.*\.js$/, rawKb: 60, gzipKb: 15 },
  { pattern: /^html2pdf-.*\.js$/, rawKb: 1100, gzipKb: 320 },
  // The bundled CHANGELOG.md (?raw) lives in its own chunk so release-notes
  // content doesn't count against the app-code budget and can grow per release.
  // gzip bumped for the v1.6 release-notes section (What's New content ships in this chunk).
  // Bumped for the v1.9 round: this chunk is prose, so it grows once per entry
  // and the only way to hold a line here is to write fewer or worse release
  // notes. Measured 40.2 KB raw / 16.1 KB gz on main at the time of the bump.
  // Raised generously rather than by inches. This chunk is the changelog, so
  // it grows once per release and never shrinks: a tight cap on it has to be
  // lifted every time and therefore signals nothing. Three releases in one day
  // each tripped it by under a kilobyte. What actually needs watching is app
  // code, which has its own budget below. The ceiling here exists only to
  // catch something genuinely wrong — a binary or a dependency landing in this
  // chunk — not to ration release notes. Measured 65.5 KB raw / 25.1 KB gz.
  { pattern: /^changelog-.*\.js$/, rawKb: 160, gzipKb: 55 },
  // 137 / 26: the shared close button and padded hover rule, the Index cards,
  // the top bar and the Settings page. Measured 135.2 KB / 24.8 KB gz.
  // 141 / 27: the Winter theme (two palettes, the day and evening field, the
  // falling snow and the snowflake divider). Measured 138.8 KB / 25.5 KB gz.
  // 149 / 28: the 2.13 readability round (darker and brighter text tokens per
  // theme, visible control edges, thicker focus rings, wider scrollbars, note
  // tints that follow the theme with a hex fallback, the Forge transfer
  // dialog). Measured 146.0 KB / 26.4 KB gz.
  // 152 / 28 (2026-12-21): Vite 8's Lightning CSS keeps more of the Safari 15
  // prefixes than esbuild did (about 3 KB raw, 0.1 KB gz), which left 0.1 KB
  // under the cap. Measured 148.9 KB / 26.6 KB gz.
  { pattern: /^index-.*\.css$/, rawKb: 152, gzipKb: 28 },
  // Mobile CSS loads only on mobile, before the first render.
  // 22: pinning the onboarding step indicator and footer needs a real flex
  // column rather than an auto-height centred sheet, which is ~0.4 KB raw.
  // Measured 20.3 KB raw / 3.7 KB gz; gzip stays inside its existing cap.
  // 27 / 5: the phone fixes of 3b7690a left it at 24.3 KB raw / 4.1 KB gz,
  // over both caps; the editor round (formatting-row states and fade, dialog
  // touch targets, the ink caret) adds 1.7 KB raw. Measured 26.0 KB / 4.3 KB gz.
  // 30 / 5: the rail, Index, Trash page and Settings round (touch switches and
  // sliders, stuck-hover fixes, the page scrim above the keyboard, calendar
  // targets) adds 2.3 KB raw. Measured 28.3 KB / 4.6 KB gz.
  // 36 / 6: the 2.13 iPhone and iPad round (iPad Search palette, two-column
  // Agenda and two-pane Settings, the scrolling Index, 44pt targets, the
  // keyboard-aware caret and strips). Measured 34.5 KB / 5.7 KB gz.
  // 39 / 7: mobile reading (hidden sidebar, Compact bars and margins with 44pt
  // hit areas). Measured 37.4 KB / 6.0 KB gz.
  // 41 / 7: Vite 8's CSS minifier and the round 3 touch-target and narrow iPad
  // window fixes. Measured 39.0 KB / 6.2 KB gz.
  { pattern: /^mobile-.*\.css$/, rawKb: 41, gzipKb: 7 },
];

// Soft cap on combined app (non-vendor) JS — sum of all index-*.js chunks.
// Bumped in 1.5.0 for the plugin sandbox rewrite (worker + RPC wiring).
// Bumped in 1.6.0 for the semantic-search UI (search mode chips + results,
// related-notes panel, lifecycle store) — ~10 KB raw, no new dependencies.
// Bumped another 2 KB for the built-in MCP setup and write-consent controls.
// Bumped for Plugin API v2 host enforcement (stream-capped fetch + redirect
// validation, note-read mapping, Keychain RPC, and the expanded Worker proxy)
// plus the note-rename UI + path-keyed state migration (lazy-loaded modal).
// Bumped for the API v2 host-consent/prompt broker and WordPress install UI.
// PluginDialogHost is lazy-loaded, but this combined budget deliberately also
// counts lazy app chunks, so it includes the small split-chunk/gzip overhead.
// Bumped for the graph-view overhaul (deterministic layout, LOD, fit-view).
// Bumped for force-clustered graph physics + plugin About/instructions dialog.
// Bumped for the community plugin browser (registry list + install states).
// Bumped for the animated welcome screen's inline wordmark glyph geometry;
// the screen is lazy-loaded, but lazy app chunks are deliberately counted here.
// Bumped 2 KB for the permanent icon rail, modular chrome settings and the
// persisted pin-to-mode migration. Gzip remains within the existing cap.
// Bumped 2 KB raw / 1 KB gz for click-relative impact origins and the shared
// outlined signature glyph used by secondary empty states.
// Bumped 3 KB raw / 2 KB gz for the constellation renderer and month event indicators.
// Bumped 3 KB raw for the randomized welcome meteor; gzip remains within the existing cap.
// Bumped 2 KB raw / 1 KB gz for the exclusive active-surface coordinator that
// Index, Agenda, Graph, Timeline and Search now share (~0.5 KB raw measured).
// Bumped 4 KB raw / 2 KB gz for the star-map graph: per-frame galaxy entrance,
// degree-weighted star styling and free panning. Partly offset by dropping
// lucide-react from GraphView; measured 567.3 KB raw / 153.4 KB gz at the bump.
// Bumped 2 KB gz for 2.0: the Cream redesign merged with MCP write-consent, so
// the attributed-agent prompt lands on top of the redesigned chrome. Raw stays
// at 570 — only gzip crossed. Measured 566.5 KB raw / 155.2 KB gz at the bump.
// Bumped 4 KB raw for the WordPress.com publishing UI: the store, the typed
// IPC layer and the footer menu. Measured 571.2 KB raw / 156.6 KB gz at the
// bump; gzip stayed inside 157 and is left alone.
// Bumped 6 KB raw / 3 KB gz for the audit round: per-note write serialisation
// with generations, the external-reload recheck, transactional Forge and root
// switching, the task-list run splitter, and the pinned-notes bar. This is
// machinery whose only job is to stop the app losing a user's writing, which
// is worth more than the kilobytes. Measured 577.9 KB raw / 158.6 KB gz.
// Bumped a further 5 KB raw / 2 KB gz for the accessibility round: a shared
// dialog surface with focus trapping, restoration and topmost-only Escape,
// applied across thirteen overlays that previously had none of it. Keyboard
// users could tab straight out of every modal in the app. Measured 582.4 KB
// raw / 160.3 KB gz.
// Bumped 3 KB raw for 2.2.1: pin reordering with drag and keyboard, the
// overflow menu, inline title renaming, and the calendar's day-mark legend.
// Measured 585.3 KB raw / 161.4 KB gz — only raw crossed, so gzip is left
// where it is rather than given headroom nothing has asked for.
// Bumped 4 KB raw / 1 KB gz for 2.3.0: the browser clipper's Settings card and
// its install sheet, including the two per-browser disclosures. The extension
// itself is a separate package and ships none of its code in this bundle.
// Measured 591.2 KB raw / 162.6 KB gz.
// Bumped 5 KB raw / 2 KB gz for 2.3.1: manual sidebar ordering (a per-Forge
// order store plus reorder drop targets on note and folder rows) and the
// editor footer's two collapse breakpoints, which carry a second row and a
// folded navigation menu. Measured 595.7 KB raw / 164.1 KB gz.
// Bumped 8 KB raw / 3 KB gz for handing editor links to the system browser and
// transactional note readdressing: serialized moves, autosave holds, path-keyed
// state migration, and validated drag feedback. Measured 603.5 KB raw / 166.9 KB gz.
// Bumped 3 KB raw for reversible trash state: optimistic rollback plus archived
// WordPress mappings keyed by backend trash identity. Measured 606.8 KB raw /
// 167.8 KB gz locally and 168.2 KB gz on Linux CI.
// 614: the search-index status block in Settings added 1.8 KB raw (gzip unchanged).
// 617 / 171: the phone shell (platform detection, home header, visual-viewport
// height, the two-level Settings page) added 2 KB raw / 1.3 KB gz. Measured
// 616.0 KB raw / 170.3 KB gz.
// 620 / 172: local-device onboarding, keyboard formatting/dismissal, and mobile
// integration gates add 2.7 KB raw / 0.9 KB gz. Lazy mobile chunks still count.
// Native mobile note/selection exports add ~3.5 KB raw / 1.4 KB gz across the
// entry points and a lazy helper. No new frontend dependencies.
// Separate iCloud Forge selection, inline connection errors and metadata refresh
// add ~2.2 KB raw / 0.7 KB gz. Measured 625.4 KB / 173.8 KB gz; no new dependencies.
// Native appearance, keyboard field visibility and the adaptive iPad layout add
// ~0.7 KB raw / 0.2 KB gz. Measured 626.2 KB / 174.0 KB gz; no new dependencies.
// 630: correctness fixes that cost bytes. Converting task lists through the DOM
// instead of three lazy regexes is what makes nested task items survive a
// round-trip; the rest is HTML-attribute escaping, plugin manifest field bounds
// and worker message shape checks. Measured 628.4 KB / 174.6 KB gz.
// 640 / 179: save on leave only when edited (per-tab saved baselines, held
// saves with retry and the Retry / Save as a copy toast, the close and hidden
// flushes) and tabs that follow folder renames add 8.7 KB raw / 2.8 KB gz.
// Measured 637.1 KB / 177.4 KB gz.
// 634 / 177: Markdown tables (the GFM Turndown rules, insert and edit entries
// in the Format menu, slash menu and phone bar) and Forge-relative image paths
// add 3.5 KB raw / 1.1 KB gz. The table extension itself lands in tiptap-vendor
// (+33 KB raw / +10 KB gz, inside that budget). Measured 632.3 KB / 175.9 KB gz.
// 638 / 178: the table data-loss fixes (merged cells written as a grid, ragged
// rows padded, paragraph-only cells with paste flattening and the split guard,
// escaped wiki-link aliases) add 3.8 KB raw / 1.7 KB gz. Measured 636.3 KB /
// 177.7 KB gz.
// 646 / 181: tables and save on leave together. Measured 644.8 KB / 180.3 KB gz.
// 653 / 183: on-demand iCloud notes (the placeholder tab and its Download
// state, the launch wait for iCloud, the cloud marker in note lists) add 6.6 KB
// raw / 2.0 KB gz. Measured 651.4 KB / 182.3 KB gz.
// 657 / 185: the phone editor round (table and image actions in the
// formatting row, suggestion lists placed against the visible area, typed
// wiki links and the Create row) adds 3.3 KB raw / 1.3 KB gz over 652.1 /
// 182.7 at 3b7690a. Measured 655.4 KB / 184.0 KB gz.
// 660 / 186: the note flow round (a new note opening on its title, inline
// title errors, the share sheet, menus that close together, trash labels for
// locked notes) adds 2.3 KB raw / 1.1 KB gz. Measured 657.7 KB / 185.1 KB gz.
// 660 / 188: the rail round (text hits in Search, the phone Trash page, touch
// taps in the graph and on tags, long-press menus, plain-text previews) adds
// 1.8 KB gz, while dropping General's duplicate backup UI takes 4.4 KB raw.
// Measured 653.3 KB / 186.9 KB gz.
// 666 / 191: the bug sweep after 2.8.0 and iOS calendars add 8.3 KB raw / 2.8 KB gz.
// Measured 661.6 KB / 189.7 KB gz.
// 676 / 195: the plugin directory round (install and update confirmation with
// permission changes, installing from a .zip or folder, safe mode with its
// startup marker, starting and stopping one plugin instead of all) adds
// 11.4 KB raw / 3.4 KB gz. Measured 673.0 KB / 193.1 KB gz.
// 680 / 197: the Autumn round (the seasonal preset, falling leaves, the Settings
// pumpkin and the Index icons) adds 4.7 KB raw / 1.8 KB gz.
// Measured 677.7 KB / 194.9 KB gz.
// 686 / 198: Markdown files opened from outside the Forge (the loose-file IPC
// layer and fidelity check, the on-disk change banner, the guards across
// autosave, menus and plugins, ⌘O) and the window drop guard add 10.1 KB raw /
// 3.1 KB gz. Measured 683.1 KB / 196.2 KB gz.
// 694 / 200: those two together with the default Markdown app prompt (the
// Settings row and the onboarding step). Measured 691.9 KB / 198.9 KB gz.
// 698 / 202: dropped Markdown files (the per-platform drop route, the read-only
// fallback tab and its banner) add 3.1 KB raw / 1.2 KB gz. Measured 695.0 KB /
// 200.1 KB gz.
// 700 / 202: the release welcome pages and shared launch decision.
// Measured 698.7 KB raw / 201.3 KB gz; no new dependencies.
// 711 / 207: the graph's frame loop rewrite (eased hover, Fit view and wheel
// zoom, pan glide, pinch, arrow-key navigation, label placement) adds 10.5 KB
// raw / 4.2 KB gz. Measured 709.4 KB / 205.7 KB gz; no new dependencies.
// 694 / 209: the October round with everything merged (the fixes, the top bar,
// the shared close button, Index cards, the writing toolbar, the graph rewrite
// and the Settings page) less the removed Timeline view. Raw shrank with the
// Timeline gone; gzip grew. Measured 690.2 KB / 207.5 KB gz; no new dependencies.
// 697 / 211: notes keep footnotes, details blocks, HTML comments, bare URLs
// and tight lists through a save (raw Markdown blocks, footnote markers, list
// item spacing). Measured 693.1 KB / 209.2 KB gz; no new dependencies.
// 709 / 216: an untouched block saves as the note spelled it, and an edit is
// replayed onto that spelling (block sources, escapes kept only where needed,
// one mark nesting, raw HTML blocks and inline HTML) for 11.9 KB raw / 4.4 KB
// gz. Measured 703.4 KB / 213.1 KB gz locally and 706.6 KB / 214.1 KB gz on
// Linux CI; no new dependencies.
// 720 / 219: the Agenda's hourly events column comes back and the rail
// Timeline returns as a day-by-day history of note changes (collapsed days,
// paging, week by week). Measured 717.6 KB / 217.9 KB gz; no new dependencies.
// 727 / 221: the Winter season (falling snow, four Index card icons, the
// season's mascot and welcome page) for 3.7 KB raw / 1.1 KB gz. Measured
// 721.3 KB / 219.0 KB gz locally; Linux CI has run about 3 KB higher. No new
// dependencies.
// 734 / 223: holding a save while a note changed on disk awaits its answer,
// queued undo saves, the phone's event details and the Index search shortcut
// for 5.4 KB raw / 1.8 KB gz. Measured 726.7 KB / 220.8 KB gz locally.
// 752 / 231: the 2.13 round (Forge export and import with preview, iCloud
// live updates and the focus re-check, inline images, keyboard menus and
// resizing, the iPad layouts and edge swipe), with the release notes now loaded
// only when shown. Measured 747.5 KB / 228.6 KB gz locally; Linux CI runs
// about 3 KB higher. No new dependencies.
// 758 / 233: the mobile reading round (full-screen notes, line spacing steps,
// Compact on mobile, rename from the top bar, the keyboard hold on long press)
// for 5.0 KB raw / 1.6 KB gz. Measured 752.5 KB / 230.2 KB gz locally.
// 766 / 233: Wi-Fi transfer (the Send and Receive sheets, their status hook
// and the selection entry) for 10.0 KB raw / 2.9 KB gz. Measured 760.4 KB /
// 229.4 KB gz locally against 750.4 / 226.5 on main after the Vite 8 update,
// so only the raw budget moves. Networking and crypto are in Rust, so no new
// JS dependencies. A lazy chunk counts here too, so splitting the sheets out
// would not lower this total.
// 772 / 233: Forges in any Files folder on iPhone and iPad (Open folder and
// Create Forge in folder, the folder list in Settings and Manage Forges, the
// unavailable-folder screen and the folder re-check) on top of Wi-Fi transfer.
// Measured 767.8 KB / 231.6 KB gz locally, with room for Linux CI, so only
// the raw budget moves. No new dependencies.
const APP_JS_BUDGET = { rawKb: 772, gzipKb: 233 };

async function main() {
  let entries;
  try {
    entries = await readdir(DIST);
  } catch {
    console.error(`Missing ${DIST} — run \`npm run build\` first.`);
    process.exit(1);
  }

  const failures = [];
  const matched = new Set();
  let appRaw = 0;
  let appGzip = 0;

  for (const name of entries) {
    const isIndexJs = /^index-.*\.js$/.test(name) || /-.*\.js$/.test(name);
    const budget = BUDGETS.find((b) => b.pattern.test(name));

    const full = join(DIST, name);
    const st = await stat(full);
    if (!st.isFile() || !name.match(/\.(js|css)$/)) continue;
    const size = st.size;
    const gzip = gzipSync(readFileSync(full)).length;
    const rawKb = size / 1024;
    const gzipKb = gzip / 1024;

    if (!budget && isIndexJs && name.endsWith('.js')) {
      appRaw += rawKb;
      appGzip += gzipKb;
    }

    if (!budget) continue;
    matched.add(budget.pattern.source);

    const line = `${name.padEnd(45)} ${rawKb.toFixed(1).padStart(8)} KB   ${gzipKb.toFixed(1).padStart(7)} KB gz`;

    if (rawKb > budget.rawKb || gzipKb > budget.gzipKb) {
      failures.push(`${line}   ❌ over budget (${budget.rawKb} / ${budget.gzipKb} gz)`);
    } else {
      console.log(line);
    }
  }

  const appLine = `${'app (index-*.js total)'.padEnd(45)} ${appRaw.toFixed(1).padStart(8)} KB   ${appGzip.toFixed(1).padStart(7)} KB gz`;
  if (appRaw > APP_JS_BUDGET.rawKb || appGzip > APP_JS_BUDGET.gzipKb) {
    failures.push(
      `${appLine}   ❌ over budget (${APP_JS_BUDGET.rawKb} / ${APP_JS_BUDGET.gzipKb} gz)`
    );
  } else {
    console.log(appLine);
  }

  for (const b of BUDGETS) {
    if (!matched.has(b.pattern.source)) {
      failures.push(`No asset matched ${b.pattern} — chunk renamed or removed?`);
    }
  }

  if (failures.length) {
    console.error('\nBundle size budget violations:');
    for (const f of failures) console.error('  ' + f);
    process.exit(1);
  }
  console.log('\nAll bundles within budget.');
}

main();
