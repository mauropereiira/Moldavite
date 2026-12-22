# Changelog

All notable changes to Moldavite are documented here.

## [Unreleased]

### Fixed

- On iPhone and iPad, Take Photo asks for camera access when you add an image to a note. The permission text it needs was missing.

## [2.13.0] - 2026-12-22

### Added

- **Move a Forge between devices without iCloud.** Settings → Data → **Export Forge** saves the whole Forge as one ZIP: notes, daily and weekly notes, templates, images and empty folders, with locked notes still encrypted. **Import Forge** shows what the archive holds before anything is written and adds it as a new Forge unless you choose to merge or replace. On iPhone and iPad, Export Forge saves to Files, **Share Forge** opens the share sheet, and Import Forge opens Files.
- **Send notes over Wi-Fi.** Send a Forge or selected notes straight to another Mac, PC, iPhone or iPad on the same network, with no cloud or server. The receiving device shows a one-time code and asks before anything is saved, and the transfer is end-to-end encrypted.
- **iPad layouts.** In a wide iPad window, Search opens as a centred palette, the Agenda shows the calendar beside the day, Settings shows its section list beside the open section, onboarding is a centred card, and notes keep a readable line length. A narrow window, such as Slide Over, uses the phone layout.
- On iPhone and iPad, swipe from the left edge to go back from Settings, the Index and the Agenda.
- **More of a note on screen on iPhone and iPad.** Hide the sidebar for a full-screen note with the button at the top, which brings it back too. Moldavite remembers the choice.
- Line spacing has Tight and Relaxed steps next to Compact and Normal in Settings → Appearance. Lists, tasks, quotes and headings follow it.
- On iPhone, tap the note's name in the top bar to rename it.
- Zoom the whole window with ⌘+, ⌘- and ⌘0 (Ctrl on Windows and Linux). The shortcut help lists them.
- Geist is available as an editor font in Settings → Appearance.
- Choosing a Forges folder shows the Forges found there before switching, and offers the parent folder if you picked a Forge itself.
- **Forges in any folder on iPhone and iPad.** **Open folder…** and **Create Forge in folder…** in the Forge switcher and Settings → Data use a folder from Files: On My iPhone, iCloud Drive, Dropbox, OneDrive, Google Drive, a USB drive or a server. Pick the same folder your Mac uses as its Forges folder and the same Forges open on both. Notes another app changes update in place, notes the provider hasn't downloaded yet open with Download, and if the folder goes away Moldavite says so and lets you choose it again instead of opening something else.

### Changed

- **Easier to read in every theme.** Labels, hints and secondary text are darker in light themes and brighter in dark ones, and error, warning and success colours stay readable on the page, on their own fill and on coloured notes.
- Checkboxes, switches, inputs and task boxes have a visible edge, a finished task is shown by colour and a strike instead of fading, keyboard focus has a thicker ring, and scrollbars are wider and easier to see.
- Note colours follow the current theme instead of staying cream, and the control is spelled Color.
- Headings and code blocks follow the font size setting.
- The Wide editor width is 110 characters, and it is no longer narrower than Narrow in a small window.
- Moldavite follows Windows High Contrast and the system's increase contrast setting, and native menus and scrollbars match dark themes.
- The System Sans font uses the platform's own face on Windows and Linux.
- Messages stay up while the pointer or keyboard focus is on them, and errors stay for 8 seconds.
- In a window too narrow for them, a pinned Index or Agenda opens over the note instead of squeezing the editor out.
- Exported PDFs use the app's ink and link colours.
- On iPhone, the Index scrolls as one page with full-height lists, and long note titles wrap instead of being cut off.
- On iPhone and iPad, the launch screen matches the app's background in light and dark, pages share one header, and small text and touch targets meet Apple's minimums.
- On iPad, tooltips appear with a trackpad, and ⌘F focuses the Index search.
- Compact mode now tightens the note title, page margins and footer on iPhone and iPad, and every control keeps a full-size tap target.
- Saving a note and reopening the Index are much faster in large Forges, and folded Notes and Daily sections skip their hidden rows.
- Moving or trashing a selection refreshes each list once and shows one summary.
- Large Forges use less memory for backlinks, the graph and search indexing, do less work when a folder changes, and stay responsive while colours and permissions are checked at startup. Large synced Forges refresh their note list faster.
- A web address typed bare in a note now stops at an en dash or full-width punctuation right after it, and addresses such as `http://[::1]/` become links.

### Fixed

- With animations turned off (Reduce motion on macOS, Animation effects off on Windows), note rows in the Index and events in the Agenda show again. They waited for a fade-in that never ran.
- While the "This note changed on disk" dialog is open, your edit waits for your choice instead of autosaving underneath it, so Use disk version keeps the disk version and your text goes into one conflict copy.
- On Windows and Linux, screen readers name the icon rail's shortcuts with Ctrl and Alt instead of Command and Option.
- On iPhone and iPad, a long press to select text in a note no longer brings up the keyboard and moves the page. Tap the note, or choose Format or Insert, to type.
- A note open on one device updates in place when you change it on another iPhone, iPad or Mac, keeping your place, and says "Updated from another device".
- Moldavite checks the open note again when you come back to the app, without mistaking your own last save for a change made elsewhere.
- If another device locks a note you have open, Moldavite closes it, or keeps your unsaved text with a warning, instead of showing it empty.
- A note renamed on another device or by another app stays open under its new name, keeping your place, and an edit still being saved follows it there.
- On iPhone and iPad, backlinks and search catch up with notes changed outside Moldavite when you come back to the app.
- Tab and Escape stay inside an open dialog, and closing a save or open panel returns focus to the button that opened it.
- On iPhone and iPad, notes added or removed outside Moldavite in a Forge on the device show in the Index when you come back to the app.
- iCloud notes changed elsewhere, or out of date when the app opened, are fetched as soon as iCloud has them instead of when you next open them.
- On iPhone and iPad, the note list, backlinks and search pick up notes added or changed on another device, and opening the synced Forge after using a local one fetches what changed in the meantime.
- Note colours changed outside Moldavite or on another device show without a restart, and a colour you just picked is never undone by a slower refresh.
- A folder renamed or added outside Moldavite appears in the sidebar right away.
- Daily and weekly "(copy)" notes pick up changes made outside Moldavite, and resolving a conflict on one keeps the right file.
- A note you were leaving keeps your edit when its save fails after you have started typing in another note, and the window won't close until it is saved or kept.
- Undoing while Moldavite is still saving the note you are leaving saves the undone text.
- Saving a failed note as a copy no longer erases what you typed while the copy was being written.
- Opening New or a pinned note no longer closes a file from outside the Forge whose changes haven't been saved, and a file that was moved or deleted while open offers **Save a copy and close…**.
- Plugins, plaintext exports and tag renames that read an open note no longer stop your next save from keeping a conflict copy of changes made elsewhere.
- Renaming a tag updates notes you have open, so editing them no longer brings the old tag back, and it leaves code blocks, code spans and wiki link headings alone.
- Centred and right-aligned headings keep their alignment, and a centred paragraph keeps its wiki links when it is the whole note.
- A code block holding an indented run of backticks no longer ends early when saved.
- Linked images, images inside a sentence and image titles survive edits elsewhere in the note.
- An image on its own in a table cell is no longer deleted when the note is saved.
- The calendar's task dot updates when you leave a daily note straight after ticking off a task.
- ⌘⇧L switches the theme without also left-aligning the paragraph.
- Renaming a note leaves code examples, YAML and escaped examples alone, updates links in nested lists and after unmatched backticks, keeps code inside lists and quotes intact, and leaves links alone when another note has the same name. Backlinks follow the rename only once the linking note has been updated.
- Saving keeps trailing blank lines in multiline YAML values.
- Locking a note waits for saves from Moldavite and MCP agents on the same device, stops if a note is edited while it is being encrypted, and keeps an edit another app saves at the same moment.
- Deleting a note you cleared no longer erases text an MCP agent added to it a moment earlier, and a note you create never replaces one an agent created with the same name.
- Duplicating a note, making one from a template or creating one from a link never replaces a note another app or device created under that name a moment earlier. Duplicates and template notes take the next free name instead.
- A Forge whose notes, daily or weekly folder is a link to another folder no longer lists or creates notes in that other folder.
- Backlinks, Linked mentions, the graph and the Trash keep a locked note private when a lock was interrupted or sync left a plaintext copy beside it. Opening or duplicating that note, and MCP agents, can't read the plaintext copy either until you unlock the note.
- On a Mac, notes and folders with accented names, such as Café, can be locked, unlocked, moved and deleted again instead of failing with "A file moved during this operation".
- Notes and folders stay where they are if the Trash cannot record their details.
- Delete All and Repair Permissions stop if a note folder is a symbolic link, and Repair Permissions skips files that are already private.
- Startup leaves other Forges in place, and a change in the capitalisation of the active Forge's name can no longer expose it to deletion.
- Importing a ZIP that holds only part of a Forge, or only templates, can no longer replace your notes, and a merge that reaches a damaged file adds none of the notes before it.
- Export Forge, merging an import and loading a settings file save your latest edits first, and stop if one of them cannot be saved.
- Exporting selected notes gives same-named notes distinct file names, never overwrites an existing file, and refuses locked notes before reading them.
- Replacing a Forge checks again for edits made while the archive was unpacking, and keeps a recovery copy of anything that changed instead of deleting it.
- Imports refuse archives with duplicate entries or daily and weekly notes inside subfolders, and refuse folder names that this drive would merge into one, such as `Work` and `work` on a Mac or Windows PC. Linux exports keep both folders.
- Merging an import works on drives without hard links, such as exFAT USB drives, never leaves a half-written note behind, waits for saves from MCP agents, and lists the files it added if it stops partway.
- An import that finished but couldn't clean up after itself says so, instead of reporting a failure.
- On Windows, exporting and restoring keep existing file names such as `Reports..md` and long names.
- Import previews run in the background, and encrypted backups use far less memory to make and open, so large ones work on iPhone and iPad.
- Exports and backups run off the main thread, so the window stays responsive while they work.
- The Replace confirmation opens with keyboard focus on Back.
- Backlinks and the graph include links written as `[[note.md]]` and older HTML wiki links, and renaming another note no longer redirects them.
- Switching Forges no longer shows backlinks from the previous Forge.
- The Obsidian importer finds images stored beside their notes.
- The command palette keeps the highlighted result in view as you arrow through it, and screen readers announce it.
- Sidebar, dropdown and the editor footer's folded Actions menus work from the keyboard: arrows, Home, End and Escape, one menu at a time, with focus returned to where you were.
- Delete confirmations keep focus on Cancel, and the Delete button stays red under the pointer.
- The Index and Agenda can be resized with the arrow keys, Home and End, a double-click on the handle resets the width, and resizing stops before the editor gets too narrow.
- Linux starts even when its desktop registration tools are missing, and links work from AppImage paths with spaces.
- On Linux, Settings → General opens the Forge in your file manager.
- Debian and RPM installs point to the matching package on the releases page, and Linux checks which package it is before offering an update.
- Windows keeps Firefox and Chromium clipper connections working together, even if upgrading the browser pairing fails.
- Timed Agenda details stay visible near the window's edges, events without a link open in a dialog, and long descriptions scroll while Close stays in view.
- When the system drops file change events, for example during heavy disk activity, Moldavite rechecks the Forge's notes and the Forge list instead of missing those changes.
- Relaunching Moldavite or following a note or plugin link restores a minimized window.
- On iPhone, Format and Insert no longer dismiss the keyboard, and the caret stays visible above the keyboard and formatting row.
- On iPhone, Search results end at the keyboard, and Done on the keyboard no longer closes Search.
- On iPhone and iPad, the iCloud waiting screen no longer sits under the status bar, and Larger Text no longer overflows the Index, Search or Home.
- The startup check that makes notes and note folders private to you now only touches files and folders that are really inside the Forge: it no longer follows a link to change the permissions of something elsewhere, and it skips Forges outside Moldavite's Forges folder. Folders Moldavite creates are private to you, and the note list still loads if a folder can't be created.
- Images no longer load from a Forge whose images folder is a link to another folder, because that let the app display any file in the linked folder.
- Error messages no longer show part of a folder's path when a folder name holds an apostrophe or a comma, such as O'Brien.
- If Moldavite's settings file is damaged or can't be read, Moldavite says so and keeps a copy of it, instead of quietly opening the default Forge and later overwriting your settings.
- If a sync app or another program changes a note at the moment Moldavite saves it, both versions are kept: the other one as a conflict copy beside the note. This also holds on drives and shares that can't swap two files in one step, and when Moldavite can't read the other version.

### Security

- Updated the bundled SQLite to 3.55.0 for RUSTSEC-2026-0459, a SQLite CVE, on Mac, Windows and Linux (iPhone and iPad use the system SQLite). Also updated the app updater to 2.14.1, which replaces a zip library with six advisories and, on Mac, no longer deletes the installed app when an update fails to install; serde_json for three advisories; and DOMPurify to 3.5.2. Build and test dependencies (vite, vitest, cross-spawn and others) are patched too, and `cargo audit` and `npm audit` report no vulnerabilities.

## [2.12.0] - 2026-11-26

### Added

- **Winter.** A new Winter theme in Settings → Appearance, light and dark: soft snow with cranberry, pine and gingerbread by day, midnight blue and candlelight by night. With it on, the home screen shows a cabin in the hills. In light mode a snowman skis down the slope with a dog at his heels; in dark mode it's the same view on a festive evening, with lights on the cabin and a Christmas tree. Selected text, the typing cursor and ticked to-dos take the theme's accent, divider lines carry a tiny snowflake, and the Index shows small icons beside Notes, Folders, Daily and Tags. With any theme, snow falls across the home screen, a small snowman sits in the corner of Settings, and About says it's the Winter edition. Turn the seasonal bits off in Settings → Appearance → Seasonal touches.

- **Numbered to-do lists.** A list written as `1. [ ] item` shows a number and a checkbox on every item. Type `[ ] ` at the start of a numbered item to make one, and press Enter for the next number.

### Changed

- Autumn stays as a theme you can keep, with its own field, leaves and pumpkin.
- Updated the libraries that clean and render Markdown, read and write zip files, secure connections and parse web addresses, for their latest security fixes.

### Fixed

- A note's header shows the date the note was last edited, not the date you opened it.
- Buttons filled with the accent colour, like Next and Done on the welcome pages and Enable on a plugin's permission sheet, have readable labels in dark themes.
- On iPhone and iPad, exporting your notes, an encrypted backup or your settings works again. It used to stop with "Cannot write to system directories" before the save sheet opened.
- On iPhone and iPad, Settings dialogs such as New template stay above the keyboard.
- A template, or an image you paste or drop, no longer lands in a different note if you switch notes while it is loading.
- **Switch Forge…** in the Quick Switcher opens the Forge list even when the Index is closed.
- A link to a note or to today's note, like the one the iPhone widget uses, no longer opens the note underneath an open Index, Agenda or Search.
- The Settings (⌘,) and New note (⌘N) shortcuts work while the Timeline is open.
- The Trash popover opens beside its button instead of floating above it when the Trash is nearly empty.
- Restoring one note out of a folder in the Trash shows up in the Timeline and in search at the place it was restored to.
- The Timeline's history stays within its size limit when another app changes many notes.
- Typing no longer re-registers the WordPress sign-in listener on every keystroke, and a closed Quick Switcher no longer redoes its last search after each save.
- Clicking the note you already have open no longer discards what you typed while it was being read again.
- Undoing back to the last saved text while a save is still being written no longer loses the undo.
- Clearing a daily or weekly note and leaving it keeps your change and tries again if the note could not be removed.
- On Windows, installing an update waits for your last edits to be saved first.
- A to-do item with a second paragraph keeps the blank line between its paragraphs, and to-do lists with blank lines between items no longer show an empty line in each item.
- Bold, italic, code and links in a centred or right-aligned paragraph are kept when the note is reopened.
- A numbered to-do list (`1. [ ] item`) keeps its numbers when the note is saved. It used to come back as a plain bulleted to-do list.
- An empty checkbox left at the end of a to-do list stays a checkbox when the note is opened again. It used to come back as a bullet reading `[ ]`.
- A note that starts with an HTML block and continues in Markdown opens as formatted text.
- **Copy URL** on a note inside a folder called `daily`, `weekly` or `notes` opens that note and not a different one.
- The Timeline moves on to the new day when it is left open past midnight.
- Find (⌘F) opens the Index and its search box when the Index is closed.
- On iPhone and iPad, tapping an event in the Agenda shows its full details.
- If locking a note was interrupted, the text left behind can no longer be found through search, agents or an export.
- An agent connected to semantic search no longer gets notes that were locked or deleted after it connected.
- The app can now load only pictures from a Forge's `images` folder into the page, not other files.
- A `notes` folder that is a link to somewhere outside the Forge is no longer written to or indexed.
- Saving is faster in large Forges: wiki links, pinned tabs and tags are no longer checked against every note after each save or keystroke.

