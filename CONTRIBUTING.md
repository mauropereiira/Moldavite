# Contributing to Moldavite

Thanks for helping improve Moldavite. The project is a local-first desktop app for macOS, Windows and Linux, so
changes that touch notes, paths, encryption, plugins, or agent access should be
reviewed as changes to user data or a trust boundary.

## Development setup

Prerequisites:

- Node.js 22 (the version in `.nvmrc`; `package.json` accepts
  `^22.22.2 || ^24.15`, and CI runs 22). jsdom 31 needs 22.22.2 or newer, or
  24.15 on Node 24. Other versions are untested: with vitest 4, Node 26 left
  jsdom's globals out of the test context and a couple of hundred tests failed
  for reasons unrelated to the code.
- Rust 1.94 or newer
- Xcode Command Line Tools on macOS; on Linux, the apt packages listed in the
  `build-linux` job of `.github/workflows/ci.yml`
- For the iPhone and iPad build: full Xcode, the iOS Rust targets, CocoaPods and
  the rustup `llvm-tools` component, as listed in
  [docs/MOBILE.md](docs/MOBILE.md#building-and-running)

Clone the repository, install dependencies, and start Tauri with frontend hot
reload:

```bash
git clone https://github.com/mauropereiira/Moldavite.git
cd Moldavite
npm install
npm run tauri dev
```

Useful commands:

```bash
npm test                                  # Frontend tests (Vitest)
(cd src-tauri && cargo test)              # Rust tests, including stress tests
npm run lint                              # TypeScript/React ESLint checks
npm run format:check                      # Prettier check
(cd src-tauri && cargo clippy --all-targets -- -D warnings)
npm run build                             # Frontend production build
npm run tauri build                       # Packaged app (DMG on macOS, EXE and MSI on Windows;
                                          #   add --bundles appimage deb rpm on Linux)
```

Run the checks relevant to your change while iterating. Before requesting review,
run both test suites and the lint/format checks. Changes to Rust should also pass
Clippy with warnings denied.

## Where things live

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) shows how the entrypoints, the
MCP path and the plugin sandbox fit together. The current feature status,
storage model, and known debt are documented in
[docs/PROJECT_STATUS.md](docs/PROJECT_STATUS.md). Keep both accurate when
architecture or commands change.

- `src/components/` contains React UI grouped by feature.
- `src/hooks/` owns component-facing effects and workflow orchestration.
- `src/stores/` contains Zustand state; persistent state is Forge-namespaced where
  appropriate.
- `src/lib/fileSystem.ts` is the frontend HTML/Markdown and Tauri IPC boundary.
- `src/lib/plugins/` contains the sandboxed Worker host, wire protocol, validation,
  and permission-enforced plugin API.
- `src-tauri/src/commands/` contains backend commands grouped by domain.
- `src-tauri/src/persist.rs`, `validation.rs`, and `paths.rs` contain shared
  filesystem invariants.
- `src-tauri/src/mcp/` contains the headless, stdio MCP server.
- `docs/` contains design, plugin, release, project-status, and website docs.

## Code conventions

Follow the patterns already present in the file you are changing. In particular:

- Treat note display titles and disk addresses as different values. Daily and
  weekly notes use bare filenames; standalone notes use paths relative to `notes/`.
- Use the safe IPC wrapper on the frontend and validate every path-shaped argument
  again in Rust.
- Write user data through `persist::write_atomic`; do not use a bare file write.
- Preserve unknown YAML frontmatter when editing a note.
- Keep `slugifyNoteName` in `src/lib/fileSystem.ts` synchronized with
  `note_name_to_filename` in `src-tauri/src/wiki.rs`, including both mirror suites.
- Treat plugin source, manifests, Worker messages, network data, and MCP requests as
  untrusted. Do not expose raw Tauri IPC to plugins.
- Use `rustfmt` and Prettier rather than hand-formatting around their output.

### Comments

The default is no comment. Code that needs a sentence to be understood is usually
code that should be clearer, and a comment restating it is a second copy of the
same claim that nobody updates, so it drifts and starts lying. Two shipped
examples: a comment claimed a slash command did not insert a character it plainly
inserted, and a stylesheet comment described hover behaviour belonging to a
different class.

Before writing one, ask: **if I delete this, does a reader lose something they
could not recover from the code?**

Write a comment when it says *why*, not *what*:

- A security, correctness, platform or compatibility constraint that is not
  visible in the code. The WebKit versus Blink notes are the canonical example:
  two layout bugs shipped twice each because they were verified in Chrome, and
  those comments are why they did not ship a third time.
- A contract a signature cannot carry: addressing rules, lifecycle, what a
  parameter means when its type does not say.
- A measured number or a budget, with the measurement.
- A module or file header stating ownership and invariants.
- The justification for a tool directive, a legal notice, a generated-file warning.

Do not write:

- A restatement of the line below it, or a header that repeats the identifier.
- Step narration: "First validate", "Then build", "Finally return".
- Decorative banners. A rule of `=` or `-` around a section name is furniture,
  and `npm run check:comments` fails on them.
- Filler openers: "This function is responsible for", "Note that", "Simply".
- History. Git has it. A comment about a finished refactor is noise a year later.
- Commented-out code.

The same standard applies to anything generated by an assistant. Volume is the
tell: a file where every third line is narration hides the comments that matter.

## Tests and documentation

Add or update regression coverage with behavior changes. Preserve mirrored tests
when a contract exists in both Rust and TypeScript.

Follow the documentation-maintenance rules:

- User-visible changes need an entry under the upcoming version in `CHANGELOG.md`.
- Feature changes need corresponding updates in `README.md` and
  `docs/PROJECT_STATUS.md`.
- Plugin API or permission changes must update both `docs/PLUGINS.md` and
  `docs/plugins.html`, and the community directory's `docs/api.md` and
  `scripts/lib/rules.mjs` in
  [moldavite-plugins](https://github.com/mauropereiira/moldavite-plugins) in the
  same release.
- Website claims must stay aligned with shipped behavior.

Before opening a pull request, ask whether any documentation now describes behavior
that is no longer true. Fix it in the same pull request.

## Pull requests

Keep each pull request focused and explain the user impact, implementation, and
verification. Include:

- A clear problem statement and summary of the approach
- Linked issues where applicable
- Tests for new or corrected behavior
- Documentation updates required by the maintenance rules above
- Screenshots or a short recording for visible UI changes
- Any security, migration, compatibility, or user-data implications

Do not include unrelated formatting or refactors. Make sure tests, lint, formatting,
and relevant Rust checks are green before requesting review.

## Good first areas

- Improve focused documentation or examples where an invariant is already tested.
- Add regression tests for pure helpers in `src/lib/` or small Zustand stores.
- Improve accessibility labels, keyboard behavior, or focus tests in existing UI.
- Reproduce and document a well-scoped issue before proposing a behavioral fix.
- Keep website or contributor documentation synchronized with existing features.

For larger features, plugin permissions, migrations, encryption, or filesystem
changes, open an issue first so the design and compatibility constraints can be
agreed before implementation.
