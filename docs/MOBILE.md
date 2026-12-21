# Moldavite on iOS

Status: on the App Store as Moldavite: Notes & Ideas (live version and
submission state in [IOS_APP_STORE.md](IOS_APP_STORE.md)), and still in
development. The iOS project is tracked on `main`
(`src-tauri/gen/apple`, `src-tauri/ios/`, and the `cfg(desktop)` gates), so the
app builds, installs and runs on the iPhone simulator straight from a `main`
checkout through Tauri 2's iOS target. Ongoing iOS work continues on the
`mobile/ios-spike` branch, which has diverged from `main`; check both before
assuming a change is missing.

The React app and the Rust core are the same ones the desktop app uses.
The phone gets its own layout on top of them, and the parts of the desktop
app that cannot exist on a phone are compiled out.

## Building and running

Prerequisites on a Mac: Xcode with the iOS simulator runtime, the Rust
targets `aarch64-apple-ios` and `aarch64-apple-ios-sim`, CocoaPods
(`brew install cocoapods`; `tauri ios init` also installs `xcodegen` and
`libimobiledevice` through Homebrew), the rustup `llvm-tools` component and
Node 22 or 24. On Xcode 27, release builds make the Swift plugins' `@_cdecl`
entry points local, and linking needs `llvm-objcopy` to export them again
(swift-rs for each plugin's own module, `tauri-plugin-calendar/build.rs` for
the shared SwiftRs runtime). swift-rs 1.0.8 or later does this only for a
module named like its package, so each local plugin's Swift target keeps its
package's name (`tauri-plugin-calendar`, not `CalendarPlugin`). The lockfiles
pin swift-rs 1.0.9 (Tauri 2.13's iOS API needs at least 1.0.9) and
`@tauri-apps/cli` 2.13.1.

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
rustup component add llvm-tools
npx tauri ios dev "iPhone 17"       # build, install and launch with hot reload
cargo check --target aarch64-apple-ios-sim --lib   # fast compile check, from src-tauri
```

The first `tauri ios dev` takes about ten minutes (a full Rust compile for
the simulator, then Xcode); rebuilds are quick. The dev server must bind to
the address Tauri hands it, which `vite.config.ts` does through
`TAURI_DEV_HOST`.

The Xcode project lives in `src-tauri/gen/apple` and is tracked, except for
its build products (`Externals/`, `assets/`, `build/`, `Pods/`,
`xcuserdata/`). It is generated from `gen/apple/project.yml` by xcodegen:
after editing `project.yml`, run `xcodegen generate` inside `gen/apple`
before the next build. Do not run `tauri ios init` again; it would
overwrite `project.yml` and drop the widget target and the URL scheme.

The development team is set in `tauri.conf.json` under `bundle.iOS`. The
simulator needs no Apple Developer account; a device, TestFlight and the
iCloud container do.

## What is compiled out on iOS

Gated in `Cargo.toml` target sections and behind `cfg(desktop)`:

- `tauri-plugin-updater`, `tauri-plugin-process`, `tauri-plugin-window-state`
  and `tauri-plugin-single-instance` (the App Store owns updates; a phone
  has no window geometry or second instance).
- `fastembed` and the ONNX runtime. `build.rs` emits a `semantic_runtime`
  cfg for the targets that carry it (everything except Intel macOS, iOS and
  Android), and `semantic.rs` gates on that cfg. Keyword search stays.
- The browser clipper bridge (`commands/browser_bridge.rs`), the clipper
  manifest refresh, and the Forge file watcher. `notify` has no FSEvents on
  iOS and polls, which reported the app's own writes as external edits.
  There is still no file watcher on iOS: changes from other devices arrive
  through the iCloud metadata query instead (see
  [Notes stay on demand](#notes-stay-on-demand)), and a local Forge picks up
  outside changes on Rescan, the next launch or a Forge switch.
- `build.rs` links the Swift packages (the EventKit bridge and
  `MoldaviteCloud`) only when the build target is macOS (it checks
  `CARGO_CFG_TARGET_OS`; the `cfg` attribute alone tests the host). On iOS
  they reach the app as dependencies of plugin Swift packages, which Tauri
  builds for the device: see [Calendar on iOS](#calendar-on-ios).

Capabilities are split: `capabilities/default.json` is desktop-only through
`platforms`, and `capabilities/mobile.json` carries the same permissions
without the plugins that do not exist on mobile. Mobile omits JavaScript shell
permissions. Its public privacy/support links use `open_support_page`, an
enum-restricted command that calls the shell plugin's native Rust opener. The
JavaScript shell opener takes a desktop code path and fails on iOS. Both public
links live in Settings → About.

Tauri has no access list for the app's own commands, so a command registered on
iOS is callable by any webview code. Commands that take a path the user picked
in a desktop dialog (the Obsidian importer, exports and backups to a chosen
file, the Forges-folder picker, PDF export, default-app and agent settings) are
registered only under `cfg(desktop)`; the phone exports through
`export_mobile_document` instead. `lib.rs` has a test that keeps them there.

Mobile Agenda always shows the month calendar for daily/weekly note navigation,
then the selected day's events on the hourly timeline unless Show events is off;
the phone has no Agenda switches in Settings. A saved desktop preference cannot
hide the mobile note calendar. Event links open through `open_external_link`, since the
JavaScript shell opener is not permitted there.

Settings hides on the phone: the Forges folder picker, Open Forge in
Finder and the default .md app (General), the icon rail toggle, Index and
Agenda modes, focus mode (it hides the rail, so a value saved earlier is
ignored) and writing column width (Layout), the writing toolbar (Writing),
the month calendar switch (Calendar; the phone always shows it), the
Obsidian importer (Data), and the AI & Agents and Plugins tabs entirely.
About omits What's new, the desktop updater and Show all shortcuts, and the
editor omits WordPress publishing and PDF export. `settingsMap.test.tsx`
pins this list. The Sidebar section is called Index there.
Switches are 51 by 31 with a 44pt hit area and an ink-filled knob when on.

## Calendar on iOS

Apple Calendar and Google Calendar both work on iPhone and iPad, behind the
same Settings → Calendar section, source model and `apple:` / `google:` ids
as the desktop.

- **Apple.** `calendar::apple` calls the same EventKit bridge
  (`src-tauri/src-swift`) as macOS. `build.rs` does not build it for iOS;
  `plugins/tauri-plugin-calendar/ios/Package.swift` depends on it, so
  Tauri's plugin build compiles it for the device and its C entry points
  land in that plugin's library. The bridge requests full access
  (`requestFullAccessToEvents`) and reports "Add Events Only" as denied,
  because write-only access reads nothing. The prompt text is
  `NSCalendarsFullAccessUsageDescription`, kept in both `src-tauri/Info.plist`
  and `gen/apple/project.yml`.
- **Google.** A phone app cannot listen on the loopback port the desktop
  flow redirects to, so iOS uses Google's iOS client type:
  `tauri-plugin-calendar`'s `authenticate` runs the consent page in an
  `ASWebAuthenticationSession` and returns the redirect to
  `com.googleusercontent.apps.<id>:/oauth2redirect` (the client id
  reversed). PKCE, the state check and the token exchange stay in Rust
  (`calendar/oauth.rs`), and neither token request sends a client secret,
  since that client type has none. The refresh token goes to the iOS
  Keychain through the same `secrets.rs` store as the desktop (`keyring`'s
  `apple-native` feature covers iOS).

The iOS client id is public, so it is committed in `oauth.rs` rather than
read from the environment: iOS is built locally, where a forgotten variable
would ship without Google. To build against another Google Cloud project,
set `MOLDAVITE_GOOGLE_IOS_CLIENT_ID` for the Rust build, either exported in
the shell that runs `npx tauri ios dev` / `npx tauri ios build` or in
`src-tauri/.cargo/config.toml` under `[env]` (which also covers a build
started from Xcode). The desktop `MOLDAVITE_GOOGLE_CLIENT_ID` and `_SECRET`
play no part on iOS, and the release workflow does not build iOS.

## Plugins on iOS

Third-party plugins are excluded from the first iOS release. The desktop system
loads executable JavaScript from Forge folders; that distribution model needs
a separate mobile design under [App Review guideline 2.5.2](https://developer.apple.com/app-store/review/guidelines/#software-requirements).
The mobile host refuses to load plugins even if a synced Forge carries desktop
consent. Plugin installation links are ignored and plugin IPC commands are
desktop-only.

## Forge location on iOS

iOS moves the app's data container on every reinstall and update, so an
absolute path persisted last week names a directory that no longer exists.
`paths.rs` therefore derives the Forges root from the current container's
`Documents/Moldavite` on iOS and ignores the persisted `forges_root`;
`set_forges_root` refuses on iOS. The keyword index directory is keyed by
the Forge path hash, so a reinstall starts a fresh index; it rebuilds by
itself.

## Forges in Files folders

A Forge can also live in any folder Files offers: On My iPhone, iCloud Drive
outside the app's container, a File Provider app (Dropbox, OneDrive, Google
Drive), a USB drive or SD card, or an SMB share. **Open folder…** and **Create
Forge in folder…** are in the Forge switcher and in Settings → Data → Folders,
which also lists each picked folder with Choose again and Remove. Manage Forges
shows the same control; it never renames or deletes a Forge it doesn't own.

The layout is the desktop one, so the same Dropbox folder opens on a Mac and an
iPhone. A picked folder (a *location*) is either one Forge (it looks like a
Forge: `daily/`, `notes/`, `weekly/` or `templates/`) or a Forges folder, like
the desktop Forges folder, whose Forge subfolders are listed. Open folder on a
folder that is neither says so and points to Create Forge in folder, which
scaffolds `<picked>/<name>` and records the picked folder as a Forges folder.
Picking the same folder again keeps one location.

`folder_forges.rs` keeps the locations in `folder-forges.json` in the app's
data folder (0600, bookmarks base64, never in `config.json`, which Settings
can export). Forge ids are `folder:<location>` or `folder:<location>/<Forge>`,
where the location id is 16 random hex digits and the Forge name passes the
usual name check, so nothing the webview sends can name another directory.
`config.active_folder_forge` holds the open one on iOS only; on other
platforms it's ignored. `get_notes_dir` returns its root or an error, never the
container: a missing folder or Forge is "isn't available", with Choose the
folder again and Use a Forge on this device on the launch screen.

The Swift side (`FolderAccess.swift` in the MoldaviteCloud core) makes
`.minimalBookmark` bookmarks, resolves them with `.withoutUI`, refreshes a
stale one (Rust saves the new data), and keeps `startAccessingSecurityScopedResource`
on the active location until another Forge is chosen. Other locations are
opened just to list them. While a location is open, every note read, save and
transaction under it goes through `NSFileCoordinator`, in the same order as
iCloud (coordination, then the Forge lock, then the save mutex). A file its
provider hasn't delivered fails with "This note hasn't downloaded to this
device yet." instead of reading as empty or missing; the note list marks it,
it opens as the placeholder, and Download runs a blocking coordinated read
(`moldavite_folder_materialize`) that asks the provider for the bytes. Legacy
`.name.icloud` placeholders aren't listed in a folder Forge.

An `NSFilePresenter` on the active location reports coordinated changes from
other apps; `folder_forges.rs` batches them for about 200 ms, maps them to the
open Forge (in on-disk Unicode spelling), drops the app's own writes, updates
keyword search and backlinks and emits `forge:changed`, so an unedited open
note reloads in place. A presenter that loses the folder emits
`folder:unavailable`: an error with Choose again, leaving open notes alone.
Writers that don't coordinate (the simulator host, many network shares) are
caught by a re-read of the open note every 3 seconds while a folder Forge is
visible, on top of the return-to-app re-check. That re-read also notices a
folder deleted behind the app's back and shows the same error once; an edited
note then keeps its changes with the save-failed banner, never a "changed on
disk" choice.

Checked in the iPhone 17 simulator (iOS 26.1) with a folder in On My iPhone:
open through the picker, edit, create, rename and lock notes (the files land in
the folder, `.locked` included), a host write showing in the open note within
the 3-second re-check, relaunch, a host rename the bookmark follows, a deleted
folder giving the unavailable screen with nothing written to the container,
and Choose the folder again restoring it under the same location.

The keyword index, backlinks database, Forge lock and settings stay in the app
container; nothing is written into the picked folder beyond what desktop
writes into a Forge.

## Onboarding

iOS uses a three-step Welcome, local Forge and touch-navigation tour, plus a
fourth step offering the seasonal theme while a season is active. It uses
the app-container Forge without offering a directory picker or desktop AI
features. On an iPhone it fills the screen; an iPad window wide enough for the
pinned Index shows it as a centred card. Replaying onboarding covers the rail and open pages so it cannot
get trapped underneath Index.

## Phone and iPad layout

- `src/lib/platform.ts` decides phone versus desktop from the user agent
  (iPadOS reports itself as a Mac, so touch points decide that case).
  `main.tsx` stamps the answer on `<html data-platform>`, and `index.css`
  defines a Tailwind `mobile:` variant on it.
- `src/mobile.css` holds every phone style, scoped to
  `html[data-platform='mobile']`, with `--safe-top`, `--safe-bottom` and
  `--touch-target` tokens. `index.html` sets `viewport-fit=cover`.
- The icon rail is the navigation. Index, Search, Agenda, Graph, Timeline,
  Settings and Trash are full-screen pages, closed with their × or by tapping
  their rail button again. Home (the M) is the welcome screen. Search matches
  titles and note text and raises the keyboard as it opens (the tap focuses a
  stand-in field, as New does). In the graph a tap names a star and a second
  opens it. The Timeline is the note history: the same activity log as the
  desktop's, under Application Support in the app's sandbox. iOS has no file
  watcher, so it records what the app does, and a change that synced in from
  another device shows up from its file date at the next launch or Forge switch.
  `Layout.tsx` keeps phone Index and Agenda in overlay
  mode. On iPad windows at least 700px wide, a 280px Index sits beside the editor;
  narrower windows return to page navigation without closing the current note.
- Settings (`SettingsModal.tsx`) is a two-level page on the phone: the
  section list, then one section with a back control. The section lives in
  `settingsStore.settingsSection` so the rail's Settings button can walk
  back: a section returns to the list, the list closes Settings. While the
  Index is pinned (an iPad window at least 700px wide), Settings shows the
  list beside the open section instead, with no back control.
- An iPad window at least 700 by 500px (the `IPAD` block at the end of
  `mobile.css`) also gets the Search palette as a centred box that stops at
  the keyboard, the Agenda's calendar beside the day, a bounded note width and
  onboarding as a card. The phone-only rules stay off such a window: the
  layout follows the window, not the device, so Slide Over and a narrow Split
  View get the phone layout, top bar included. With a trackpad, tooltips
  appear; ⌘F on a hardware keyboard focuses the Index search.
- A swipe from the left edge (`useEdgeSwipeBack`) goes back from Settings,
  the Index and the Agenda. It ignores a swipe that starts in a table, a
  field, the note, the formatting strip or an active selection.
- The Index footer keeps Today and New; Timeline, Graph, Settings and Trash
  are the rail's, and the version is in About. The footer hides while the
  keyboard is up. Press and hold a note or folder for its Options menu
  (`useLongPress`; WebKit fires no `contextmenu` for it). A tapped `#tag`
  opens the Index filtered to it; iOS sends no click for a tap on editable
  text, so `TagMark` reads the tap from pointer events.
- The editor footer has the word count on the left and Actions on the right;
  the desktop's Index · Agenda · Settings links are not rendered, since the
  rail carries them. The note runs the full width of the paper with 16px
  gutters; the note header sits on the rail's rhythm. An empty note offers
  one View templates button; the template picker opens as a full-screen page
  beside the rail.
- New (Index, folder Options, the welcome screen, the quick switcher) creates
  "Untitled" and opens it on its title with the name selected and the
  keyboard up. iOS raises the keyboard only for a focus made inside the tap,
  and the title exists only after the file does, so the tap focuses a hidden
  stand-in field (`src/lib/noteTitleFocus.ts`) and the title takes the focus
  from it. The editor must not clear the document selection while a field
  outside the note has the focus: WebKit then keeps the field focused and the
  keyboard up, but inserts nothing. Return in the title renames the note and
  moves the caret into the body. A note New made and left with an empty body
  and its generated name is deleted when its tab closes or is replaced, only
  while its file is still empty (`discardNewNoteIfLeftEmpty` in
  `src/lib/leaveSave.ts`).
- `useVisualViewportHeight` keeps `--app-height` equal to the visual
  viewport so the software keyboard never covers the editor, and scrolls
  the page back to the top when WKWebView drags it under the status bar to
  make room for the caret. After the shell shrinks, it also reveals a focused
  dialog field inside its scroll container. Long dialog titles wrap, and their
  actions remain reachable above the keyboard. Focus changes resize the shell
  only after the current tap: WebKit moves focus on mousedown and hit-tests the
  click afterwards, so resizing there moved a dialog's button out from under
  the finger and the first tap only dismissed the keyboard.
- The top bar is the first row of the note column, under the status bar. On
  the phone it shows the note you are reading, its pin, and a Tabs button
  whose list (pinned and open notes, each with pin and close) opens as a
  sheet across the note column. An iPad window wide enough for the pinned
  Index lays the bar out like the desktop; a narrower one keeps the phone bar.
- Focus traps focus the page container on a phone rather than the first
  button, so no close control wears a focus ring after a tap. The global
  `!important` hover fill in `index.css` sticks after a tap on a touch
  screen; `mobile.css` neutralises it for text controls under
  `(hover: none)`.
- Dialog scrims start at the rail's edge (the rail paints above them). A
  page keeps the transform from its entry animation, so a fixed scrim inside
  a page is positioned against the page and gets `left: 0` instead.
- In landscape the rail widens by the safe-area inset on its own edge. The
  edge without the rail uses `--page-safe-left` / `--page-safe-right`: pages,
  bars and the note paper paint to the screen edge and pad only their contents,
  so hairlines and note colours still reach the edge. The rail's active marker
  moves from the outer edge to the hairline there, since the outer edge is
  under the sensor band. At 402pt the rail drops its padding and bottom inset
  to fit nine 44pt buttons, and scrolls above the keyboard.
  While the keyboard is up in landscape the top bar and the Index's Forge
  row hide, and `--safe-bottom` is zero on any phone, since the shell ends at
  the keyboard.
- Segmented controls with four or more options become a one-per-row list.
- `tauri-plugin-mobile-ui` follows the system's preferred body-text scale while
  retaining Cream's fonts. Large text stacks segmented controls and Index footer
  links, and lets labels wrap. Settings navigation grows up to 200%; body text
  follows the full accessibility range. Expanded sidebar sections have no fixed
  height ceiling that could hide larger text or long lists.
- The same native plugin applies Light, Dark or System to the iOS window, keeping
  the status bar, keyboard and native dialogs consistent with the app appearance.

## Mobile editing

The formatting row appears when editing a note and stays available until Done,
including with a hardware or floating keyboard. It sits at the bottom of the
visual-viewport shell above the software keyboard. The row is Undo, Redo,
Format, Insert and Done, and never scrolls. Format opens a strip above it with
Bold, Italic, heading, lists and tasks; Insert opens one with note links, tags,
links, images and tables. While the caret is in a table the strip leads with add
and delete row and column and Delete table; while an image is selected, with
its alignment and Delete image. A strip scrolls horizontally behind a fade on
the side with more to find. The desktop writing
toolbar is not used on the phone. The desktop selection popup, image toolbar and footer stay out of the
editing row.

The caret, the selection wash and its handles are ink, not the iOS tint:
`caret-color` in `mobile.css` sets all three, so no native tint is needed. The
wiki-link, tag and slash lists open above the caret when the visible area has
more room there (`suggestionPopup.ts`), since Popper measures the layout
viewport, which the keyboard does not shrink. Editor dialogs and menus show no
keyboard shortcuts on the phone. Keeping the row present across focus changes is
necessary on WebKit: hiding it immediately on editor blur removes the tapped
button before its click can run.

Tauri disables the native input accessory view. Text fields elsewhere get a
Done row, with room reserved in the shell while the keyboard is open. Mobile
CSS loads before the first mobile render and is not requested on desktop.

Verified on the iPhone 17 simulator: native word selection, applying Bold via
the formatting row, the resulting `**works**` on disk, and Done restoring the
footer. Software-keyboard placement was visually checked. Physical-device
selection/autocorrect and the remaining formatting/image workflows still need
verification.

## Deep links and the widget

`moldavite://today` is a new route in `deep_link.rs`; the frontend handler
in `usePluginDeepLinks` closes every page and opens today's daily note. The
`moldavite` scheme is registered for iOS through `CFBundleURLTypes` in
`gen/apple/project.yml` (the deep-link plugin registers schemes itself on
desktop only).

The home screen widget is a WidgetKit extension in `src-tauri/ios/Widget`
(target `MoldaviteWidget`, bundle `app.moldavite.widget`, iOS 17 or later),
declared in `project.yml` and embedded by the app target. Small and medium
families show the monogram (drawn as a SwiftUI path from `monogram.svg`),
the day and month, and the weekday; the timeline refreshes at midnight; the
whole widget links to `moldavite://today`. Widgets cannot take typed input,
so the tap is the interaction.

## Working with the simulator

- `xcrun simctl io booted screenshot out.png` for a picture;
  `xcrun simctl openurl booted moldavite://today` to test the deep link.
- `idb` (`brew install facebook/fb/idb-companion`, `pipx install fb-idb`)
  taps and types on the simulator without Accessibility permission:
  `idb ui tap <x> <y>` in points, `idb ui text "..."`. On the iPhone 17 a
  screenshot pixel is a third of a point.
- The simulator connects the Mac keyboard by default, which hides the
  software keyboard but still shows its accessory bar. Turn it off with
  `defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false`
  and restart the Simulator app.
- Do not `pkill -f vite` to stop the dev server: the pattern also matches
  `moldavite` and kills the desktop app. Use the port or the
  `tauri ios dev` pattern.

The release verification checklist is [MOBILE_QA.md](MOBILE_QA.md).
The account setup, signing, privacy/encryption answers, TestFlight and upload
handoff are in [IOS_APP_STORE.md](IOS_APP_STORE.md). The guide marks remaining
release work explicitly; it is not a claim that this branch is ready to upload.

## Native document exports and imports

Settings → Data → Export Forge saves a ZIP to Files. Share Forge presents the
same archive in the share sheet. Import Forge opens Files without extension
filters. Rust converts the local file URL and checks the cache location,
extension and file type for ZIP, encrypted backup and JSON imports.

The ZIP comment starts with `moldavite-archive.json` and a newline followed by
versioned JSON. Older readers ignore comments and reject extra root files.
Full archives include notes, daily and weekly notes, templates and images.
Locked notes remain encrypted. Images are visible in a plain ZIP. Selection
archives omit images and cannot replace a Forge.

ZIP and encrypted imports preview counts and conflicts before writing. A new
local Forge is selected by default. Merge skips occupied files and refuses
different images with the same path. Replace requires confirmation, removes
existing note and image trees and retains unmentioned templates.

Settings ZIP, encrypted backup and JSON exports, individual Markdown/plaintext
notes, and selected-note ZIP archives use `tauri-plugin-document-export`
on iOS. Rust creates a complete file in a private cache directory, then the
[native document picker](<https://developer.apple.com/documentation/uikit/uidocumentpickerviewcontroller/init(forexporting:ascopy:)>)
copies it to the user's selected location. A Rust guard removes the staging
directory after success, cancellation or failure. No arbitrary file path is
accepted from JavaScript by this plugin. Desktop still selects a destination
before writing. Mobile note exports flush pending autosave first; Markdown keeps
frontmatter, and selection ZIPs keep full relative paths so same-named notes in
different folders stay distinct. The backend rejects locked or invalid sources.
Use a note’s Options → Select note, then tap additional notes to select them;
the selection bar opens the ZIP export dialog, which also offers Send over Wi-Fi. Mobile PDF export is excluded.

Share → Share note… (`share_mobile_note`) stages the note's Markdown file the
same way and presents `UIActivityViewController` from the same plugin, so
AirDrop, Messages, Mail and Save to Files receive a complete `.md` file. The
staging copy lives until the sheet closes; cancelling an activity such as Mail
returns to the sheet with the file still there. On iPad the sheet is a popover
anchored to the middle of the window. Locked notes are refused, and the item is
not offered on a view-only note.

Settings → Data → Send over Wi-Fi… and Receive over Wi-Fi…, and Send over
Wi-Fi… in the selection's export dialog, work on iPhone and iPad the same as
on a computer (docs/WIFI_TRANSFER.md). Discovery goes through the system
Bonjour daemon (`dns_sd` from Rust), so no multicast entitlement is needed.
The first use shows the Local Network prompt, whose text is
`NSLocalNetworkUsageDescription`, and `NSBonjourServices` lists
`_moldavite._tcp`. Both are in `gen/apple/project.yml` and the generated
`Info.plist`. If access is denied, the sheet asks the user to allow it in
Settings → Privacy & Security → Local Network. Leaving the app stops listening
and ends a transfer in progress. The received archive waits in the app cache
for its preview and is deleted after the import, on cancel or at the next
launch.

Do not use `dialog.save()` followed by a Rust write on iOS. With the currently
locked dialog plugin, this exports an empty placeholder and returns a cache
copy, leaving the Files destination empty.

## iCloud bridge in development

`src-tauri/.taurignore` excludes Swift `.build` products and generated `.tauri`
plugin API packages from the native dev
watcher. Keep source files watched; without this exclusion, Swift compilation
can trigger repeated app rebuilds. See [Tauri's development watcher](https://v2.tauri.app/develop/).

`src-tauri/plugins/tauri-plugin-icloud` is an iOS-only native Tauri plugin.
It resolves `iCloud.app.moldavite` off the main thread, requests placeholder
downloads, reports download/upload/conflict state and sends an initial metadata
snapshot followed by `NSMetadataQuery` changes over a Rust-owned channel. An
account change stops the query and invalidates access through the old container.
The generated entitlements and Info.plist declare the public Moldavite Documents
container, with nested folders visible in Files once provisioned.

Settings and Manage Forges now expose a separate **Synced Forge (iCloud Drive)**
on Apple devices. Connecting waits for an account-bound initial metadata snapshot
before changing the active Forge. Local Forge selection and storage stay intact;
a failed connection leaves the current selection unchanged. An unavailable active
cloud root returns an error, never a local fallback. Mac initializes the same native container through Foundation, so it can create
the Forge before iOS is installed. Signed Mac builds include the iCloud
entitlements and a Developer ID provisioning profile; see [RELEASING.md](RELEASING.md).

Metadata names are merged with local note and folder listings, including pending
notes, locked notes and empty remote directories. Completed downloads trigger
existing open-buffer reconciliation; own writes are suppressed using the existing
content fingerprint. Session checks reject stale-account callbacks and prevent
metadata-only names from being overwritten as new files.

### Notes stay on demand

Notes are not forced onto the device. A note iCloud lists without local bytes
(no file, a legacy `.name.icloud` placeholder, or a dataless file with
`SF_DATALESS` set) is listed with `notDownloaded`, and the note list and quick
switcher mark it with a cloud ("In iCloud, not downloaded"). `cloud_forge.rs`
answers a read or save of such a note with `NOT_DOWNLOADED` before path
validation, so a note in a folder not yet on the device gets the same answer
instead of "Invalid note path"; path validation stays strict for everything
else. Such a read never reaches the native reader, so it requests no download.

Opening one opens a placeholder tab (`Note.cloudPending`, `src/lib/cloudNotes.ts`)
with a Download button. `icloud_download_note` calls
`startDownloadingUbiquitousItem` through `moldavite_cloud_download`; when the
metadata observer reports the item local, the tab reads the note and becomes an
ordinary editable note. Download errors from metadata, and being offline, are
shown inline with Try again. A placeholder's empty body is not the note, so it is
never written: the note store ignores edits to it, `writeNote` and guarded
deletes refuse its address while a placeholder tab holds it (asked of the live
tabs, so a closed placeholder never blocks a new note there), autosave and
save-on-leave (including retries, the close guard and the hidden-page flush)
skip it, and the watcher never treats it as edited or missing. The backend
refuses the save as well. A save of a note evicted while its tab had edits asks
iCloud for it back, and the held save keeps retrying until it lands.

Metadata updates are diffed against the snapshot before anything is emitted.
The initial gather is one list refresh. After that, only a name added or removed,
a change of local-ness (download finished or content evicted), a new content
date, download state or finished download on a local item, or a new download
error reaches the frontend; upload progress does not. Because the content date
can move before the new bytes land, and the update in which they land may change
none of those fields, each metadata update also compares a listed note's local
size and modification time (`lstat`, never a download) with the last update that
listed it, and a difference asks for a read. A note or locked copy seen for the
first time with its bytes also asks for a read. A note first seen without local
bytes, at launch or later, is remembered that way, so the update in which its
bytes arrive also asks for a read. A local note iCloud marks stale (`downloaded`) gets
`startDownloadingUbiquitousItem` for its newest version, both when it turns
stale, when the initial snapshot already lists it stale, and when the synced
Forge becomes active after the app used a local one (which also resolves
conflicts that arrived meanwhile). A download request for a stale note with
local bytes still goes to iCloud. An open tab
whose note was evicted asks for it back the same way, as does a reload that
finds an open note not downloaded, edited or not. The app re-reads the active
note when it returns to the foreground or regains focus, at most once a second,
after any save of that note in flight has finished, so its own save is never
taken for an outside change. A clean tab reloads in place with "Updated from
another device"; an edited one gets the usual external-change choice, which
addresses daily and weekly copies by their own file.

The metadata callback arrives on the main thread, so it only updates the
in-memory listing and readiness; file reads, indexing, events, conflicts and
download requests run in arrival order on one background thread
(`icloud-changes`). With no file watcher on iOS, the same changes update the
keyword search and backlinks indexes (`index_cloud_changes` in `cloud_forge.rs`) before they reach
the frontend, with a rebuild's guards: a symlink, an evicted file or a note
with a locked copy beside it is removed from both indexes instead. Note colours
refresh only for the notes that changed (`get_note_colors`, in batches of 200,
with one full scan instead above 1,000 paths and after a folder event), and a colour picked while a read is in flight keeps the
newer value. Container and metadata paths
are compared with any leading `/private` removed, since iOS can report the
container either way. A rename reported as a
changed item with a new path also reports the old path removed. Metadata trails
the app's own deletes, renames and locks, so an entry iCloud last saw locally
whose file is gone no longer holds its name. Tags, backlinks, search, the graph,
colours, rename link rewrites and the index builders skip evicted files, so a
whole-Forge scan never downloads every note.
An `.unknown` download status counts as local when the file has non-dataless
bytes. New-note, template and link-note names also avoid names iCloud lists but
has not downloaded (`persist::name_is_taken`).

When an item reports unresolved conflicts, each `NSFileVersion` conflict version
that differs from the current file is saved beside it as the usual
`(conflict YYYY-MM-DD HHMM)` copy inside a coordinated write
(`moldavite_resolve_conflicts`), then the versions are removed and marked
resolved; if removing them fails the copies stand and the failure is logged. A
conflicted note without local bytes is resolved once it downloads. Locked notes
are skipped because their ciphertext is bound to their path.

At launch on the synced Forge the frontend waits for `icloud_readiness` or
`icloud:ready` before its first loads, showing a quiet loading state. If the
connection gives up, one screen says "iCloud isn't available right now" with Try
again and Use local Forge. A first metadata pass that arrives after that
timeout still marks the Forge ready, runs `refresh_active_forge` (index
rebuilds included) and emits `icloud:ready`, and the app then loads.

**Sync is still in development.** Coordinated access for remaining content
operations, cross-Forge moves and account-backed round-trip/offline verification
remain. Existing downloaded contents are intended to remain usable offline with
the normal conflict-copy policy on save; that account-backed behavior has not yet
been proven. The on-demand flow and conflict-version handling above have only
been exercised with local fixtures, not with a signed-in account.

The Foundation-only core has filesystem regression tests runnable without an
iCloud account:

```sh
swift test --package-path src-tauri/plugins/tauri-plugin-icloud/ios/Core
```

They cover placeholder vs empty-file handling, unknown download state (readable
when the bytes are local), download requests only for listed items of a ready
session, account invalidation and path/symlink containment. They do not prove
iCloud delivery.
The native `coordination::read/write` boundary holds [Apple file coordination](https://developer.apple.com/documentation/technologyoverviews/shared-data)
while a synchronous Rust callback checks and changes a file. Callers must run on
a worker thread, validate the returned path and download readiness inside the
callback, and keep conflict detection, preservation and atomic replacement in
one write accessor. The normal note reader and complete hash/conflict/save path
use the cloud-aware accessors: local files stay direct, while ubiquitous files
receive coordination and download checks. Pending contents return the
not-downloaded error; failed existing-note reads cannot become an empty save
base. The account-bound session also guards metadata-only remote names. Remaining
mutations still need integration.

Note lock/unlock, rename/move, direct deletion and folder creation/move/rename/
deletion now use a single native transaction for all participating paths. This
keeps readiness checks, destination checks and the filesystem change inside one
coordination accessor. Folder moves/deletes also check pending metadata descendants.
Normal saves reserve the locked counterpart so an undownloaded lock cannot become
a new plaintext note. Locked notes, and folders containing them, must be unlocked
before moving or renaming because encryption authenticates the original path.
Trash/restore, imports, conflict-copy destinations and other content operations
are not yet covered by this transaction integration.

The read/write IPC handlers run, including their replies, on Tauri's blocking
pool on Apple targets. Do not replace this with `command(async)`: concurrent
startup replies can occupy all Tokio workers waiting for WebKit's main thread,
while the iOS dev asset proxy on main waits for the same runtime. The simulator
exposed that deadlock during this integration.

On macOS, `cargo test --lib file_coordination` exercises the same Swift/Rust
boundary: competing writes wait, a replacement preserves the prior content,
and errors or panics release access. These local tests do not prove cloud conflict
resolution. The public
container keys follow [Apple's Info.plist reference](https://developer.apple.com/library/archive/documentation/General/Reference/InfoPlistKeyReference/Articles/CocoaKeys.html).

## Not done yet

- Finish synced-Forge mutation coordination, cross-Forge moves and account-backed
  verification. Selection and metadata listing are connected; a local, unsynced
  Forge on the phone stays the default.
- Forges in Files folders on a real device: Dropbox, OneDrive and Google Drive
  download on demand, a USB drive unplugged while open, an SMB share, and a
  revoked bookmark after an app update.
- Note content in the widget (needs an App Group), a Lock Screen widget.
- A run on a real iPhone: selection handles and autocorrect in the editor, and
  the on-demand iCloud checks in [MOBILE_QA.md](MOBILE_QA.md#on-demand-icloud-notes-to-verify-on-a-device).
- Android, through Tauri's Android target.