## [2.11.0] - 2026-10-06

### Added

- **One top bar for your notes.** The note you open appears in the bar at the top, ready to pin or unpin right on its tab or from the note's corner. Pinned notes sit first, and tabs that don't fit fold into an Open tabs menu where you can open, pin, unpin and close each one. On the phone, a Tabs button opens the same list.
- **A writing toolbar** above the line you are on, with block type, bold, italic, underline, strikethrough and link, plus a + in the margin that opens the / menu. Turn it off in Settings → Writing. On the phone, the formatting row is Undo, Redo, Format and Insert.
- **The Timeline is a history of your notes.** It lists what you created, edited, renamed, moved, deleted and locked, day by day, newest first. Days start folded with a count, today and yesterday open, and each day shows 10 changes with Show more. Previous week goes further back. The history stays on your device and is never uploaded.

### Changed

- **Settings is a full page** with grouped sections and a search box. Long explanations moved into (i) notes, rarely used options fold under More, and Import and the danger zone live in Data. On iPhone and iPad, Settings shows only what works there.
- Auto-save always waits 300 ms and no longer shows Saving in the footer. If a save fails, the note itself says so, with Try again and Save as a copy.
- Simpler settings: one Quiet home screen switch replaces four home screen switches, the backlinks panel and section have their own switches without a master switch, and the width sliders are gone (drag the column edge).
- **The Index is a set of cards** that fit the window, each list scrolling inside its own card, warmer in light themes.
- One close button everywhere, every highlighted control gets the same padding, and on/off switches take a soft tint of your theme.
- The Agenda shows your calendar events hour by hour, with all-day events at the top.
- The graph moves with you: stars trail a little as you pan, zoom or drag and settle into place, and a dragged note pulls its neighbours. Hovering a note shows its name in bold and only its neighbours' names, and the graph no longer flickers.
- Onboarding keeps one card size, so the progress bar and buttons hold still, and the text always fits the card.
- A carved jack-o'-lantern for the Autumn touches.
- The home screen pauses its animations while something covers it or the window is hidden.
- The Moldavite website moved to [moldavite.dev](https://moldavite.dev), and the app's Privacy link now opens the policy there. Agent Skills have a page on it too, at [moldavite.dev/skills](https://moldavite.dev/skills).
- Typing in a large Forge is faster: the sidebar no longer redraws on every keystroke, and the backlinks index rebuilds in a fraction of the time.
- Opening the Graph and renaming or moving notes and folders no longer freeze the window on Windows and Linux.
- With semantic search on, the search index is written at most every 30 seconds instead of on every save.

### Removed

- The asteroid cursor on the home screen.

### Fixed

- Saving a note you did not edit leaves it exactly as it was: footnotes, `<details>` blocks, HTML comments, Obsidian callouts, bare links, list markers and spacing, line breaks and your own backslashes all stay as written, and an edit changes only the lines you touched.
- The calendar walkthrough, confirmations, the template picker and the link dialog open above the Agenda, the Index, the graph and Settings, and toasts and the update notice no longer hide behind them.
- Code samples keep `[[...]]` as written when a note is saved; it is no longer turned into a link inside code.
- Strikethrough, brackets inside to-do text like `arr[x]`, and headings 4 to 6 survive saving.
- Undoing back to the saved text and then leaving the note no longer saves the undone text.
- An edit that failed to save is kept and retried when you close its tab, and Moldavite won't switch Forge or relaunch for an update while a save is still failing.
- Emptying one copy of a daily or weekly note (a conflict copy, for example) no longer hides the other copies from the note list.
- A note left both locked and unlocked by an interrupted lock is listed once, and unlocking it settles the pair. If the two differ, the unlocked text is kept as a conflict copy first.
- Folders renamed or moved outside the app (Finder, git, a sync tool) keep search and backlinks pointing at the right notes, and notes changed outside the app are refreshed in semantic search.
- Wiki links to weekly notes, like `[[2026-W40]]`, resolve.
- Sidebar tag counts update right after a save.
- A daily note made from a template gets its own date and day, not today's, and a weekly note gets its week.
- Adding Option (Alt) to a shortcut no longer triggers the shortcut without it.
- If Moldavite fails to start, it shows its recovery screen instead of an empty window.
- Renaming a folder inside another folder on Windows no longer breaks saving the notes in it.
- A clip saved with the same name as a locked note gets a new name instead of sitting beside it.

### Security

- Plugins run under the app's Content Security Policy, so a plugin can only reach the sites it declared.
- Plugins can't read a locked note while it is open for viewing.
- Search no longer shows results from notes that were locked or deleted since they were indexed, and the search index overwrites deleted text.
- Uninstalling a plugin deletes the secrets it stored.
- Repeated wrong passwords keep the unlock delay growing instead of resetting it.

## [2.10.1] - 2026-10-03

### Added

- An autumn field at the bottom of the home screen with the Autumn theme: a scarecrow, pumpkins, a leaf pile and hay bales. Redrawn falling leaves and pumpkin, a faint sun or moon in the sky, and sparkle stars in the constellations.

## [2.10.0] - 2026-10-03

### Added

- **Open any Markdown file with Moldavite.** Choose Moldavite in Finder's Open With, double-click a `.md` file once Moldavite is its app, drop it on the Moldavite window, or press ⌘O (Ctrl+O) or use **Open File…** in the Quick Switcher. When its location is available, the file opens in its own tab and saves back to the same file, wherever it lives; it is not copied into your Forge. A file inside your Forge opens as that note instead. The tab says **Not in Forge** and shows where the file is, and its More menu can show it in Finder, add a copy to your Forge, save a copy or export a PDF.
- A file Moldavite cannot save, or whose formatting the editor would change (raw HTML or anything else the editor cannot hold as written), opens view-only and says why. **Edit anyway** lets you edit a file the editor would reformat. Nothing is written until you type.
- If the file changes on disk while it is open, Moldavite stops saving it and asks: **Reload**, **Keep mine** or **Save a copy…**. It never writes a conflict copy into the file's folder.
- **Make Moldavite your Markdown app.** Settings → General shows whether Moldavite opens `.md` files and has a **Make default** button on Mac and Linux. Windows does not let an app set this itself, so there the button opens Default Apps settings. Existing users see the option once in a short welcome to this release, unless Moldavite is already the default.
- **Autumn.** A new Autumn theme in Settings → Appearance, light and dark: a golden wheat ground with maple, cranberry and olive in notes. With it on, selected text, the typing cursor and ticked to-dos turn maple, divider lines carry a tiny leaf, and the Index shows small icons beside Notes, Folders, Daily and Tags. With any theme, a few leaves drift across the home screen, a small pumpkin sits in the corner of Settings, and About says it's the Autumn edition. Turn the seasonal bits off in Settings → Layout → Seasonal touches.

### Fixed

- Opening a Markdown file to launch Moldavite defers onboarding and release welcome pages until the next normal launch, leaving the file visible.
- Closing a file opened outside the Forge keeps its tab and edits when saving fails, including when the file changed on disk or was moved.
- **Dropped Markdown files open editable** and save to the original file when Moldavite can recover their location. Otherwise they open read-only with **Add to Forge**. Other dropped files are ignored, and window drops no longer navigate away from the app.

## [2.9.1] - 2026-09-28

### Added

- **Install a plugin from a file.** Settings → Plugins has **Install from .zip…** and **Install from folder…** for a plugin you made or downloaded. Moldavite checks it first with the same rules as every installed plugin, shows what it can do and which sites it can send data to, warns that it did not come from the reviewed directory, and installs it turned off.
- **Safe mode for plugins.** If Moldavite crashes, freezes or is quit while plugins are starting, the next launch starts with plugins off and names the ones that were starting, so a bad plugin can no longer keep Moldavite from opening. You can also start without plugins on purpose with `--safe-mode`, stop every plugin from Settings → Plugins, or turn a plugin off from any dialog it opens. The plugin guide has the exact steps for Mac, Windows and Linux.

### Changed

- Every plugin install now asks first, including from the community list, and an update shows which permissions and sites are new and which are no longer asked for.
- The community list can be searched and links to each plugin's source and a report form. A plugin that needs a newer Moldavite says so instead of disappearing from the list, and one whose files changed since you approved it shows **Needs review**.
- Turning one plugin on or off, or opening Settings → Plugins, no longer restarts every other plugin.
- A plugin's minimum Moldavite version is now enforced instead of being informational.

### Fixed

- **The iPhone and iPad app opens again on iOS 27.** Version 2.9.0 closed immediately at launch on iOS 27, because apps built for iOS 27 must use Apple's newer way of managing app windows. Moldavite now does.

- **Publish to WordPress** installed from the community directory registered no commands, because its listing was missing a permission the app requires. The listing is fixed as version 1.0.1, which matches the copy bundled with Moldavite.
- The permission for a plugin's stored credentials no longer says macOS Keychain on Windows and Linux.
- Confirmation dialogs opened from Settings, such as "Allow agents to write notes?", no longer show up cut off at the top when the Settings page is scrolled.

## [2.9.0] - 2026-09-27

### Added

- **Apple Calendar and Google Calendar on iPhone and iPad.** Connect either or both in Settings → Calendar and your events appear in the Agenda under the month calendar; Settings → Features can hide that timeline. Google signs in through Apple's own sign-in sheet inside the app. Apple Calendar needs Full Access: "Add Events Only" cannot show events, so it now reads as not allowed, with the steps to change it, instead of looking connected and showing empty days. Tapping an event opens its link. Calendars appear as soon as you allow access, without restarting the app.

- **Google Calendar in the released apps on Mac, Windows and Linux.** Earlier releases were built without the app's Google credentials, so Google Calendar said it was not configured. On Windows and Linux, Settings → Calendar now says plainly that Apple Calendar needs a Mac, iPhone or iPad.

### Fixed

- **Opening another note no longer blanks the editor with "Editor encountered an error."** Once you had selected any text, following a wiki link or switching notes could leave the editor empty, and after a few switches it showed that message until you picked yet another note. The floating formatting toolbar was the cause.

- **Undo can no longer overwrite a note.** Pressing ⌘Z, or Undo on iPhone, right after opening or switching a note used to undo the opening itself: the previous note's text appeared in this one and was saved into it, a daily note could be emptied and deleted, and after an agent or sync rewrote a note, Undo put your older text back over theirs. Opening a note now starts with nothing to undo.

- **Exports and duplicates of notes in folders.** Export as Markdown or plain text, from the Index or the editor's More menu, exported the wrong note or failed for a note inside a folder. Duplicate in the editor's menu put the copy at the top level instead of beside the original. Duplicate is no longer offered for daily and weekly notes, where it made an undated copy.

- **Folders keep their notes' colours, pins and order.** Renaming or moving a folder lost the colour, pin, manual order and place in Recent of every note inside that was not open, and collapsed the folder. A restored folder now appears in the Index straight away instead of after a restart, which on iPhone it needed.

- **Renaming.** Changing only the capitalisation of a note, folder or Forge name ("meeting" to "Meeting") no longer fails with "already exists" on a Mac or iPhone. Renaming one of two notes that share a name in different folders no longer rewrites the links meant for the other.

- **Locking.** Remove lock on a note you had opened this session left it read-only until restart. Locking and unlocking now write the new file before removing the old one, so an interruption can no longer leave encrypted text in a note that looks unlocked. Publish to WordPress is no longer offered on a locked note opened for viewing.

- **Search, backlinks and tags stay current.** Search found notes at their old paths after a folder was renamed, moved or deleted. Backlinks from the previous note stayed on screen for a moment after switching, two notes with the same name in different folders mixed up each other's backlinks, and edits made outside the app, by an agent, sync or git, now update backlinks without a restart. The Tags list ignored edits and tag renames until restart.

- **Trash.** A damaged Trash record is set aside instead of being replaced, which left every trashed note impossible to restore. Emptying the Trash keeps the entries it could not remove, and shows what is left.

- **Backups and imports.** A backup holding a note with a character such as `:` or `?` in its name could not be restored at all. A merge import no longer puts a plain note beside the locked note of the same name.

- **Forges.** Renaming a Forge no longer disables its plugins or forgets its pinned tabs, recent notes, sort order and open folders, and renaming the open Forge or changing the Forges folder no longer leaves search, backlinks, images and outside edits working from the old place until restart. A new Forge with a deleted one's name no longer inherits its plugin permissions. Settings export and import now carry folder state.

- **Templates.** A note from a template under a name already in use is created as "Name (2)" instead of a blank note that lost the template, and New Note from Template in the command palette makes a new note instead of applying the template over the open one.

- **Calendar and Timeline.** Week numbers were one week behind, so clicking a week opened the week before it, including at New Year. Today clears a selected week and brings the calendar back to this month. Sync refreshes the month's event dots. The Timeline respects turning calendar sync and all-day events off, and daily notes dated in the future appear under Upcoming rather than This week.

- **Shortcuts.** On a Mac, iPad or iPhone keyboard, Ctrl no longer stands in for ⌘, so Ctrl+N moves to the next line again instead of making a note. ⌘K opens Insert link only, without also jumping to search. Pressing Return to confirm Japanese or Chinese input in the command palette no longer opens a note.

- **Settings that did nothing.** Spell Check changes take effect straight away rather than after a restart, and Auto-capitalize now works in notes on iPhone and iPad. Default Note Type never changed anything and is gone: New makes a note and Today opens the daily note. Disabling a plugin while plugins were reloading could leave it running.

- **Links.** Edit Link with the cursor inside a link changes that link instead of adding a second one beside it. Copy wiki link copies a complete `[[link]]`.

- **iPhone.** Search and the lock and unlock password field raise the keyboard when opened. A note still in iCloud that was already open in a tab no longer opens as a blank, editable note. Naming a new note and moving away quickly can no longer delete it as empty. Replaying the tour starts at the beginning.

- A "Couldn't save" message with Retry is no longer pushed away by newer messages.

- Following a link to a note that does not exist yet lists the new note in the Index straight away, and the link stops looking missing. The Index's Backlinks section finds links that differ from the note's name only in spacing or case, as Linked mentions already did. Tapping a #tag right after launch opens the Index filtered to it.

- Following a link to a note that does not exist yet names the new note after the link, and naming a brand-new note no longer says "inbound links updated". Linked mentions show readable text instead of raw Markdown and image tags. The Index sort button names the sort in use, date sorts included. The word count updates when you switch notes. Paragraphs that end in a link no longer gain a large gap after the Trash preview is closed.

- Agenda event times and the last sync time use the same 24-hour clock as the timeline beside them, and an empty day that is not today says "No events" rather than "No events today". On iPhone, tapping an image no longer brings up the keyboard.

- On iPhone, opening another note no longer leaves the formatting row up over it, editing the new note. Focus mode is no longer offered on the phone, where it hid the rail and left no way back to Settings. Settings → Templates' New template button is visible again.

## [2.8.0] - 2026-09-23

### Added

- **Share a note from iPhone.** Share → Share note… opens the iPhone share sheet with the note as a Markdown file, so it can go by AirDrop, Messages or Mail, or be saved to Files. On iPad the sheet opens in the middle of the window.

- **Five new themes that each look like their own theme: Sage, Slate, Clay, Plum and Graphite.** The old presets mostly changed the page background and one small accent, and in light mode four of them were shades of beige, while Dracula and Nord had no light version at all and quietly showed Cream. Each new theme has a light and a dark version and colours the page, sidebar, rail and panels in its own hue, with a stronger but still calm accent and its own heading and link colours in notes. Cream is unchanged. If you used Solarized or Nord you are moved to Slate, Dracula to Plum, and Sepia or Gruvbox to Clay.

- **The icon rail can sit on the right.** Choose Left or Right under Settings → Layout → Rail side, on the desktop, iPhone and iPad. A pinned Index moves with the rail so the two stay together, and a pinned Agenda takes the other side. Tooltips and the Trash open towards the note. On iPhone in landscape, the rail's buttons now stay clear of the camera and the rounded corners on either side.

- **Notes in the iCloud Forge that are not on this device yet open with a Download button.** The note list and the quick switcher mark them with a small cloud. Opening one shows "This note is in iCloud" instead of an error; Download fetches just that note, and it opens for editing as soon as it arrives. If the download fails or you are offline, the reason is shown with Try again. Nothing downloads a note until you ask, so notes stay on demand on iPhone and on a Mac with Optimize Mac Storage.

- **Tables you can edit, which no longer fall apart when a note is saved.** Every cell of a Markdown table used to be flattened into its own paragraph. Insert a table from `/` or the Format menu, press Tab to move between cells, and add or remove rows and columns from the Format menu, or on iPhone from the formatting row while the cursor is in a table. They are saved as ordinary pipe tables, with column alignment, bold, links, code and aliased wiki links in cells kept, and pasting a Markdown table turns it into one. A cell holds text: a list or heading pasted into one becomes plain lines, and merged cells from a spreadsheet or web page are saved as the full grid. Tables are drawn as a hairline grid with a marked header row, Table is unavailable while the cursor is already in one, and a new table puts away the empty-note template prompt and is kept in a daily note even before you fill it in. (#146)

### Changed

- On iPhone, the onboarding tour shows the rail's calendar icon for Agenda (it showed the graph's), its Next is underlined in ink rather than a second green, and a few desktop words are gone from the phone: the locked-note message says to unlock from the Index, not the sidebar, and the graph's Fit view no longer mentions double-clicking. Delete dialogs are titled "Delete note".

- **Settings says each thing once.** Backup & Restore and Encrypted Backup were in both General and Data; they are in Data, and General points there. The Tags switch was in both Editor and Features; it is in Features. The encrypted-backup card and Manage Forges' Done are no longer green, export and import buttons share one style, and "colour" is spelled one way.

- **Settings on iPhone:** switches are iPhone-sized and show at a glance whether they are on, the save-delay slider is finger-sized and read out by VoiceOver, unselected options are readable on dark themes, colour presets are rows rather than boxes inside a box, and the Synced Forge control is a switch. Sidebar is called Index, as the page is, About no longer lists keyboard shortcuts, focus mode shows none, and Layout drops a line of desktop copy. Deleting a Forge asks in the app (the system confirmation never appeared, so nothing happened), and Delete on the active Forge says to switch first.

- On iPhone the keyboard comes up with the password field when you lock, unlock or remove a lock, and a password dialog opened from the Index keeps its buttons above the keyboard; they were pushed below it and out of reach. A row you tapped in the Index no longer stays shaded afterwards.

- **The Index on iPhone: press and hold a note or folder for its menu**, as well as Options. Its footer keeps Today and New, since the rail beside it has Timeline, Graph, Settings and Trash and About has the version; it took half the screen in landscape, and it now steps aside while the keyboard is up so search results have the room. Options is easier to read, Open in new tab is gone from iPhone, where the Index covers the note and its tabs (an iPad keeps it while the Index sits beside the note), and pages keep a 16pt margin beside the rail on the left as they do on the right.

- Menus in the Index use sentence case like the rest of the app ("Lock note", "Export as plain text", "Move to folder…", "Rename folder"), a locked note shows "Locked" after its name so its title lines up with the others, and Move note has one Cancel instead of Cancel and Close, with "No folder" for the top level.

- **Search finds notes by the words in them.** The rail's Search (⌘P on the desktop) matched note titles and commands only; it now also lists notes whose text contains what you typed, under "In note text", with the matching line. Title matches still come first, so ⌘P and Enter open the same note as before, and the text matches arriving a moment later never move the highlight, so Enter opens what is highlighted. On iPhone the keyboard comes up as Search opens, and commands that need a keyboard or a desktop panel are not offered.

- **The Trash on iPhone is a page**, like Index and Agenda, instead of a small floating box. Each note has its own Restore and Delete, and both Delete and Empty trash ask first.

- **In the graph on iPhone and iPad, a tap names a note before opening it.** The first tap on a star shows its name and its neighbours'; a second tap opens it. A mouse click still opens it straight away.

- On iPhone, the Agenda's days and month arrows are full-size touch targets, the rail's buttons no longer announce desktop keyboard shortcuts to VoiceOver, the rail button last tapped no longer stays shaded as if its page were still open, only Settings is marked while Settings is open, and Search and the graph cover a pinned bar above the rail.

- **New on iPhone opens the note straight away, ready to be named.** The keyboard is up on its title: type a name and press return to start writing. Templates are one tap away under View templates in the empty note. Leave it without writing anything or naming it and it is discarded, as in Notes, rather than kept as an empty "Untitled"; the same goes for New note from the keyboard or the quick switcher on the desktop. Before, New asked for a title, then showed a page of templates, then left you on the Index with the note hidden behind it. The template page now fills the screen, and is called "Choose a template", since it fills the note you are in.

- **Renaming a note from its title tells you what is wrong as you type.** A name that cannot be used is explained under the title, and Enter keeps you there to fix it; leaving the field puts the note's name back. Enter on a good name renames the note and moves you into its text.

- On iPhone the editor footer no longer has a Menu of Index, Agenda and Settings, which are the rail's own buttons beside it. Its More menu drops Pin to the top bar (it is in the Index's Options), Copy URL to note and a second plain-text export, and "Export as plain text" is spelled the same in every menu.

