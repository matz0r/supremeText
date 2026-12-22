# Repository instructions

supremeText is a two-pane text editor for Linux and Windows in Rust (edition 2024) on egui/eframe 0.37 (glow, X11 + Wayland). `README.md` is a short overview for end users. Keep its description, feature list, shortcuts, and images accurate when user-facing behavior changes.

## Building

- For a local native release build, use `./build-local.sh` from the project root.
  The finished executable is `target/release/supremetext` (`.exe` on Windows).
- The script requires a POSIX shell and the native Rust toolchain, builds with
  `--locked`, and removes its private temporary build directory on success,
  failure, or a handled interruption. Each build recompiles dependencies.
- Use ordinary Cargo commands for checks, tests, frequent development, or
  cross-compilation. Run checks appropriate to the change; the local build script
  does not run tests. Plain Cargo commands retain their build caches.
- Keep the space-saving `[profile.dev]` settings (`debug = 0`,
  `incremental = false`); tests inherit these defaults. If debug symbols are
  needed temporarily, use `CARGO_PROFILE_DEV_DEBUG=2 cargo build`.

## Disk usage

These projects previously accumulated many gigabytes in `target/`, mostly
compiled dependencies, debug information, and incremental caches. Different
profiles, targets, compiler versions, and dependency/settings changes can leave
multiple sets of artifacts. Prefer the cleanup-enabled script for finished local
release builds to avoid retaining these caches.

- After using ordinary Cargo commands, check `target/` size and clean disposable
  build artifacts when they are no longer needed. Do not clean during an active
  build or delete outputs still needed for the task.
- `cargo clean` deletes everything in the target directory, including finished
  executables and any packaged files there. Preserve needed binaries/packages
  outside that directory before cleaning, and restore them afterward if needed.
- SIGKILL or power loss can leave `target/local-build.*` directories. Remove
  these only after verifying no build is using them.
- Preserve source files, assets, lockfiles, installed applications, and unrelated
  user changes. Do not clear the global Cargo cache as routine project cleanup.

## Checks and tests

CI (`.github/workflows/ci.yml`) runs exactly these on Linux and Windows, so run them before committing:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- `cargo test -- --ignored` downloads the latest GitHub release (installs nothing). It fails until there is one.
- CLI flags: `--version`, `--install`, `--update`. Other arguments are files to open.
- For a try-out that leaves the real session alone, set `XDG_CONFIG_HOME` (on Windows `APPDATA`) to an empty folder.

## Architecture

- `app`: the window. `App` holds the two `Pane`s with their `Editor`s. While drawing, user actions are collected as `Action`s and done at the end of the frame (`act`).
- `editor`: one open text: the egui `TextEdit` with colors, line numbers and search matches, or the Markdown preview. Changes not made by the text field go through `Editor::change`, which makes them one Undo step.
- `document`: text, file, encoding, line endings, and saving. Free of UI.
- `live`: Markdown formatted while it is edited. Marks stay in the text and its layout, but take no space; cursor, Backspace and selections skip them. Only for `.md` files and texts without a file; off above 300 KB and with `markdown-marks = yes`.
- `edit`: line commands and Markdown buttons as functions on text and byte range. Free of UI.
- `highlight`: syntect with a parser state per line, so an edit only parses what it changes, and a time budget per frame.
- `markdown`: parses with pulldown-cmark into blocks and draws them.
- `find`: search and replace.
- `session`: `session.json`: open files, and the content of unsaved texts.
- `instance`: one window per user. A second start hands its files over through a local TCP connection with a secret from `instance.port`.
- `config`: `key = value` lines. Lines it doesn't know must be kept when rewriting.
- `install`, `update`: the same system as in iksplorer and leoview: per-user install, updates from GitHub releases, only by the installed copy.
- `style`: themes, system fonts, SVG icons.

Config folder: `~/.config/supremetext` or `%APPDATA%\supremetext`. Window size and theme are in eframe's own storage.

**Rules for not losing text:**
- Autosave (`Document::autosave`) only writes files that exist and that no other program changed since. Everything else becomes a `Conflict` the user decides.
- A file is open only once in both panes.
- Closing the window never asks: unsaved texts go into the session. If saving the session fails, the window stays open.
- Before the installed copy is started after Install or Update, the session is saved and the instance lock released (`continue_in`). The old window must not write the session afterwards.

**Keys:** use `editor::pressed`, not egui's `consume_key`: that ignores Alt, and AltGr is Ctrl+Alt on Windows.

`assets/icon.png` must stay 128 px. After editing `assets/icon.svg`, render it again as `icon.png` (128 px) and `icon.ico` (16 to 256 px).

## Releases

Bump `version` in `Cargo.toml`, commit, and push tag `v<version>`. The release workflow fails if the tag and `Cargo.toml` version differ, because the updater compares the two. It builds on Ubuntu 22.04 to keep glibc compatibility at 2.35, and on Windows. The updater expects the repository `matz0r/supremeText` and archives named `supremetext-<version>-linux-x86_64.tar.gz` and `supremetext-<version>-windows-x86_64.zip`.
