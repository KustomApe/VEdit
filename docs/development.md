# Development

Building needs a Mac with macOS 14 or later and Rust ([rustup](https://rustup.rs) or `brew install rust`). Universal builds need rustup, since Homebrew's Rust has no x86_64 standard library. The scripts in `scripts/` are plain Bash.

```sh
cargo run -p vedit                    # open the window
cargo test                            # unit tests, plus round-tripping the real posts
scripts/build-app.sh                  # dist/VEdit.app and dist/VEdit-<version>.zip, Apple silicon only
scripts/build-app.sh --universal      # the same for Apple silicon and Intel
open dist/VEdit.app
```

## Trying it on another blog

Command-line arguments override the settings for one run without saving them. Use them to work on a copy of the blog and keep test runs from deploying:

```sh
open -n dist/VEdit.app --args --repo /path/to/blog-copy --drafts-dir /tmp/vedit-drafts --deploy-command "echo deploy" --dry-run-command "echo dry"
```

To try scheduled publishing without the window, run the binary with `--publish-due` and the same overrides; it publishes the drafts whose time has passed and exits (this is what the launchd agent runs). Point the copy's `origin` at a local bare repository first, or the push goes to GitHub:

```sh
target/debug/vedit --publish-due --repo /path/to/blog-copy --drafts-dir /tmp/vedit-drafts --deploy-command "echo deploy"
```

The app installs the agent only when it runs from a `.app` bundle with no overrides.

Create the drafts folder first (VEdit never creates it). Always pass `--drafts-dir` along with `--repo`: without it the run uses your real local drafts, and publishing one moves it into the copy.

## Architecture

| Location | What belongs here |
| --- | --- |
| `crates/vedit-core` | Reading and writing front matter (`toml_edit`, keeping the formatting), the blog folder, local drafts (`drafts.rs`, one `.md` per draft; `conflicts.rs` recovers iCloud conflict versions), preview HTML, running shell commands, the publish steps. Tests are in `tests/` |
| `crates/vedit` | The Dioxus (WebView) app: `ui.rs` screens, `state.rs` state and actions, `main.rs` window, menus and the `vedit-site://` preview scheme, `bridge.js` helpers for the body editor |
| `packaging/` | The app icon and the Homebrew cask template |
| `scripts/` | Building the app, releasing, regenerating the icon |

Keep file handling and anything testable in `vedit-core`; keep Dioxus out of it.

## Icon

The app icon is drawn in `packaging/AppIcon.svg`. After editing it, run `scripts/make-icon.sh` (needs `resvg`) to regenerate `packaging/AppIcon.icns`, and commit both.