- On iPhone, Settings and the template page cover a pinned bar completely; it used to show through above the rail.

- **iPhone in landscape:** the rail's Trash button sat below the bottom of the screen and now fits, and the rail scrolls while the keyboard is up. With the keyboard up, a pinned bar steps aside, searching the Index shows results rather than only the Forge name and the search field, and dialogs get the room the home indicator took. More in the note's Actions scrolls instead of hiding Duplicate note above the screen, and a tall dialog opened from the Index, such as Lock note, stays clear of a pinned bar and the home indicator. The Index search's Clear is a full-size touch target.

### Fixed

- The Timeline's previews showed Markdown as typed: backslashes before brackets, table pipes and `---` rules, list and task markers. They show the words only, a daily note is named by its date ("5 September") as its own header is, and the Timeline closes with × like the other pages.

- Clicking a `#tag` in a note filtered the Index but left it closed, so nothing seemed to happen. The Index now opens showing the notes with that tag. On iPhone a tap on a tag only placed the cursor; it now does the same.

- Following a link to a locked note opens the Index to ask for its password; Cancel left you on the Index. It now returns you to the note you were reading, and on iPhone the link no longer keeps an outline afterwards.

- A wrong password said how many attempts were left twice, once as "4 attempts remaining." and again below it. It says it once.

- **Sorting notes by Modified or Created did nothing**: the Index stayed in A–Z order. Both now sort as named, a note moves up under Modified (Newest) as soon as it saves, and a save keeps a note's creation time on the Mac, iPhone and Windows (on Linux, Created reads as the last save). With either one chosen, the sort control in the Notes header switches to Z–A, as its label says.

- Sorting notes by name put "Untitled (2)" before "Untitled" and "Untitled (10)" before "Untitled (9)": names were compared with their `.md` extension, and numbers as text.

- Restore and Delete in the preview of a note in the rail's Trash did nothing: the press closed the Trash, and the preview with it, before the button could act.

- Search results in the Index marked the matching words in the browser's bright yellow, which glared on dark themes. They use the theme's highlight colour, as highlights in notes do.

- **Notes Moldavite named itself could not be renamed.** A new note is called "Untitled (2)" when "Untitled" exists, and a copy "(copy)", but renaming accepted only letters, numbers, spaces and hyphens, so editing either name showed an error. A title can now hold anything a file name can on every system, apart from `[` and `]`, which would break a `[[link]]` to it: brackets, apostrophes, commas, accents and other scripts are all fine. Agents over MCP, templates, the web clipper and the Obsidian importer follow the same rule, so a clipped "[PDF] Report" is saved as "(PDF) Report", and a note that already has square brackets in its name still opens, saves, locks and goes to the Trash. Renaming one updates the links to it and leaves alone the links to a note whose name differs only in punctuation, such as "Plan copy" beside "Plan (copy)".

