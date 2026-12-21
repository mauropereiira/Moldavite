# Start an iCloud Forge on Mac

Requires Moldavite 2.7.0 or later and iCloud Drive enabled on your Mac.
You can create and use the shared folder entirely on Mac, before installing
Moldavite on an iPhone or iPad, available on the
[App Store](https://apps.apple.com/app/id6809157286).

## Create or open the folder

1. Update Moldavite from **Settings → About → Check for updates**.
2. Open **Settings → General** and turn on **Synced Forge (iCloud)**.
3. Wait for the switch to turn on. Moldavite creates or opens the shared
   iCloud Forge and makes it the active Forge.
4. Write notes normally, or click **Open synced folder in Finder** to add files.

This is a separate Forge. Your existing local Forges stay in their current
location; the switch does not move or upload their notes. Turn the switch off
or choose a local Forge from the Forge switcher to return to local notes.
Turning it off does not delete the iCloud folder or its contents.

## Add existing notes

Copy ordinary Markdown (`.md`) notes into `notes/` inside the synced folder.
Subfolders belong under `notes/`; daily notes use `daily/YYYY-MM-DD.md`, and
weekly notes use `weekly/YYYY-Www.md`. Copy a note's images into the synced
Forge's `images/` folder and link them as `images/<file>`. Keep the original
copies until you have checked the notes and attachments in Moldavite.

Unlock locked notes in Moldavite before moving them between Forges or paths.
Encrypted notes depend on their paths. Back up important notes before a bulk
move, and leave the Forge's hidden and app-managed folders alone.

## Pick it up on another Apple device

Use the same Apple Account with iCloud Drive enabled. When Moldavite is
available on that device, turn on **Use synced Forge** there. It opens the same
shared Forge; no folder export, pairing code, or cable is needed.

Allow iCloud time to upload and download changes. With Optimize Mac Storage
on, macOS can keep a note only in iCloud; the note list marks it with a small
cloud. Opening it shows **This note is in iCloud** with a **Download** button,
and the note opens for editing as soon as it arrives. Moldavite downloads a
note only when you ask, or when a note open in a tab gets a newer version.

A note changed on another device updates in place in an open tab, keeping your
place, and says **Updated from another device**. Moldavite also checks the open
note when you come back to the app. If you were editing it at the same time,
Moldavite asks which version to keep, and keeping yours saves the other one
beside it as a `(conflict …)` copy. If the same note was changed on two devices
before they synced, the other version is kept beside it as a `(conflict …)` copy.
iCloud sync also propagates changes and deletions, so keep a separate backup of
important notes.

## If the folder does not connect

Check that iCloud Drive is enabled, that the Mac is signed into the intended
Apple Account, and that iCloud has available storage. At launch Moldavite waits
for iCloud before opening the synced Forge. If iCloud does not become available,
it says so once, with **Try again** and **Use local Forge**; if iCloud catches
up later, the Forge opens by itself. If an active Forge becomes
unavailable, use **Reconnect iCloud**, or switch to a local Forge while the
account or download issue is resolved. A failed connection keeps the previous
Forge selected; Moldavite does not substitute an unrelated local folder.

The built-in iCloud Forge is available on Apple devices. Windows and Linux
support is a later project.

## AI clients and the browser clipper

MCP and the browser clipper support local Forges in this release. Keep those
connections pointed at a local Forge. For an MCP client, pin it explicitly with
`moldavite --mcp --forge "Default"` (replace `Default` with your local Forge name).
An unpinned MCP client reports an error when the synced Forge is selected, so
it cannot silently write to a different local Forge. Choose a local Forge in
the browser clipper. Shared iCloud access for these integrations is not yet supported.

## Maintainer verification

The Mac-first setup was verified with a Developer ID signed native build on
September 6, 2026: it initialized a previously absent container, completed the
initial metadata query, created the Forge directories, and confirmed the folder
is managed by iCloud. The full Mac app bundle's signature, profile, and
entitlements were also verified. Cross-device delivery and offline concurrent
editing have not yet been exercised. Signing and release requirements are in
[RELEASING.md](RELEASING.md#mac-icloud-signing).