- **A locked note could not be moved to the Trash.** Deleting one from the Index or the editor failed with "Note does not exist". It now goes to the Trash still encrypted, shows there as locked, and comes back locked with the same password. Its lock is tied to its name, so it is not restored beside a note that has taken that name meanwhile; rename that note first. (#146)

- **A locked note inside a deleted folder could come back unable to unlock.** Its lock is tied to the folder it was locked in, but restoring the folder beside a newer folder of the same name renamed it, and restoring the note on its own put it at the top of Notes. A locked note now only ever comes back to the folder it was locked in: if that name is taken, by a folder or by a note with the same name locked or not, Moldavite says so and asks you to rename that one first.

- Switching to another app with ⌘Tab while renaming a note from its title renamed it to the half-typed name, and rewrote the links to it. Switching apps now leaves the name as you were typing it; the note is renamed when you press Enter or click elsewhere in Moldavite.

- Delete and Empty trash in the Trash, and Delete in a trashed note's preview, deleted for good at the first click. They now ask first, in the same words on the Mac and iPhone.

- In a narrow window, choosing an action from the footer's folded Actions menu left the menu open, under the message the action showed. Choosing anything in it now closes it.

- Clicking the title of an empty note put the cursor in the note's text instead of letting you rename it.

- On the Mac, a note from ⌘N, the welcome screen's New note or the quick switcher opened with nothing focused, so typing went nowhere. It now opens on its title, name selected, as on iPhone. Close on an empty note also took two clicks: the first only put away the template prompt.

- On the Mac, Esc in the Trash, the note colour picker or the Forge switcher also closed the open note. It now closes only the popup.

- Tasks in a note sat further apart than the items of a bulleted list. They are spaced the same.

- In Settings, the dialog changed height with each section, so the section list moved under the pointer between clicks, and Sort Notes By squeezed its seven choices into one row, breaking "Modified (Newest)" over four lines. The dialog keeps one height, and choices past four wrap onto a second row.

- **Opening a note could fail with an error about the note you were leaving, and keep failing on every click.** Moldavite rewrote the note you left every time, even when you had not touched it, and a failed save stopped the next note from opening. Now a note is saved on the way out only if you edited it, the next note always opens, and a save that fails is retried in the background. If it still fails, one message names the note and offers Retry or Save as a copy. Your text is kept until it is saved, and closing the window tries once more and stays open while it still cannot be saved.

- Opening a note and leaving it without editing no longer rewrites the file, so tables and other Markdown the editor cannot represent stay as you wrote them, and a sync tool no longer sees a change that ends in a conflict copy. An empty daily or weekly note is deleted only when you empty it yourself.

- On iPhone and iPad, edits are saved as soon as Moldavite goes to the background, so switching apps or locking the screen straight after typing no longer risks the last few words.

- Clicking several notes in quick succession opens the last one you clicked, not whichever finished loading last.

- Clicking a day in the calendar could silently do nothing when the note you were leaving could not be saved.

- A new daily note could open in two tabs at once, because its tab and the note list addressed it differently.

- Following a link to a daily note that did not exist yet, such as `[[2026-09-22]]`, created an ordinary note with that name instead of opening the daily note.

- Renaming or moving a folder left its open notes pointing at the old location, and moving a folder to the Trash left its notes open. Open notes now follow the folder, and the notes of a trashed folder close.

- **A note deleted or moved outside Moldavite could come back empty.** Its open tab was blanked and could later be saved as an empty file. A tab you had not edited now closes. One with edits keeps them and tells you the file is gone; leaving it saves your text back.

- A note that changed on disk to exactly what Moldavite last saved no longer shows "This note was updated on disk".

- Wiki links, the quick switcher, the graph, pinned notes, backlinks and the calendar could open a locked note as an empty page. They now ask for its password, as the sidebar does.

- The note list was loaded once for every panel that shows notes, and a failure showed "Failed to load notes" once for each. It now loads once.

- **Changing a note's color could erase the note.** If the note could not be read at that moment, for example an iCloud file not yet downloaded or a file that is not valid UTF-8, the color was written over an empty note. The color change now reports the problem and leaves the note untouched, and it can no longer land in the middle of an autosave.

- **A note that opened with a horizontal rule could lose text.** A rule, a line such as `Owner: Mauro` and another rule at the top of a note were read back as metadata and dropped from the note on the next save. Those notes also produced a conflict copy of themselves on the following save.

- Renaming a note updates the links in other notes without racing a save in progress on them.

- Search, backlinks and a Forge rescan no longer freeze the window while the search index or the backlinks catch up with a large Forge. Backlinks also stop rescanning the whole Forge on every request after a scan fails.

- A note in a folder that was not on this device yet failed to open with "Invalid note path". It now opens with Download like any other note still in iCloud.

- **Opening the iCloud Forge at launch no longer fails in a burst of errors.** Moldavite waits for iCloud before loading the Forge. If iCloud is not available, one message says so with Try again, and if iCloud becomes ready later the Forge opens by itself; before, the note list, today's note and the indexes stayed empty until a restart.

- The note list, tags and backlinks reloaded and re-read every note whenever iCloud reported anything, including upload progress, and each read of a note not on the device asked iCloud to download it, which could start a loop. They now update only when a note is added, removed, edited elsewhere or downloaded, and tags, backlinks, search and the graph skip notes that are still in iCloud.

- A new note, a note from a template or a note created from a link could take the name of a note that was still in iCloud.

- When iCloud keeps two versions of a note edited on two devices, the other version is now saved beside it as a `(conflict …)` copy, as Moldavite does for other edits made elsewhere. Locked notes are left for iCloud to resolve, since their encryption is tied to their name.

- A note whose iCloud status was unknown could not be opened even though it was on the device.

- **Images broke on every device but the one that added them.** A note stored each image as a full path on that machine, so the same Forge synced to another Mac or an iPhone showed broken pictures. Images are now saved as `images/<file>`, relative to the Forge, and older notes are read correctly and switched to the new form the next time you edit them.

- **An aliased wiki link, `[[Display|target]]`, lost its target the first time the note was edited.** It was saved as `[[Display]]`, which points at a different note. The target is now written back.

- **Deleting a note from the editor's More menu deleted it for good.** The Index moved the same note to the Trash, where it can be restored for 7 days. Both now move it to the Trash, with the same confirmation.

- **A locked note opened with its password could be typed into, and what you typed was never saved.** It now opens read only and says so: "View only · Remove the lock to edit". It no longer offers "Start writing…", templates, formatting, a colour or a new title, and its menus no longer offer to rename, duplicate, export or share it or save it as a template. ⌘T and ⌘K no longer put a template or a link into it, and a plugin cannot insert text into it.

- Choosing a note colour from the editor footer did nothing. The colour was sent to a path that does not exist and quietly put back; it now applies and is saved with the note.

- In a narrow window, where the footer folds its actions into one Actions menu, Rename, Note info, Save as template and the link and image dialogs opened inside that small menu and could not be used. They now open over the whole window, and the delete confirmation is no longer drawn beneath the menu.

- **Links lost their colour in bold or italic, and wiki links never looked like links.** A bold or italic link was drawn in the text colour, every `[[wiki link]]` matched the text around it, and the faint underline a link should carry at rest only appeared on hover. Links and wiki links now share the link colour and underline, and a link to a note that does not exist yet has a dashed underline.

- **Typing `[[Name]]` in full left it as plain text,** saved as `\[\[Name\]\]`, and the list of notes stayed open after the closing brackets. The link is made as you type the second `]`, and the list offers to create a note that does not exist yet.

- The lists of notes, tags and commands that open while you type were drawn in a dark rounded box with an arrow. They now look like the rest of Moldavite, and open above the cursor when there is more room there instead of running under the footer.

- The checkbox of a task that wraps onto a second line sat between the lines instead of beside the first.

- The Share, Format and More menus in the editor footer were set in the footer's monospaced face; they now use the same face as every other menu.

- The Insert Image dialog and a selected image used the green accent for the chosen tab, the picked file and the selection ring. They are drawn in ink, like the rest of the interface.

## [2.7.2] - 2026-09-20

### Changed

- The privacy policy now lists every network destination by host, both update connections, the browser clipper's local channel, and every place Moldavite keeps data outside your Forge.

- The user guide has a keyboard shortcut reference, and its calendar section no longer claims Google Calendar is unavailable on Windows and Linux.

### Fixed

- **iPhone and iPad onboarding no longer shifts as you move through it.** The step dots and the buttons sat at a different height on every page, because the sheet was centred and each step is a different length. They now hold their place, and only the step's own action is underlined.

- **Images did not load in a Forge kept outside the default folder, including the iCloud one.** The app could only serve images from `Documents/Moldavite`, so anyone who moved their Forges root, or turned on the synced Forge, saw every embedded image break. The active Forge's images folder is now granted at launch and on every Forge switch. Only that folder is granted, so notes stay unreachable to the app's image loader.

- **Clipper: a page with nothing to convert, or a tab that could not be read, showed an internal error or saved a note containing the word "undefined".** Both now say what happened in plain language.

- Clipper: text that looks like an HTML tag, such as `<section>` written out in an article, is kept as text instead of vanishing from the saved note.

- Clipper: the extension ships its icon, so the toolbar button is no longer a blank placeholder.

- **An external edit to an open note could be destroyed instead of preserved.** The sidebar, the timeline and an export re-read notes to do their own work, and those reads quietly became the save baseline. If a note was open with unsaved edits when something else wrote to it, Keep mine overwrote the other version without leaving the conflict copy it promises.

- Weekly notes contribute backlinks and tags in the sidebar again.

- A note created from a template with no note open is addressed correctly, so edits made to it on disk are picked up while it is open.

- The trash preview no longer flashes the previously previewed note while the next one loads.

- The slash menu, tag menu and wiki-link menu no longer briefly highlight a result from the previous search.

- **Nested task lists lost their nesting.** Sub-tasks were flattened into siblings every time a note was opened and saved.

- An image whose alt text contained a quote turned into plain text on the next load, and text written between angle brackets, such as `<Name>`, was dropped entirely.

- Closing a tab, pinning a tab and auto-lock now work when the browser refuses to write local storage. Auto-lock previously left a decrypted note open on screen.

- The quick switcher no longer lists recent notes from the Forge you switched away from.

- **Publishing to WordPress.com could hang forever.** A connection that opened and then stalled left the editor on "Publishing…" with no way out short of restarting. Every WordPress.com request now gives up after 30 seconds.

- **A new note could take a locked note's name.** A locked note exists on disk only as an encrypted file, so its name looked free to every check. Creating, moving, renaming, duplicating or creating a note from a template could put a second note at the same address, after which the locked note could not be unlocked at all. A wiki link to a locked note also showed as broken, and following it wrote a blank note over the locked one.

- **Restoring from the Trash could overwrite a newer note.** Deleting a note, writing a new one with the same name, then restoring replaced the new note with no warning. The restored copy now lands beside it, and a locked note is never restored next to its unencrypted twin.

- **Frontmatter that could not be parsed was deleted on the next save.** A tab-indented block or an unclosed list, both easy to write by hand, cost you the whole block permanently. It is now kept as part of the note.

- **A note that was just saved could be lost to a crash or power cut.** Saving made the note's contents durable but not the directory entry naming them.

- Search results no longer include hidden files that could not be opened.

### Security

- Links in a note that open in a new tab now carry `rel="noopener noreferrer"`, so the page they open cannot reach back and navigate Moldavite. Note bodies come from clipped pages, imported vaults, agents and plugins, so they are not trusted input.

- An encrypted backup no longer leaves the whole Forge in the clear in memory after it is written or read. Both buffers are wiped rather than left for the allocator to hand out again.

- Clipper: the extension now declares a content security policy that blocks it from making any network request, so "makes no network requests" is enforced rather than promised.

- Image sources are checked against the allowed URL schemes again. A `javascript:` source could previously survive sanitizing.

- A plugin manifest can no longer use an oversized name or description to push its real capabilities out of view in the permission sheet, and the plugin host now ignores malformed messages from a plugin worker instead of acting on them.

- The Google sign-in listener no longer lets another program on your machine make it buffer an endless request.

- A note addressed by its encrypted filename could be overwritten with unencrypted text.

- A clipped page can no longer use its title or address to write extra headings or its own metadata into the saved note.

- Updated rustls to 0.23.45 for RUSTSEC-2026-0285, a TLS 1.3 handshake flaw, and cleared 14 advisories in build and test dependencies. No shipped application code changed for the latter.

- Moldavite's search index and note metadata are no longer reachable through the app's own image loader.

- macOS 14 and later: added the calendar permission description Apple requires for full calendar access.

- A symlink placed in the daily or weekly folder could pull a file from outside the Forge into the backlinks index, exposing its name, title and a snippet.

- On Windows, a note-colour metadata file carrying an absolute path could make the one-time startup migration write outside the Forge.

- A lockout after repeated failed unlock attempts now runs its full length instead of being cleared by waiting.

## [2.7.1] - 2026-09-06

### Fixed

- Desktop Settings text now follows the S–XL font-size preference, with larger default labels and descriptions. (#130)
- The welcome screen's asteroid cursor now follows the pointer immediately; only its decorative dots trail behind. (#130)

## [2.7.0] - 2026-09-06

### Added

- **An rpm for Fedora.** Linux releases now ship `Moldavite-x.x.x-1.x86_64.rpm` next to the AppImage and the deb, installed with `sudo dnf install ./Moldavite-x.x.x-1.x86_64.rpm` and updated by installing the next one.

- **Start your synced Forge on Mac.** Turn on Use synced Forge in Settings → General to create a separate iCloud folder, write notes, or open it in Finder. Connect the same Forge on iPhone or iPad later using the same iCloud account. Your existing local Forges stay separate.

- A reusable Moldavite brand kit and branded iPhone, iPad and App Store icons.

- Adaptive iPad Index/editor columns and support for iOS Larger Text.

- Privacy-policy and support links in iOS Settings → About.

- A touch formatting row for the iOS editor, with a keyboard dismissal control and room above the software keyboard.

### Fixed

- **The Linux AppImage opened a blank white window on Fedora and Arch.** It carried Ubuntu's Wayland client library, and the newer Mesa on those distributions needs a symbol it lacks, so the WebKit web process aborted with "Could not create default EGL display: EGL_BAD_PARAMETER" before the first paint. The AppImage now leaves that library to the system, and every pull request launches the AppImage and the rpm on Fedora to prove they paint. (#130)

- An unpinned MCP client now reports that iCloud is unsupported when the synced Forge is active, instead of silently selecting the previous local Forge. Pin MCP clients to a local Forge with `--forge`.

- iOS native controls and status-bar contrast follow the app theme. Long dialog
  titles wrap, focused fields stay above the keyboard, and expanded sidebar
  sections no longer clip long lists at a fixed height.

- Locked notes and folders containing them must be unlocked before moving or renaming, preserving the path needed to decrypt them.

- Phone page headings and editor text share a tighter left inset aligned with the iPhone status-bar time; rail controls retain 44-point touch targets.

- iOS no longer exposes desktop software updates, plugin execution or installation, calendar connections, WordPress publishing, or PDF export. Agenda keeps its note calendar without the desktop event panel or its settings.

- iOS onboarding uses the device’s local Forge, introduces touch navigation, and stays visible above open pages. Desktop-only folder selection and AI feature pages stay out of the phone flow.

## [2.6.0] - 2026-09-04

### Added

- **Search index status in Settings → AI & Agents.** It shows how many notes are indexed and when the index was last rebuilt, with a Rebuild search index button for the rare case a Forge changed behind Moldavite's back.

### Changed

- **Search answers from an index instead of re-reading every note.** Each keystroke used to open every file in the Forge and scan it, which stayed under 20 ms for a thousand notes and grew with every note after that. Keyword search now asks a per-Forge SQLite full-text index kept in the app data folder, never inside the Forge, so a synced folder never carries it. Measured on an Apple Silicon Mac: 10,000 notes answer in about 2 ms instead of 222 ms, 50,000 in 11 ms instead of 1.3 s. Results rank by relevance with a title match counting double, and a word matches as you type its prefix. The index follows every save, rename, move, trash, lock and unlock, and an outside edit picked up by the Forge watcher; it is checked against the files on launch, on a Forge switch and once a day, and the old scan still answers whenever the index is missing, still building, or finds nothing. Locked notes are never in it, and it is deleted with its Forge. One behavior changes: several words now match a note that contains all of them anywhere, not only the exact phrase.

## [2.5.2] - 2026-09-04

### Fixed

- **An update you just installed no longer keeps advertising itself.** On Windows the installer takes over and closes Moldavite before the app can note that the update went through, so the new version started with the old "update available" state and pressing Update restarted the app again. A pending version the running app already has is now dropped at launch and before any install; a manual Check for updates was the only way out before.

## [2.5.1] - 2026-09-04

### Fixed

- **Picking another rail item closes Settings.** The icon rail stays clickable above the Settings sheet so its Settings button can stay lit, but Index, Search, Agenda, Graph, Timeline, Home and Trash ran underneath the sheet and left it open until Esc or the X. They now close Settings first, the way picking another tab would.

## [2.5.0] - 2026-09-04

### Added

- **Moldavite remembers its window.** Size and position come back on the next launch instead of the default 1200 by 800 in the middle of the screen.
- **Automatic update checks can be switched off.** Settings → About has a toggle, Check for updates automatically. With it off nothing is contacted on launch, every 24 hours or on focus; the manual check still works.
- **Linux builds, in beta.** An AppImage for any distribution and a deb for Debian and Ubuntu, built and updater-signed by the same release workflow as macOS and Windows, with a build check on every pull request. Nothing has been exercised on a Linux desktop by hand yet. Both need glibc 2.38 or newer (Ubuntu 24.04, Debian 13, Fedora 39 or later), the floor the local semantic-search runtime sets; the AppImage needs `libfuse2` where the distribution lacks it, and the deb has no in-app updater.

### Changed

- **Typing no longer redraws the rest of the window.** The Index, the pinned bar, backlinks, the calendar and several menus watched the whole note store, so every keystroke re-rendered all of them. They now subscribe only to the fields they show. A large Forge stays smooth while you write.
- **New note locks use a stronger key derivation.** Locking a note now derives the key with 64 MiB of Argon2id memory instead of 19, which makes an offline guess at a copied `.locked` file a good deal more expensive. Notes locked earlier open exactly as before and move to the new format the next time they are locked. Encrypted exports keep their existing format.
- **Smaller downloads.** The app binary is built with link-time optimisation and stripped symbols. Instrument Serif ships only its Latin subset, like the other two fonts. Four packages nothing imported are gone.
- **Search does half the work per query.** Each query lowercased every note twice, once to match and once more per matching line.

### Fixed

- **Plugins can reach the hosts they are allowed to.** A plugin's `net.fetch` ran from the page, where the app's own content security policy blocks any host it does not list, so the bundled Publish to WordPress plugin could never reach public-api.wordpress.com. Requests now leave from the Rust side, which enforces the same allow-list, redirect, header and size rules a second time. The unused `plugin://` scheme is gone with it.
- **Saving a note no longer stacks a second frontmatter block.** When a write carried complete Markdown, its own frontmatter and the block rebuilt from the file's existing keys, the save wrote both, so a note whose body already began with `---` grew a frontmatter block each time an agent or the Use disk version action saved it. The block is parsed out of the incoming content and merged once; keys the writer supplies win, keys only on disk are kept.
- **A note written from outside in the old HTML format is sanitised before it reaches the editor.** The Markdown path always was. The legacy HTML path taken when the Forge watcher reloads a note, or when you choose Use disk version, handed the file to the editor as it was on disk.
- **A wiki-link cannot probe paths outside the Forge.** Resolving `[[...]]` against the daily folder joined the link text straight into a path, so a link like `[[../../x]]` reported whether a file existed outside the Forge. The name is validated first now, as the standalone path already was.
- **Emptying the trash, deleting one item and the 7-day cleanup only ever delete inside `.trash/`.** Restore and preview already checked that; the three delete paths did not, so a damaged `.trash/metadata.json` could point them elsewhere.
- **Deleting a Forge refuses a symlink**, the way deleting a folder already did.
- **A wiki-link named after a Windows device, such as `[[NUL]]` or `[[COM1]]`, no longer creates a file Windows cannot open.**
- **Failing to delete a note from the editor now says so.** The dialog closed as if it had worked and the note stayed on disk.
- **Folder expansion and template preferences are kept per Forge.** They were shared across every Forge. The values you had carry over to the Forge that was open.
- **The plugin permission sheet traps focus and closes on Esc**, like every other dialog.
- **A missing Documents or config folder no longer crashes the app on its first note operation.** It falls back to the home folder and logs the problem.
- **Shortcut hints show Ctrl on Windows.** The icon rail tooltips, two Layout settings labels, the Appearance hint and the Index and Agenda overlay captions printed ⌘ on every platform.
- **Dependency advisories are patched on both sides.** JavaScript: markdown-it, linkify-it, DOMPurify, fflate, and TipTap 3.31 for a prototype-pollution advisory in `mergeAttributes`. Rust: bytes, h2, quick-xml, quinn-proto, rkyv, rustls-webpki, tar and time, all transitive. Pull requests now run `npm audit` and `cargo audit`, and the Rust crate is built and tested on macOS as well as Linux and Windows. The declared minimum Rust is 1.88, which the dependency set already required.

## [2.4.2] - 2026-08-25

### Fixed

- **Moving, renaming or trashing a note cannot leave its latest edit behind.** Those operations now wait for the note's pending save, carry its conflict history to the new path and hold anything typed while the file is moving until that path is ready. Tabs, colours, pins, recent notes, selection, manual sidebar order and WordPress publishing all follow the same note instead of staying attached to its old address. Moldavite also waits for that work before closing, and moving a note no longer reports its own filesystem change as an outside edit.
- **Web and email links open where they belong.** Clicking an `http`, `https` or `mailto` link in the editor now hands it to the system browser or mail app, including a middle-click. Links to other Moldavite notes still open inside Moldavite.
- **Drag feedback no longer promises a move the app will refuse.** Notes and folders show a restrained source state and a precise valid target, then mark only a successful drop. Daily, weekly, locked, same-folder, self and nested-folder drops are rejected before the target lights up, while locked notes can still be reordered where that is allowed.
- **Restoring a trashed note restores its identity as well as its file.** An open note disappears immediately when it enters trash and returns if the operation fails. A restored weekly note goes back to Weekly rather than Notes; its colour and WordPress post mapping return too, so publishing it again updates the same post. Expired and permanently deleted trash entries now discard those archived mappings instead of leaving them behind.

## [2.4.1] - 2026-08-25

### Fixed

- **Long note names stop before the sidebar's Options control.** Narrowing the Index could let a note title continue underneath Options instead of ending in an ellipsis, leaving both labels printed over each other. The complete title is still available to assistive technology; only its visual width is shortened.
- **Sidebar Options menus stay inside the window and close when the Index scrolls.** Opening a note's long action menu low in a small window cut off its lower choices, and scrolling the Index left the menu fixed over unrelated content. Note and folder menus now flip or shift away from window edges, gain their own scrollbar when the window is shorter than their contents, and close when the surrounding page scrolls.

## [2.4.0] - 2026-08-19

### Added

- **Arrange the sidebar by hand.** A third sort mode, Manual, next to A–Z and Z–A: drag a note onto another to drop it into that place, and the arrangement sticks. Drop on the upper half of a row to land above it, the lower half to land below — so the end of a list is reachable too. It works in the Notes list and inside folders. Folders reorder the same way, using the top and bottom of a folder row; the middle of the row still means “put this inside”, so nesting a folder is exactly the gesture it always was. Daily notes are left out on purpose — they are ordered by date and nothing else. Your arrangement is remembered per Forge; a note created afterwards joins the end of its list rather than pushing anything around. Pick it from the sort control in the Notes header, which now cycles A–Z → Z–A → Manual, or from Settings → Sidebar.

### Changed

- **The Timeline loads in pages.** It used to render every note in the Forge and read every one of their files for a preview line before it painted — hundreds of round trips to fill a screen that holds a dozen rows. It now shows 50 and reads only those, with a Show more at the foot of the feed that counts what is left. Pages already read are kept, so going further never re-reads what you have seen.

### Fixed

- **Reordering a note at the top level of the sidebar did nothing.** The drop was checked against the note's folder, and the two sides of that check disagreed on how to spell "no folder" — the backend sends `null`, parsing a dragged note's path gives `undefined`. Every root-level drop bailed out at the last moment, after the insert line had already shown where it would land. Notes inside a folder were unaffected, which is what hid it.
- **Dragging a note and dropping it where it already was duplicated it and deleted the original.** Dropping a top-level note back onto the Notes list — or choosing its own folder in Move to Folder… — treated the note as a naming conflict with itself, so `pw` was renamed to `pw (2)` on top of itself and the original address was gone. A note is now left alone when it is already where you dropped it; a genuine name clash in a different folder still gets the numbered suffix it always did.
- **The note and folder options menus stretched most of the way across the window.** A menu opened beside a 360-pixel sidebar painted itself around a thousand pixels wide, over the note you were reading. The app renders in WebKit, which sizes that kind of floating panel to the space available rather than to the labels inside it; every browser check said it was fine.
- **The editor's bottom bar printed on top of itself in a narrow window.** Index · Agenda · Settings sit centred over the editor and could not move aside, so as the window narrowed the note actions ran straight through them. The actions now fold into a single Actions menu once the editor gets tight, and the three links fold into a Menu of their own below that — the same shape, so both read as one control. Adding another action later means adding it once; it appears in whichever of the two the window is currently wide enough for. Both thresholds follow the editor's own width, not the window's, so opening or resizing the sidebar and the right panel changes them too. The links also sit on the footer's own line now, rather than a few pixels above it.
- **A window too narrow for its pinned columns squeezed the editor down to one word per line.** With the Index and Agenda both pinned there was nothing left to write in. They now fold away when the window can no longer hold them and a usable editor at once, and come back — exactly the ones that were showing — when it can again. The icon rail appears while they are folded even if it is switched off, since it is the only way back to them. Nothing in Settings changes: they are still pinned, just not on screen.

## [2.3.0] - 2026-08-17

### Added

- **Clip any web page into a note.** A browser extension turns the page you are reading into Markdown in the Forge you pick: headings, lists, quotes, code and tables survive, links are kept and rewritten to absolute addresses so they still work from a note, images and styling are dropped. Clippings land in `notes/Clippings/` with the source URL and date in frontmatter, and clipping the same page twice never overwrites the first one. Because the browser starts Moldavite's binary on demand, it works whether or not the app is open. Install it from Settings → Plugins → Browser clipper, which shows the steps before sending you anywhere. Two things worth knowing up front, neither of them a defect in Moldavite: the extension is distributed from the repository rather than the browser stores, so Chrome needs Developer mode and Load unpacked, and Firefox — which installs only signed add-ons — takes a file signed by Mozilla that is still not listed in their store. Nothing reaches your notes until you press Connect browser, and the channel is write-only: it can create a clipping and name your Forges, and cannot read a note.

## [2.2.8] - 2026-08-17

### Added

- **Esc closes the note you are reading.** Press it with a note open and you land back on the wordmark screen — or on the next tab, if you had several open. It gives way to anything else that wants the key first: a dialog, the Index or Agenda, a slash menu, a sidebar selection waiting to be cleared, or a text field you are typing in. It appears in the shortcut list under ⌘/ with everything else.

### Fixed

- **The Obsidian import window had no background of its own.** The Settings page behind it showed straight through, so the vault counts, the Forge name field and the buttons all landed on top of unrelated text. One blanket rule that flattens backgrounds inside Settings had been outranking every exception written for it, which also left the monogram on the About tab invisible and killed the hover highlight on rows and tabs. Those are back too.
- **Info tooltips in Settings were unreadable.** The little (i) popovers drew their text with no background at all, over whatever happened to sit underneath. They now use the same solid surface as the rest of the app's floating panels.
- **Browsing community plugins always failed with a connection error.** The address the plugin directory is served from was missing from the app's own security policy, so the request was blocked before it ever left Moldavite — and then reported as if the network were at fault.
- **The install buttons for the two bundled plugins stayed on screen after installing them.** Pressing one again could only produce an error, because a bundled install refuses to overwrite what is already there. Each button now disappears once its plugin is installed, and comes back if you uninstall it.
- **Sidebar settings showed an empty "Layout" heading.** Both width sliders only apply to a pinned column, so with the Index and Agenda as overlays the group had nothing in it. It now appears only when there is something to adjust.

## [2.2.7] - 2026-08-16

### Fixed

- **The plugin guide on the website described permissions the app no longer grants.** It told plugin authors that showing a prompt and adding commands need no permission, which stopped being true in 2.2.0 — a plugin that declared nothing could put a password prompt on screen under Moldavite's own chrome. Anyone writing a plugin against the published guide would have built against a model the app refuses. The permission table now matches the app.
- **The release runbook contradicted itself** about how the Homebrew tap authenticates, in the recovery steps someone reads when a release has already gone wrong.

### Changed

- Documentation across the README, the project status, the user guide and the release runbook now describes what the app actually does after the last seven releases: publishing to WordPress.com, pinned notes, renaming a note from its title, and the changed release pipeline.

## [2.2.6] - 2026-08-16

### Changed

- **Selecting an image draws a ring around it instead of covering it.** Clicking an image used to paint a solid block of colour over the whole picture, hiding the thing you had just clicked on. It now gets a thin ring, with the alignment and delete controls above it as before.
- **Images start at a readable size.** A picture used to be inserted at its natural size, so a phone screenshot arrived thousands of pixels wide and pushed the note's text out of the way. New images are drawn at a sensible width and can still be dragged to any size. Nothing is written to the note by this, so images already in your notes are untouched.

## [2.2.5] - 2026-08-16

### Fixed

- **The Forge switcher's arrow sat on top of the Index overlay's close button.** The arrow was pinned to the far right of a full-width control, and in the overlay "far right" is the whole window. It now sits beside the Forge name, where it cannot collide with anything at any width — and where it reads as what it is: press the Forge name to switch Forge.

## [2.2.4] - 2026-08-16

### Fixed

- **The Index overlay's keyboard hint overlapped the Forge name.** The previous release moved it out of the close button's way and into the sidebar's own header instead, so it sat on top of the Forge name as unreadable text over text. The hint and the close button are now a single row that keeps its spacing whatever either says, rather than two things positioned independently and hoping they miss each other.

## [2.2.3] - 2026-08-16

### Fixed

- **Inserting an image with `/image` embedded it in the note instead of saving it.** The slash command read the file and pasted it into the document as a base64 data URL, so it never reached the Forge's `images/` folder — a photo could add megabytes to a note's Markdown. It now opens the Insert Image dialog, which has always done it properly, so there is one way to insert an image rather than two that disagree.
- **Images may not have displayed at all.** Being straight about this one: the images were being saved correctly, and the fault was in showing them. A permission that governs which files the app may display was narrowed in 2.2.0 and has been widened again. That narrowing could not be proven to cause it, but it was the only thing near it and the previous setting worked. If images still do not appear, this was not the cause and the search continues.

### Changed

- **The app can no longer display your notes' own files through its image channel.** Widening that permission back would also have let anything running inside the app read note files and encrypted locked notes through it. Images are served; note files, locked notes, the trash and installed plugin code are refused.

## [2.2.2] - 2026-08-16

### Fixed

- **The editor's footer controls overlapped each other in compact mode.** COLOUR, WORDPRESS, SHARE, FORMAT and MORE were drawn on top of one another, unreadable. Compact mode gives toolbar buttons a fixed 24px width for icon buttons, and the footer's buttons — which are their labels, with no icon to fall back on — were not overriding it. The previous attempt relied on a rule that Chrome respects and Safari does not, so it tested clean everywhere except the app, which is built on Safari's engine.

## [2.2.1] - 2026-08-16

### Fixed

- **The editor's footer controls disappeared whenever a note was pinned.** The pinned bar sat inside the editor column, above an editor that fills its height, so the column overflowed and pushed its own footer out of view. Colour, WordPress, Share, Format and More were all gone until you unpinned.
- **Long note names ran underneath the Options button in the index** instead of ending in an ellipsis before it.
- **The Index overlay's keyboard hint sat almost on top of its close button**, so on a narrower window the two read as one crowded object. It moves to the left, matching the Agenda overlay it had always disagreed with.
- **The footer controls sat too close together.** The labels are uppercase and letterspaced, so the gap between two controls was narrower than the gap inside a single word and the row scanned as one continuous run of text.

### Changed

- **Pinned notes behave like browser tabs.** The bar spans the whole app rather than only the editor, so a pinned note is one click away wherever you are. Four stay on the bar and the rest collapse behind a count — twelve pins used to wrap onto three lines and push the app down, which is the opposite of what the bar is for. Drag a pin to reorder it, or hold alt and press left or right when one is focused.
- **A note can be renamed from its own title.** Click the title and type. Enter saves, Escape abandons the edit, an empty name is refused, and a rename that fails puts the old name back so the page never shows a name the file does not have. Renaming from the menus still works. Daily and weekly notes stay read-only, because they are named by date.
- **Today is legible on the calendar at a glance.** It was a one-pixel rule under a number, in a grid of numbers, next to the two-pixel rule that marks your selection. It now carries the accent colour as well.
- **The marks under each date say what is on that day.** They used to count events, so a day with six back-to-back meetings and a day with one long meeting looked equally busy while telling you nothing about either. Each mark now stands for a kind of thing — open to-dos, events, a note — and a legend under the grid names the colours.

## [2.2.0] - 2026-08-16

### Fixed

- **Eight ways Moldavite could lose your writing.** An external change to a file could erase text typed while that file was being read. A failed save was reported as a success, so switching Forge afterwards reloaded over work that had never reached disk. Changing the Forges root left the editor writing into the wrong Forge. Installing an update relaunched without waiting for pending saves. Two saves of the same note could finish out of order and corrupt the record used to detect outside edits. A background scan quietly disabled that same protection. Deleting a note could race its own save and bring the file back. And opening a list that mixed tasks with plain items reordered them — every task above every plain line — which the next save then wrote to disk as your note.
- **⌘N and ⌘⇧L did nothing.** Both were wired to empty functions, so the keypress was consumed and discarded. The welcome screen advertises ⌘N under the wordmark, which is where it was most obvious, but it was dead everywhere.
- **The Format menu ran off the right of the window**, hiding its keyboard shortcuts. It was the only footer menu anchored to its own centre.
- **Footer labels could render as fragments** — COLOUR as "OLOU", WORDPRESS as "DPR" — when the row was short of space.
- **A brief calendar hiccup could unhide every calendar you had hidden.** When listing calendars failed, the failure was swallowed and your selection was pruned against the incomplete list — leaving it empty, which means "show everything".
- **Calendar events were sorted by comparing timestamps as text.** Apple reports times in UTC and Google in each calendar's own offset, so an event at 09:00+03:00 sorted after one at 07:00Z despite starting two hours earlier. Events crossing midnight appeared only on the day they started, and multi-day events never showed under Today.
- **The day grid assumed every day has 24 hours.** On the two days a year that is untrue, an hour-long event shrank to nothing and two events an hour apart drew on top of each other.
- **Every dialog could be tabbed out of.** Thirteen overlays had no focus trapping and no dialog role — and because the welcome screen restores your mouse pointer by looking for that role, the pointer stayed invisible over them. Escape inside a confirmation also closed Settings behind it.
- **Renaming a tag rewrote it inside code samples and link addresses**, silently corrupting notes that mentioned the tag in either.

### Changed

- **Notes can be pinned to a bar above the editor.** Pin from the note's More menu or by right-clicking it in the index. The bar appears only while something is pinned. Opening a pinned note returns you to the tab you already had it in rather than opening a second copy.
- **Publishing to WordPress.com is safer about which post it updates.** Renaming a published note used to strand its post, and a new note taking the freed name inherited it — so publishing that new note could overwrite the old note's post, including one already live. Sites now show their address as well as their name, because "Site Title" is the WordPress.com default and repeats across an account. Publishing twice in quick succession no longer leaves two drafts.
- **Moldavite no longer follows a symlink out of your Forge.** A Forge is often synced through iCloud, Dropbox or git, so a file that is secretly a link to somewhere else can arrive without you doing anything. Reading, writing, deleting, locking and exporting all now refuse to act outside the vault. Locking a note is also transactional — it could previously leave both the encrypted file and the plaintext on disk — and a locked note is now cryptographically tied to its own identity, so two notes locked with the same password can no longer be swapped for one another. Replacing a vault from a backup verifies the archive before deleting anything.
- **Plugins must now declare what they put in front of you.** Showing a prompt requires the `ui` permission and adding commands requires `commands`; both were free before. Prompts can contain password fields and commands sit in the palette looking exactly like built-in ones, so a plugin that declared nothing could ask for a vault password in a window you had no reason to doubt. Plugin code is also read and approved in a single step now, closing a window in which the file could change between the version you consented to and the version that ran. Installed plugins will ask for consent once more, because their permissions genuinely changed.

## [2.1.1] - 2026-08-15

### Changed

- **Connecting WordPress.com now covers every site on your account, so the site picker can switch between them.** The first release asked only for posts and media, which sounds careful but returns a token valid for one site — the picker had nothing to pick, and changing blogs meant disconnecting. Account-wide access is the only WordPress.com scope that spans sites. So the consent screen now lists nine permissions instead of two; Moldavite still calls only the posts and media endpoints. If you connected before this release, disconnect and connect again to see all your sites.

### Fixed

- **A WordPress.com sign-in arriving while the app was still starting could crash it.** macOS launches Moldavite to deliver the callback, so on a cold start it can arrive before setup finishes. Looking for the pending sign-in at that moment took the process down instead of finding nothing. The callback is now declined, as any unsolicited one is.
- **Removed 120 lines of unused constants.** `src/lib/constants.ts` was early scaffolding: 69 of its 70 exports had no callers. The one that did now lives beside the store that uses it.

## [2.1.0] - 2026-08-15

### Added

- **Publish a note to WordPress.com by signing in, not by minting a password.** A WordPress button appears in the editor footer. Connect once in your browser, pick a site, and publish — the first run creates a draft and later runs update it rather than scattering new ones. Publishing until now meant opening wp-admin, creating an Application Password and pasting it back, which also could not work at all for WordPress.com Simple sites. That path remains available as a plugin for self-hosted sites, which have no WordPress.com account to sign in with. Sites you can only read are left out of the picker: they look like a choice and fail on use.

### Fixed

- **Links inside a note are visible without hovering them.** A link in a paragraph was the same colour as the text around it and only drew its underline when the pointer arrived, so there was nothing to tell you it was there. Links now carry the hue each theme already defined for them, and keep a quiet underline at rest that comes up on hover. Colour alone was not enough — in several themes the link hue sits very close to the body text, so anyone who cannot separate those two would still have had no signal.
- **The editor footer no longer clips its own labels.** The row's line height was set to exactly the font size, leaving the tops of letters outside the line box.

## [2.0.2] - 2026-08-15

### Fixed

- **The graph's heading was cut in half by the icon rail.** The graph opened as a full-window surface starting at the very left edge, underneath the rail, so its title rendered as ".ph" instead of "Graph". It now begins where the rail ends — and reclaims that space when the rail is switched off or hidden by focus mode. Leaving the rail uncovered also keeps it clickable, which is how you get out of the graph.
- **The Windows installer showed a stock icon.** Downloading the setup `.exe` gave you a generic globe rather than Moldavite's mark. The installed app's icon was always correct; this is the installer's own.

## [2.0.1] - 2026-08-15

### Fixed

- **The pointer went missing over the release notes.** On the welcome screen the asteroid stands in for your cursor, and the real one is hidden to make room for it. Anything opening above that screen — the What's New notes, a confirmation, Settings — left the cursor hidden while the asteroid was the wrong thing to be pointing at a dialog with. The real pointer now comes back whenever a dialog is open, and the asteroid steps aside until it closes.

## [2.0.0] - 2026-08-15

Moldavite has been redesigned. Not restyled — rebuilt around one idea: your
writing is the only ink on the page, and everything else has to earn its place
beside it.

### Changed

- **The app is cream and ink now.** Two colours do nearly all the work: a warm cream ground and near-black type, with a single moss green held back for one thing at a time. Borders are hairlines, elevation is a rule rather than a shadow, and nothing has a corner radius. The type is Geist Mono for anything structural — headings, labels, dates, counts — and Geist for prose. Dark mode is the same two colours inverted, so it reads as the same app after dark rather than a different one. If you had chosen a theme, Moldavite keeps it; only new installs open in cream by default.
- **The note is the app now, and navigation is summoned rather than parked.** The Index and the Agenda are no longer columns permanently taking up room beside your writing. Press `⌘\` or `⌘⌥\` and the one you want arrives over the whole window; press it again and it goes. If you preferred the columns, Settings → Layout pins them back exactly as before. Everyone upgrading starts with both summoned, so the two halves of the frame behave the same way rather than one being parked and the other hidden.
- **The icon is the monogram.** A cream M on an ink tile, replacing the faceted green stone. It is drawn as outlines rather than set in a typeface, so it renders identically everywhere and depends on no font being installed.
- **The website is a different thing entirely.** The landing page is the wordmark under a drifting field of stars, with the constellations your eye can actually find in it, and a small asteroid that follows your cursor. The screenshots and the autoplaying videos are gone. In their place, at /demo.html, is a real editor: write a note in your browser, download it, drop the file into your Forge, and open it in Moldavite. There is no import step because there never needed to be one.

### Added

- **The graph is a star map, and it finally lets you roam.** Notes are stars whose size and brightness follow how many links they carry, and links are the hairlines drawn between them — the same night sky the welcome screen already shows. Opening it now plays that sky into focus: the field starts scattered and unwinds inward over about a second, centre first, with the links fading in once the stars have landed. The view no longer fights you. Panning is free in every direction, so you can scroll away from the graph entirely, and it no longer snaps back to centre every time you hover a note or change theme — it is framed once when you first open it and then left alone, remembering where you left it for the rest of the session. Fit view is still there when you want to start over, and double-clicking empty sky does the same thing. The note you have open is marked with a thin ring, hovering a star dims everything except its immediate neighbours, and `prefers-reduced-motion` skips the entrance entirely.
- **The welcome screen has an optional asteroid cursor.** A small tumbling fragment trails fine-pointer movement through the night sky, grows slightly over links and controls, and leaves one quiet impact ring when you click. Settings → Layout can turn it off, and reduced-motion or touch/coarse-pointer devices always keep the native cursor.
- **Agents now ask before replacing unsaved edits in an open note.** When Claude Code or another MCP client changes the note you are editing, Moldavite names the agent when the client reports its name and preserves whichever version you do not choose as a conflict copy. Notes without unsaved edits still update immediately and only show a small notification.
- **The calendar says what it is doing on Windows.** Apple Calendar is macOS-only and Windows builds ship without Google credentials, so the calendar there had nothing you could connect and a Settings page that led nowhere. The month grid still works — dates, today, and your daily-note markers never needed a calendar account — and the places events would appear now say so plainly instead of implying you had configured something wrong.
- **An update tells you it has arrived.** A quiet marker appears when a new version is ready, and the release notes you are reading now open in a window that fits the app rather than a wall of text.

### Fixed

- **Switching Forge stopped Moldavite noticing file changes at all.** Changing Forge shut down the watcher and started a replacement, but the replacement was discarded the instant it was created, leaving nothing watching until you restarted the app. Everything that arrives from outside went quiet: an edit from another editor, a sync client, or a note written by Claude Code through MCP. Both halves of that are fixed, with tests holding the swap in place.
- **"Change Forge Directory" could delete notes.** It offered to move your Forge and instead copied only the loose files from three of its folders — never `weekly/`, never images, never anything inside a subfolder — deleted the originals, and then recorded the move somewhere Moldavite no longer reads, so the app reopened the same Forge with those notes missing. The button is gone. The Forge location control now points Moldavite at a different folder without touching a single file, and says so.
- **Windows had another app's icon.** `icon.ico` was placeholder clipart — a blue letter N with a book and a fountain pen — and it survived every icon update because macOS never opens that file. Every icon now comes from one source, so this cannot happen again quietly.
- **The Index and Agenda overlays now open reliably.** Invalid note, folder, or trash responses can no longer poison the shared sidebar state and crash either overlay, and opening no longer depends on an animation frame that may be delayed in a backgrounded window.
- **The graph no longer traps you, and every navigation button now closes what it opened.** Index, Agenda, Graph, Timeline and Search each tracked their own open state, so opening the graph and then picking anything else left the graph on top of it, and the buttons disagreed about what a second click meant: Agenda closed, Search re-opened. Exactly one of the five is open at a time now. Clicking the button for the one you are looking at closes it, opening another switches to it, Escape closes whichever is up, and ⌘\, ⌘⌥\, ⌘⇧G and ⌘P behave the same way as the buttons — including while the Timeline has the window. The monogram at the top of the rail is now Home: it saves the pending edit, dismisses the active navigation surface, and returns to the welcome screen without closing any tabs.
- **Sidebar browsing no longer leaves hidden tabs piling up.** Returning to a pinned note and then opening another note now reuses the existing preview tab instead of creating another one. When multiple tabs are intentionally open, the tab bar exposes close controls for every tab plus Close others and Close all.
- **Calendar events show their duration at a glance again.** Timed and all-day events now use a full-height source-colour bar, a faint source tint, and clear start and end hairlines instead of collapsing visually into unfilled rows.
- **Settings now belongs to the same app as the editor.** Its modal, tabs, groups, segmented choices, inputs, toggles, preset swatches, and nested dialogs now use the cream-and-ink hairline system instead of green fills, rounded cards, and shadows.
- **Changing a setting no longer scrolls the note you are reading back to the top.** Toggling anything the editor is built from, such as tags, rebuilt the editor and Moldavite treated that as opening a different note. Your place is now kept for anything that is not actually a switch to another note.
- **A wider note.** The editor column was fixed at a width that looked starved on a large window. It is now yours to set in Settings → Appearance, defaults to wide, and always keeps its margins on a narrow one.

### Removed

- **Three settings that did nothing.** Slash commands, wiki links, and the quick switcher each had a switch in Settings that no code ever read — the features were always on regardless. The switches are gone; the features are not.

## [1.9.0] - 2026-08-14

### Added

- **Windows support is in beta.** It shipped as experimental in December 2025 and was never promoted, because nothing verified it: no job compiled Moldavite for Windows until a release had already been tagged. Every change now runs the full Rust test suite and a linter with warnings denied on Windows before it can merge, and the round of fixes below came out of turning that on. It is beta rather than supported for one honest reason: those checks prove the code compiles and passes its tests on Windows, and nobody has yet sat in front of the app running there. Installers are also unsigned, so Windows may warn you once when you run one.
- **Pasted Markdown keeps its formatting.** Pasting recognizable raw Markdown into the editor now inserts formatted note content through Moldavite's existing conversion pipeline, while ordinary text, rich text, and image paste keep their existing behavior.
- **Install with Homebrew.** `brew install --cask mauropereiira/moldavite/moldavite` fetches the signed, notarized DMG for your architecture and verifies its checksum. It also links the app binary onto your `PATH`, so connecting an AI tool is now `claude mcp add moldavite -- moldavite --mcp` instead of the full bundle path. The cask is marked as self-updating, so Homebrew stays out of the way of Moldavite's own updater.

### Fixed

- **Copied note URLs now open their note.** Note links were accepted by the clipboard but ignored when Moldavite received them. They now open root notes, foldered notes, daily notes, and weekly notes in the existing editor tab flow, while missing or locked notes produce a visible error.
- **Tag, wiki-link, and slash-command suggestions no longer get stuck after the editor loses focus.** Once a suggestion menu had opened, clicking elsewhere or switching notes could leave it floating above the app, and Escape only hid it without closing its editor state. Suggestion menus now close completely on blur or Escape, while mouse selection keeps the editor focused until the chosen item is inserted.
- **Inter and Merriweather now work as editor fonts.** Both typefaces were blocked and silently fell back to the default. They now ship with the app, so both work offline and neither fetches anything from a third party.
- **Keyboard shortcut labels now match your operating system.** Moldavite keeps the familiar Command, Option, Control, and Shift notation on macOS, while Windows and Linux now show Ctrl, Alt, and Shift shortcuts joined with plus signs.
- **Notes inside folders can be renamed.** Moldavite validated their folder-relative addresses as bare filenames, so every rename stopped at "Invalid filename" as soon as the note lived below `notes/`. Foldered notes now keep their relative path during the rename, and inbound `[[wiki links]]` follow the new note name.
- **An external edit can no longer disappear just after Moldavite saves the same note.** The watcher used a fixed half-second silence period after each app write, so an editor, sync client, or agent writing during what remained of that period could have its real change mistaken for Moldavite's own echo. The watcher now suppresses an event only when the file body still matches the content Moldavite wrote.
- **Forge folders now open in Windows Explorer.** The Settings button did nothing on Windows and used a Finder label. It now opens Explorer safely, uses the platform's label, and surfaces unsupported-platform errors.
- **Forges can now live on safe Windows drives and network shares.** A macOS-only policy rejected secondary drives, mapped drives, and UNC shares while leaving system folders unprotected. Windows now accepts those locations, blocks its environment-defined Windows and Program Files directories, and removes `\\?\` from displayed paths.
- **Windows could silently discard a note or make a folder's contents vanish.** Reserved device names such as `NUL.md`, Windows-illegal folder characters, trailing dots, and drive-letter relative paths were accepted. New names are now portable on every platform, while notes and folders already carrying a macOS-only name remain usable. Obsidian imports now call reserved note and attachment stems `Untitled` or `Attachment` instead of attempting to create a Windows device file. Exports also avoid Windows system, Program Files, and Startup directories, and bulk export uses the platform's path separator.
- **Saves are more resilient when another app briefly holds a file on Windows.** Sync clients, antivirus scanners, and other editors can briefly prevent Windows from replacing a note, which could make an autosave fail. Moldavite now retries these temporary blocks for a short, bounded period and leaves the previous file untouched if the block does not clear.
- **Agents had no way to notice that a note changed between reading and writing it.** The MCP read tool returned no version hash, so a second agent or the open app could update the same note and then have its work silently replaced by an older agent's write. Reads now return a content hash that an agent can send back with its next write. If the note body has changed by then, Moldavite preserves that disk version as a sibling conflict copy before saving the agent's version. Existing integrations can omit the hash and keep their previous behavior.
- **New Forges appear while the Forge switcher is open.** A Forge created outside Moldavite, whether by an agent, the Obsidian importer, or anything else writing to your Forges folder, only joined the list the next time you opened it. The list now refreshes when Moldavite sees the new Forge on disk.
- **The app could abort while building a note's backlinks.** The snippet shown under a backlink was cut out using byte positions, so a note containing an accented letter, an arrow, an emoji, or any other multi-byte character within about fifty characters of a `[[wiki link]]` would kill the process outright with no error and no warning. Vaults written in plain ASCII never saw it. The context window now snaps to character boundaries.
- **Plugins load on Windows.** Moldavite always asked for plugin files using the macOS and Linux form of its internal address, which Windows does not serve, so every enabled plugin failed before it could start. Plugin file addresses now follow the platform form Tauri provides.
- **Plugin install links reuse the open app on Windows.** Following a `moldavite://` link used to start another copy of Moldavite while the window already in use never received the request. Windows now passes the link to the running app and closes the second launch before it sets anything else up.
- **Malformed trash metadata no longer breaks trash operations on Windows.** A persisted record containing an absolute Windows path left backslashes and a drive-letter colon in Moldavite's internal trash filename, which NTFS rejects before the app can validate the restore destination. Trash storage names are now made NTFS-safe, while existing valid trashed items keep their filenames.

## [1.8.1] - 2026-08-08

### Fixed

- **The "update available" dot sits on the Settings gear and is always red.** It used to float in the corner of the whole Settings button, far from the icon it was flagging, and it took its colour from the active theme's accent, so in some themes the alert dot was the same green, purple, or blue as everything else. It now hangs off the gear like a notification badge and stays alert red in every theme.

## [1.8.0] - 2026-08-07

### Added

- **Google Calendar, alongside Apple Calendar.** Connect a Google account in Settings → Calendar and its events appear in the timeline next to your notes. Access is read-only and asks for the narrowest scope Google offers; Moldavite never creates or changes an event. Consent happens in your browser and the token is kept in your system keychain, never in a note or a settings file, and **Disconnect** removes it.
- **Pick exactly which calendars you see.** The single calendar dropdown is now a checkbox list covering every connected account, with a refresh interval you control. If one account fails, the timeline still shows the other and says what went wrong instead of going blank.
- **The calendar works beyond macOS.** Google Calendar brings the timeline and calendar settings to Windows and Linux, which previously had no calendar at all.
- **A privacy policy on the website**, listing every network connection the app can make.

### Fixed

- **Folder and note counts come back after you hover a row.** Hovering a sidebar row once left its `⋯` options button stuck on screen, and since that button sits on top of the count badge, the count stayed hidden for the rest of the session.

## [1.7.4] - 2026-08-07

### Fixed

- **Notes an agent writes to no longer ask which version to keep.** A note you had merely opened, without typing a word, could show the "changed on disk" banner on every external write. Moldavite compared the editor's copy against the raw file in a way that made ordinary Markdown — a `_word_` here, a list marker there — look like an unsaved edit forever. Untouched notes now reload quietly, and the banner is back to meaning what it says: you have edits of your own that would conflict.
- **An external edit no longer throws away your place in the note.** Reloading a note someone else changed jumped you to the top and dropped the cursor. Your scroll position and cursor now survive the update.

## [1.7.3] - 2026-07-31

### Fixed

- **Fresh installs always have a usable Default Forge.** Startup now scaffolds a missing active Forge, adopts note folders accidentally created at the Forges root, and lets an unpinned MCP session repair a missing active Forge without weakening strict `--forge` selection.
- **Agent and external edits can no longer disappear behind an open buffer.** Clean notes reload automatically; dirty notes keep their buffer and show choices that preserve either the disk or buffer version as a conflict copy. Virtual notes establish a conflict base before editing, implicit empty-note deletion refuses changed disk content, and MCP whole-note replacement preserves frontmatter.

## [1.7.2] - 2026-07-27

### Fixed

- **Wiki-link autocomplete works again.** Typing `[[` now lists your notes and filters as you type. It had never worked: the suggestion was matching on a single `[`, so the search text always kept the second bracket and could never match a note name.
- **Edits are no longer lost when you leave a note.** Switching tabs, closing a tab, or switching Forge cancelled a save that hadn't happened yet, and reopening the note showed the older copy from disk. Whatever is still unsaved is now written out before you move.
- **Deleting the open note closes its tab.** The tab used to stay behind holding the deleted note, and typing in it wrote the file back to disk while a copy sat in the trash. Bulk delete now closes every affected tab, not just the active one.
- **Opening a note no longer rewrites it.** Simply opening a note triggered a save that re-wrote the file with only what the editor can represent, quietly flattening things like Markdown tables — with no edit from you.
- **A note that starts with an image is no longer mangled.** Such notes were mistaken for old-format HTML, so every heading and list below the image turned into plain text and the next save made it permanent.
- **Locking a note inside a folder locks that note.** Lock, unlock, and permanent unlock addressed notes by filename only, so a note in a folder resolved to the vault root — which could encrypt a different note of the same name.
- **Renaming a tag and bulk export now cover notes inside folders.** Both addressed notes by filename alone, so they skipped folder notes or acted on a same-named note at the root.
- **New Forges appear when you open the Forge switcher.** A Forge created outside the window, whether by an agent, the Obsidian importer, or anything writing to your Forges folder, now appears the next time you open the switcher instead of staying invisible until relaunch.
- **Agents follow the Forge you switch to.** An MCP session pinned the Forge at startup, so after switching in the app, agent writes silently went to the previous vault and still reported success.
- **Locking a note removes it from backlinks immediately.** A locked note's title and a line from its body stayed visible in the backlinks panel until restart. Permanently unlocking a note now restores its links right away.
- **"Delete all notes" deletes all of them.** It skipped weekly notes, every note inside a folder, and locked notes, while still emptying the sidebar — so the app looked empty over notes that were still on disk.
- **The Geist typeface loads.** It pointed at a file path that does not exist, so it had never loaded in a released build.
- **Plugin settings and pinned tabs stay with their own Forge.** After switching Forge, both were read and written under the previous Forge's name for the rest of the session.
- **Suggestion popups behave.** A note ending in a tag opened a popup by itself that nothing would dismiss, and an empty popup swallowed Enter so you could not start a new line.

### Security

- **Plugin sandbox actually removes what it claimed to.** The network globals were being deleted in a way that had no effect, leaving `fetch` and friends reachable inside plugin workers regardless of the permissions a plugin declared. Replaced with an allowlist so anything not explicitly needed — including nested workers, caches, and storage — is unavailable by default.
- **Plugins can only read their own files.** The internal `plugin://` channel let any plugin read every installed plugin's source, and followed symbolic links out of the folder.
- **Hardened every command that takes a path.** File and folder operations, templates, exports, and note colours accepted paths pointing outside your vault. Exported archives, which contain your notes in the clear, are now written owner-only.
- **Consent dialogs cannot be dressed up.** A plugin could invent capability lines and have them rendered verbatim among the real ones.
- **Release pipeline.** Builds now install exactly the reviewed dependency set, and the third-party steps in the signing job are pinned to fixed revisions.

### Removed

- The `geist` package, which pulled Next.js and an image library into the app for two font files. The fonts now ship directly.

### Note

- Pinned tabs were previously shared across Forges; that list is reset once on upgrade.

## [1.7.1] - 2026-07-16

### Added

- **Unobtrusive automatic update checks.** Moldavite checks about 15 seconds after launch, every 24 hours while running, and when a stale app window regains focus. Automatic network and mid-release 404 failures retry silently, while a pending version appears as an accent dot on Settings and its About tab with the existing install action; manual checks continue to show explicit errors.

## [1.7.0] - 2026-07-15

### Changed

- **Clearer sidebar hierarchy.** Items inside each sidebar section (Notes, Folders, Daily, Tags, Backlinks) are now indented beneath their section header with a subtle tree guide line, so sections read as collapsible groups at a glance.

### Added

- **One-time Obsidian vault importer.** Settings → Import analyzes a user-selected Obsidian vault, previews notes, attachments, folders, Canvas skips, daily-note settings, and estimated naming collisions, then copies it into a brand-new Forge without modifying the source. Supported daily-note names are normalized to `daily/YYYY-MM-DD.md`; other notes keep a sanitized, collision-safe folder structure. Obsidian alias links are converted to Moldavite's `[[Display|target]]` order, heading and block suffixes are removed from targets, referenced attachments are copied atomically into `images/`, and the progress/summary flow reports skipped hidden, trash, Canvas, symlink, unreferenced, and unresolved items.

## [1.6.0] - 2026-07-13

### Added

- **Searchable plugin directory and safe install links.** The website filters live or bundled registry cards by name, description, author, and permissions, reports result counts, and keeps its offline/no-JavaScript fallback. Each card can open `moldavite://plugin/<id>` in Moldavite; strict backend routing accepts only validated plugin ids, cold-start and running-instance delivery both open Settings → Plugins, and the requested registry entry is highlighted with a permission-visible confirmation. Nothing installs silently: file downloads remain pinned and hash-verified, and enablement still requires the existing consent flow.
- **Community plugin browser.** **Settings → Plugins → Browse community plugins** fetches the public GitHub registry only after an explicit click, shows authors, versions, permissions, exact hosts, and installed/update state, and handles offline or malformed responses without disrupting Settings. Downloads are constructed only under Moldavite's pinned registry repository; Rust validates the plugin id and manifest identity, verifies both registry SHA-256 hashes before touching disk, and reuses the staged atomic installer. Updates require confirmation, changed content requires fresh consent, and successful installs open the existing **About this plugin** setup guide.
- **Livelier v1.6 website and plugin directory.** All three self-contained GitHub Pages documents gain reduced-motion-safe staggered entrances, title shimmer, section transitions, and a low-density mineral-shard canvas that stops while the tab is hidden. The plugin guide fetches the public registry at view time—the site's only external data request—and keeps a two-plugin static fallback for no-JavaScript or offline visits.
- **Plugin install guides.** Every successful install now opens a themed, reopenable **About this plugin** dialog with the plugin's purpose, commands, setup steps, and permission summary. Installed cards keep an ⓘ action, manifests can declare bounded markdown-lite `instructions` and command metadata, and older plugins receive an automatic guide from the metadata available to the host.
- **Plugin API v2.** Sandboxed plugins can request `notes.read` to list note metadata and read unlocked Markdown, `net.fetch` to make host-performed HTTPS requests only to exact manifest `allowedHosts` (manual redirect re-validation, 30-second timeout, 10 MiB cap), and `secrets` for plugin-namespaced credentials in macOS Keychain. The permission sheet explains each capability and shows every approved host. API v1 plugins remain compatible, and the existing manifest+code SHA-256 consent pin means permission or allowlist edits always re-prompt.
- **Trusted plugin prompts and runtime host consent.** API v2 plugins can open one app-rendered `ui.prompt` form at a time; Moldavite's trusted header always identifies the requesting plugin. `net.requestHostAccess` applies the same public-DNS validation as manifest hosts, asks the user before adding an app-side per-Forge grant, and feeds the individually revocable host into fetch and redirect enforcement without changing the manifest consent hash.
- **Publish to WordPress plugin.** Install Moldavite's first-party reference plugin from Settings, verify a self-hosted or WordPress.com Jetpack/Atomic site with an Application Password, and publish the active note as a draft. Re-publishing updates the path-mapped WordPress post instead of duplicating it. WordPress.com Simple sites remain unsupported because they require a separately registered OAuth client ID.
- **Note rename UI.** Rename standalone notes from the sidebar context menu or the editor's More menu. Open tabs, recents, colors, selection, and backlinks stay in sync while inbound `[[wiki-links]]` are updated automatically.
- **Built-in MCP server.** Run the normal Moldavite app binary with `--mcp` to expose the active Forge to MCP clients over stdio, or add `--forge <name>` to select another Forge. Agents can search (semantic when the local index is ready, keyword otherwise), read and list notes, and inspect backlinks. Note creation, full replacement, and daily-note appends are omitted unless explicitly enabled under **Settings → AI & Agents → Allow agents to write**; locked notes remain inaccessible and every client path is validated.
- **Local semantic search.** Opt-in, fully-local "search by meaning" for your notes (requires Apple Silicon on macOS; Intel Macs get keyword search). Enable it in **Settings → AI & Agents** and choose between three transparent local embedding models: all-MiniLM-L6-v2 (the fast, English-focused default), BGE small English v1.5, or Multilingual E5 small. The consent dialog names the selected model and download size before HuggingFace is contacted; models are cached in the app data dir, never inside a vault. Changing models re-indexes the Forge with live progress. From then on everything runs fully offline; your notes never leave your Mac (locked notes are never read or indexed). Once the index is ready: the sidebar search gains a **Keyword / Semantic** mode chip that finds notes by meaning rather than exact words, and a **Related** section below the editor (next to Linked mentions) lists the 5 most similar notes to the one you're reading. Notes are re-embedded incrementally on save/delete/rename/trash/restore, and a "Rebuild index" button in Settings re-embeds everything from scratch.
- **Agent-ready Forge** — new **Settings → AI & Agents** section. One click writes an `AGENTS.md` to your Forge root describing the vault to AI agents (directory layout, daily/weekly/standalone note naming, frontmatter schema, wiki-link and tag syntax, and rules like "don't touch `.trash/`"), plus a `.gitignore` covering app-managed folders. If either file already exists you're asked before it's overwritten, and the section shows whether `AGENTS.md` is present. Your notes are plain Markdown, so agents like Claude Code can read and write them directly — no export needed.
- **AI & Agents onboarding.** First-run onboarding gains two pages introducing the agent-ready Forge, the MCP server, and local semantic search — including the privacy model (everything stays on your Mac; writes are opt-in). Users who already completed onboarding see just the new pages once on their next launch.
- **External-edit conflict safety.** If a note changes on disk (iCloud Drive, Dropbox, Syncthing, git, another editor…) while you have unsaved edits in Moldavite, saving no longer silently overwrites the external version: the disk version is preserved as a sibling `<name> (conflict YYYY-MM-DD HHMM).md` note, your edits are then saved, and a warning toast names the conflict copy.

### Fixed

- **Opening the Timeline no longer traps the editor.** Clicking any sidebar, search, or quick-switcher note now closes the Timeline and reveals the loaded note; the same centralized navigation rule also closes a graph overlay opened before external note navigation.
- **Bundled plugins install reliably in development and release builds.** Publish to WordPress and the example plugin are explicitly bundled, development installs recover from stale staged resources, and a missing or failed source copy can no longer leave an empty `Invalid — no manifest.json` plugin behind. Uninstalling and reinstalling works normally.
- **Locking an open note no longer blacks out the app.** Closing the encrypted note now preserves the Zustand store instead of replacing it with `undefined`, and a top-level themed recovery screen offers **Reload** if any future uncaught render error reaches the React root.
- **Vault backups now preserve complete folder trees.** ZIP and encrypted exports include nested notes and weekly notes, replace-import removes stale nested files, and unsafe archives are fully validated before any existing note is changed.
- **Plugin failures no longer leave commands hanging.** A crashed, malformed-message, or non-responsive plugin worker now rejects pending command invocations, removes its registered commands, and applies a 30-second host timeout; malformed manifests with unknown or incorrectly typed fields are rejected cleanly.
- **Rapid trash and conflict operations no longer collide.** Trash IDs remain unique even when many notes are deleted in the same millisecond, and simultaneous same-minute conflict copies cannot overwrite one another.
- **Running MCP sessions honor write revocation immediately.** Turning off agent writes now removes and blocks write tools for already-connected clients, and oversized requests are rejected without destabilizing subsequent calls.
- **Graph view is stable, path-correct, and scalable.** Notes in folders, daily notes, and weekly notes now keep distinct path-based identities and open the right file; broken links remain visible without colliding with real notes. Deterministic bounded physics settles quickly without perpetual O(n²) work, label collisions are reduced, neighbor hover highlighting and node dragging work reliably, and zoom/pan can always be recovered with **Fit view**. The canvas also refits on resize and redraws with the active theme.
- **Feature-update onboarding now waits for saved settings to load.** Existing users reliably see the new AI & Agents pages once instead of having the flow chosen from pre-hydration defaults.
- **Password and template dialogs now follow the active theme.** Unlocking or locking a note and editing templates use Moldavite's background, text, border, focus, status, and accent tokens instead of fixed blue/gray palettes.
- **Locking a note no longer creates a duplicate plaintext note.** Pending saves are drained or cancelled before encryption, locked-note hashes are invalidated, and the backend refuses stale writes while the encrypted `.locked` file exists.
- **Temporarily unlocked notes display their decrypted content immediately.** Decrypted Markdown is converted to editor HTML before opening the note, without requiring a tab switch and return.

### Changed

- **Linked notes now form visible graph clusters.** The deterministic layout uses short edge springs, efficient local repulsion, per-component gravity, and peripheral orphan rings; it remains bounded, cools to a full stop, and keeps springs active while a dragged note tugs its neighbors.
- **MCP install path is tucked into a disclosure.** Settings → AI & Agents now reveals the resolved Moldavite binary path, development-build hint, and copy action only when **Path to your Moldavite install** is expanded; client snippets still embed the path automatically.
- **MCP setup is client-aware and machine-specific.** Settings now explains that the Moldavite binary path is resolved automatically, identifies development paths, and provides copy-ready setup for Claude Code, Claude Desktop, Cursor, or a generic MCP client.

## [1.5.1] - 2026-07-12

### Fixed

- **Editing or creating a template from Settings → Templates works again.** The template editor opened behind the Settings window (only the backdrop darkened); it now stacks above Settings.

## [1.5.0] - 2026-07-02

### Fixed

- **Notes inside folders now load and save correctly.** Opening a note in a folder previously showed empty content, and typing created a duplicate at the vault root. All note commands now address standalone notes by their folder-relative path.
- **Crash-safe saves** — every note, config, template, backup, and lock/unlock write is now atomic (temp file + flush + rename). A crash or full disk mid-save can no longer truncate a note. File permissions (owner-only) are applied before the file becomes visible.
- **Image-only daily notes are no longer deleted.** The auto-save "empty note" check now counts embedded media as content.
- **Renaming a note no longer breaks links to it** — inbound `[[wiki-links]]` across the whole vault are rewritten on rename (display text in `[[Display|target]]` links is preserved).
- **Accented and non-Latin note names resolve correctly.** Wiki-link slugs are Unicode-aware and NFC-normalized on both frontend and backend: "Café" no longer collides with "Cafe", and a Japanese-titled note no longer slugs to an empty filename.
- **Weekly notes created from templates** landed in the standalone notes folder; they now go to `weekly/`.
- **Calendar events containing the word "error"** no longer fail the whole event fetch (the Swift bridge response is now parsed properly).
- Failed note loads/creates now show an error toast instead of silently logging to the console.

### Changed

- **Plugins now run in a sandboxed Web Worker** with no DOM, no Zustand stores, no Tauri IPC, and no network globals (`fetch`, `XMLHttpRequest`, `WebSocket`, etc. are removed from the worker's global scope). The curated `PluginAPI` is now a `postMessage` bridge to the main thread, and permissions are enforced _host-side_ — a plugin can't reach a method its manifest didn't declare, even by trying to bypass the API object it was handed. Every `editor` and `ui` method is now async; command handlers should `await` them. Existing plugins need to add `await` — see docs/PLUGINS.md.
- **Plugin consent is pinned to the plugin's code.** Enabling a plugin records a SHA-256 hash of its `manifest.json` + `plugin.js`; if the code on disk changes in any way, Moldavite asks for consent again before running it (previously only a version bump re-prompted).
- **Plugins can no longer reach the raw Tauri IPC bridge** — the `window.__TAURI__` global has been removed (the app itself never needed it).
- The system opener (`shell:open`) is now restricted to `https://` URLs.
- The delete-note and uninstall-plugin confirmations (and the "create note from wiki-link" prompt) use accessible in-app dialogs (focus-trapped, Escape to cancel) instead of browser popups.
- Startup scan of daily notes for task-status badges is now capped at 8 concurrent reads, improving cold start on large vaults.

### Added

- Backend stress-test suite: 1,000-note vault search, concurrent atomic-write contention (torn-file detection), and bulk link rewriting.

## [1.4.0] - 2026-07-01

### Added

- **Plugin system (v1)** — third-party plugins can add commands to the command palette and editor slash menu. Plugins live in your Forge under `.plugins/<id>/` (`manifest.json` + `plugin.js`), load over a dedicated `plugin://` scheme (no `eval`), and run behind a per-plugin, per-Forge permission sheet. A curated, permission-enforced `PluginAPI` exposes commands + minimal editor + toasts. Manage them in **Settings → Plugins** (enable/disable, view permissions, uninstall, install the bundled example). Author guide in `docs/PLUGINS.md`. Permissioned-open by design: a granted plugin runs with real access to the Forge — enable only trusted plugins.
- **"What's New" popup** — after the app updates, a dialog shows the release notes for the new version (sourced from this changelog). Re-openable any time from Settings → About → "What's new in this version". Never shown on a first install.
- **Release runbook** — `docs/RELEASING.md` documents the full signed/notarized release + self-update process, required secrets, and updater-key rotation.
- **Version-sync tooling** — `npm run release:version -- X.Y.Z` keeps the version aligned across `package.json`, `tauri.conf.json`, `Cargo.toml`, and `Cargo.lock`.

### Fixed

- **Settings info tooltips** — the (i) popovers are now rendered through a portal with viewport-aware positioning, so they no longer get clipped off-screen, collapse into a narrow column, or snap the settings panel back to the top of the section when you scroll.
- **Update UI accent color** — the "Install Update" button, update banner, download progress bar, and selected template cards referenced an undefined CSS variable (`--accent-color`) and rendered without their accent color. They now use the real `--accent-primary` token.

### Changed

- **Settings modal accessibility** — focus is trapped inside the modal while open (initial focus, Tab cycling, focus restore on close), and the sidebar-width range sliders are now associated with their labels.
- **Release notes in GitHub Releases** — the release body is now the matching `CHANGELOG.md` section instead of a generic link, matching the in-app "What's New" content.

## [1.3.1] - 2026-05-02

### Fixed

- **Pinned tabs survive sidebar navigation** — clicking another note in the sidebar while a pinned tab is active now opens the new note in a fresh tab instead of replacing the pinned one.

### Added

- **Settings → Plugins tab** — informational surface promoting community-built integrations. Status banner ("design phase"), starter ideas (Zoom / Meet / Web Clipper / custom exports), and CTAs linking to `docs/PLUGINS_DESIGN.md` + the issues tracker. No loader yet — sets expectations and invites contributions.

## [1.3.0] - 2026-05-02

### Added

- **Multiple Forges** — sibling vault directories you can switch between (Obsidian-style). New sidebar dropdown above the search bar lists all Forges; "Manage Forges…" lets you create/rename/delete. Each Forge has its own pinned/recent state (localStorage namespaced per-Forge). Existing single-Forge users auto-migrate on first launch — content wraps into a `Default/` Forge in place. New IPC: `list_forges`, `create_forge`, `set_active_forge`, `rename_forge`, `delete_forge`, `set_forges_root`, `get_forges_root_path`. QuickSwitcher gains a "Switch Forge…" action.
- **Settings tab navigation** — the modal now has a left tab list instead of a long vertical scroll. Up/Down/Home/End keyboard nav, full ARIA tablist semantics.
- **Plugins design doc** — `docs/PLUGINS_DESIGN.md` records the intended shape for an Obsidian-style plugin system (no implementation yet — design only).

### Fixed

- **Right sidebar resizing** — calendar grid now shrinks gracefully instead of clipping when the sidebar narrows; timeline + month-switch buttons remain visible at minimum width.
- **Theme preset / dark base mode mismatch** — picking a light-only preset (Sepia) while in dark mode no longer leaves the editor with a black background and Sepia chrome. The applied preset auto-falls back to default when the picked preset doesn't cover the active base mode; the user's preference stays stored.
- **Settings → Templates** — section was rendering see-through under non-default presets due to hardcoded Tailwind grays. Now uses theme tokens (`var(--bg-*)`, `var(--text-*)`).

### Changed

- File watcher restarts cleanly on Forge switch (drops old watcher, spawns a new one rooted at the new active Forge, clears the self-write ignore-list).

## [1.2.0] - 2026-05-01

### Added

- **Forge** — Moldavite's note storage is now first-class for external tools.
  - YAML frontmatter on every note (currently `color`; schema is extensible — unknown keys round-trip cleanly).
  - One-shot, idempotent migration moves the legacy `.note-metadata.json` sidecar into per-file frontmatter.
  - Live file watcher (`notify` v6 + 300 ms debounce) emits a `forge:changed` event so external edits show up live; self-write echoes are suppressed.
  - New `rescan_forge` command (Settings → General button) re-runs the directory scan and rebuilds the in-memory backlinks index.
  - New `open_forge_in_finder` command and Settings button.
  - Public docs at `docs/FORGE.md` describing directory layout, frontmatter schema, wiki-link syntax, locked-file caveat.
- **Theme presets** — Solarized, Dracula, Nord, Sepia, Gruvbox alongside the default Moldavite palette. `<html>` carries a `data-theme` attribute beside the existing `dark` class so Tailwind `dark:` selectors keep working. Settings → Appearance picker shows preset cards with swatches.
- **QuickSwitcher upgrades** — action commands (Open Settings, Toggle Timeline, Toggle Theme, Open Graph, etc.), recent searches (last 5, persisted), pinned notes (hover star), section headers, refreshed keyboard footer.
- **First-run onboarding modal** — 3 steps (Welcome → pick your Forge → quick tour). Re-trigger from Settings → About.
- **PDF export options** — page size (Letter / A4 / Legal) and margins (Narrow / Normal / Wide), persisted last-used choice.
- **Plaintext export** — markdown-stripped `.txt` output from editor overflow menu and sidebar context menu.
- **Bulk export** — Export… button on the bulk-action bar; select Markdown / Plaintext / PDF + a destination folder, one file per note.
- **Empty-state polish** — `NoBacklinks`, `EmptyTrash`, `EmptyGraph` variants; consistent empty UI across the sidebar, graph view, and trash popover.

### Changed

- App-level a11y pass on Graph view, BulkActionBar, SidebarFooter, and Settings sections (dialog roles, focus management, `aria-label`s, `aria-hidden` on decorative icons, `role="switch"` on toggles).
- Bundle raw budget raised to 460 KB to accommodate v1.2 features (gzip cap unchanged at 120 KB; gzipped size ≈ 111 KB).

### Removed

- Sidecar `.note-metadata.json` is replaced by frontmatter; the file is renamed to `.note-metadata.json.migrated` after migration so it can be inspected/reverted manually if needed.

## [1.1.0] - 2026-04-23

### Added

- **Full-text search** across notes with ranked content matches and snippets
  (new `search_notes_content` Tauri command, powered by `walkdir` + regex).
  Locked notes and trashed notes are excluded from results.
- **Sidebar redesign**: dedicated sections for Search, Notes (standalone),
  Folders, Daily, and Tags, with a footer containing [Today / New] and
  [Settings / Trash] actions.
- **Trash popover** with read-only preview of deleted notes (Tiptap editor in
  `editable: false` mode, markdown rendered through `markdown-it` + DOMPurify).
  Restore sends a note back to the live list; permanent delete is one click.
- **Folder tree with drag-and-drop**: move notes between folders and reorganise
  the hierarchy from the sidebar.
- **Timeline view**: chronological feed of all notes bucketed by Today /
  Yesterday / This Week / This Month / Earlier, with macOS EventKit
  integration surfacing calendar events alongside notes.
- **Backlinks panel** below the editor showing every note that links to the
  current one.
- **PDF export** from the editor overflow menu (hardened via the existing
  `write_binary_file` command).
- **Shortcut help modal** (`⌘/Ctrl + ?`) listing every keyboard shortcut,
  driven by a new central `shortcuts.ts` registry.
- **Custom template editor** under Settings → Templates.
- **Settings JSON export / import**: back up and restore your preferences,
  theme, folders and pinned tabs as a JSON file (new `export_settings_json` /
  `import_settings_json` Tauri commands, scoped to the `moldavite-*`
  `localStorage` keys — notes are not included).
- **NoteFile.modified_at** is now exposed to the frontend so non-daily notes
  can be bucketed by actual filesystem mtime in the timeline view.

### Fixed

- Empty-note template suggestion buttons no longer overlap the Settings / Trash
  popovers (z-index regression).

### Changed

- Added `walkdir = "2.5"` to the Rust dependency set for recursive content
  search.
- Added 7 new Rust unit tests covering the content-search command (case
  handling, ranking, trash/locked exclusion, `max_results`, folder path
  reporting).

## [1.0.3] - 2026-04-22

### Security

- **Path traversal hardening**: replaced weak `..` string checks with a strict
  `is_safe_filename` validator across every filesystem-touching Tauri command.
- **Symlink redirect protection**: `validate_path_within_base` now rejects any
  symlink component along the destination parent chain, preventing pre-placed
  symlinks from redirecting writes outside the notes directory.
- **Password zeroization**: unlock / lock / export / import paths now wrap
  plaintext passwords in `Zeroizing` so they are scrubbed from memory after use.
- **XSS sink removal**: eliminated `dangerouslySetInnerHTML` in search previews,
  hardened PDF export (DOMPurify + remote-image strip), and restricted Tiptap
  link protocols to `http`/`https`/`mailto` with `rel="noopener noreferrer nofollow"`.
- **Tighter CSP**: dropped wildcard `img-src https:`, removed third-party host
  allowances, added `form-action 'none'`.
- **Self-hosted fonts**: replaced Google Fonts CDN with `@fontsource/*` packages
  — no more third-party font requests at runtime.
- **PDF export hardening**: `write_binary_file` now canonicalizes, enforces the
  `.pdf` extension, and rejects dotfile directories.
- **Notes directory scope**: `set_notes_directory` canonicalizes before the
  forbidden-prefix check and restricts the destination to the current user's home.
- Added 11 Rust unit tests covering `is_safe_filename` and
  `validate_path_within_base` (including symlink redirect rejection).

### Changed

- Removed ~1000 lines of dead scaffolding (`src-tauri/src/commands/*`) that was
  never wired into the Tauri handler.
- Bumped Vite build target to `es2022` / `chrome110` / `safari15` for newer jspdf.
- Added CI workflow running ESLint + Vite build + `cargo clippy -D warnings`
  - `cargo test` on every PR.

### Fixed

- `useAutoLock` no longer violates React's purity rule — the last-activity
  timestamp is initialized inside the mount effect instead of during render.
- Corrected `mauropereiira/Moldavite` repository URL in `Cargo.toml` and
  `package.json` (was `mauropereira/moldavite`).

## [1.0.0] - 2025-01-21

### Changed

- **Rebranded to Moldavite** - Complete visual identity refresh
  - New name: Moldavite (from Notomattic)
  - New color palette inspired by Moldavite crystal
  - New icon and logo
  - Updated typography: DM Sans, Instrument Serif, Space Mono
  - Dark mode with cosmic space black theme
- **Open Source Release** - Now available at github.com/mauropereira/moldavite
- Data folder moved to `~/Documents/Moldavite/`

## [0.6.0] - 2025-01-20

### Added

- **PDF Export**: Right-click any note to export as PDF with styled formatting
- **Tag Management**: Right-click tags in sidebar to rename them across all notes
- **Template Picker Customization**: Pin up to 6 templates for quick access in "Start with a template"
- **Sort Options**: Toggle A-Z/Z-A sorting for notes in sidebar

### Fixed

- Search results now persist after selecting a note (no longer clears search)

## [0.5.0] - 2025-01-04

### Added

- **Open Source**: Now available under MIT license
- **Security Hardening**:
  - HTML sanitization to prevent XSS attacks
  - Brute-force protection with rate limiting for locked notes
  - Password strength requirements (8+ chars, uppercase, lowercase, number)
  - Secure memory handling with zeroization for sensitive data
  - Encrypted backup exports with password protection
  - Session auto-lock timeout (configurable 1-60 minutes)
- **Contributing Guidelines**: Added CONTRIBUTING.md for contributors
- **Code Documentation**: Added JSDoc comments throughout codebase

### Changed

- **Codebase Restructure**: Improved module organization for maintainability
  - Backend split into focused command modules
  - Added utility modules for shared functionality
  - Standardized barrel exports across frontend
- **Settings UI**: Cleaned up About section

### Fixed

- Repository URL typo in Cargo.toml

## [0.4.0] - 2025-01-04

### Added

- **Weekly Notes**: Click week numbers in the calendar to create/open weekly notes
  - Week numbers displayed on left side of calendar (ISO week numbering)
  - Weekly notes stored in `weekly/` directory with `YYYY-Www.md` format
  - Virtual until content added, auto-deleted if emptied
- **Editor Tabs**: Multiple notes can be open in tabs
  - Pin tabs (up to 5)
  - Drag to reorder tabs
- **Folder System**: Organize notes into folders
  - Create, rename, delete folders
  - Drag notes into folders
  - Move to folder modal
- **Trash System**: 7-day recovery for deleted notes
  - Restore notes from trash
  - Permanent delete option
  - Auto-cleanup after 7 days
- **Selection Toolbar**: Quick formatting toolbar appears on text selection
- **Editor Error Boundary**: Prevents app crashes from editor errors

### Fixed

- Editor Cmd+A crash bug resolved
- Selection state no longer persists across notes
- Line spacing preserved when switching notes

## [0.3.9] - 2025-12-19

### Fixed

- Template application now visually updates the editor immediately
- Added editor to useCallback dependencies for proper reactivity

## [0.3.2] - 2025-12-13

### Fixed

- Use Tauri shell plugin to open GitHub releases URL
- Replace auto-update with manual GitHub releases link (auto-updates were problematic)
- Show dynamic app version in sidebar
- Add GitHub to CSP for auto-updates

## [0.3.1] - 2025-12-11

### Added

- UI polish with boxy aesthetic and per-note colors
- Directory change feature - store notes wherever you want
- Export/import functionality for notes
- Auto-updates support (later replaced with manual updates)
- Note locking feature
- Privacy improvements

### Fixed

- Template modal fixes
- Calendar permissions handling
- Wiki link copy behavior - now copies partial wiki link to trigger autocomplete on paste
- Use single bracket for wiki link copy

## [0.1.1] - 2025-12-06

### Added

- Windows support (experimental)
- Automated multi-platform builds
- Apple code signing and notarization for macOS

### Fixed

- Cross-platform build errors
- Calendar features now macOS-only for compatibility

## [0.1.0] - 2025-12-05

### Added

- Initial release
- WYSIWYG rich text editor with TipTap
- Daily notes with automatic creation
- Wiki-style linking with `[[Note Name]]` syntax
- Native macOS calendar integration
- Dark mode with system preference sync
- Local-first storage - all notes stored privately on your device
