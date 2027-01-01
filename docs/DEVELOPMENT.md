# Development and releases

How to build, test and publish Token Usage, and how it installs, updates and starts on each system. [Architecture](ARCHITECTURE.md) explains how the code fits together.

- [Set up and check](#set-up-and-check)
- [Tests](#tests)
- [Package a build](#package-a-build)
- [Publishing a release](#publishing-a-release)
- [Install, update and startup](#install-update-and-startup)
- [Generated files](#generated-files)

## Set up and check

The [README](../README.md#build-from-source) lists what you need for each system. Pushes and pull requests start no checks on GitHub, so run these before you push:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

`mise.toml` has shortcuts for some commands. `mise run test` is quicker because it leaves out the desktop app, so it skips the tests in `src/ui/`.

**`cargo run` starts the desktop app and leaves the installed one alone.** Your build does not install or update itself, cannot change opening at startup, and opens beside the installed app if that is running. Its window is titled "Token Usage (development)". Its settings and saved data are in a folder of their own, `token-usage-development`, beside the installed app's. An unoptimized build behaves this way however it is started.

These environment variables help when trying things out:

| Variable | What it does |
| --- | --- |
| `TOKEN_USAGE_DATA_DIR` | Keeps settings and saved data in another folder |
| `TOKEN_USAGE_CODEX_HOME`, `TOKEN_USAGE_CLAUDE_HOME` and so on | Replaces the folders where that tool is normally looked for |
| `TOKEN_USAGE_TIMING=1` | Makes the desktop app print how long slow drawing and calculations take |

## Tests

Unit tests sit at the bottom of the file they test. The files in `tests/` cover what crosses modules:

| File | What it checks |
| --- | --- |
| `accounting.rs` | Token and cost totals, periods, export, the cache |
| `history.rs` | Each tool's history format, and that copies count once |
| `limits.rs` | How each tool's answer about limits is read |
| `agents.rs` | Finding tools, and Kiro, OpenCode and Antigravity data |
| `refresh.rs` | What a refresh keeps and drops, by running the `usage` command |
| `privacy.rs` | Offline stays offline, and which sign-ins the code may touch |
| `macos-update.sh`, `macos-dmg.sh` | The Mac update helper, and building the disk image. Only the release workflow runs them |

## Package a build

```sh
cargo run --bin package
```

This makes a release build for the system you are on and puts it in `dist/`:

| System | Result |
| --- | --- |
| Windows | `Token Usage-windows/`, with the app and the `usage` command |
| macOS | `Token Usage.app`, and the `usage` command beside it |
| Linux | `token-usage-linux/` and the same as a `.tar.gz`. Its `install.sh` installs for the current user, with the command named `token-usage-cli` |

The Mac app is ad-hoc signed, so no Apple Developer account is needed. macOS asks for approval the first time it is opened, as the [README](../README.md#install) describes.

## Publishing a release

1. On GitHub, open **Actions → Release → Run workflow** and select `main`.
2. Choose a `patch`, `minor` or `major` version bump, then run it.

`finish` is for one case only: an earlier run committed the version but did not publish it. It builds and publishes the current version.

### What the workflow does

These jobs run side by side, from the commit you started on:

- **Tests** on Linux and Windows. Linux also checks formatting and the license notices, and runs Clippy.
- **Windows build** of `token-usage-X.Y.Z.exe`.
- **Mac tests and build** of `token-usage-X.Y.Z.dmg`, for Apple silicon. This also tests the update helper, and checks that the disk image opens.

Publishing then happens in two steps:

1. **Windows**, once the Linux and Windows tests and the Windows build have passed. It does not wait for the Mac. The version is committed to `Cargo.toml` and `Cargo.lock`, merged with anything pushed in the meantime. The release goes out with the `vX.Y.Z` tag, and its notes say that the macOS build is pending.
2. **macOS**, once the Mac job has passed too. The disk image is added to the same release, with the first-launch instructions in its notes.

Each download is also uploaded without a version in its name, as `token-usage.exe` and `token-usage.dmg`, for app versions that look for that name.

The workflow pushes the version commit itself, so branch rules must allow that.

### If something fails

| What failed | What to do |
| --- | --- |
| A Linux or Windows test, or the Windows build | Nothing was committed or published. Fix it and start the workflow again. |
| Publishing Windows | Use **Re-run failed jobs** within a day, while the EXE is kept. After that, choose `finish` if the version was committed, or the same bump again if it was not. |
| The Mac job, or adding its files | Use **Re-run failed jobs**. The built DMG is kept for 7 days. |

The Windows release may already be out when the Mac part fails. `finish` cannot help then, because it refuses a version that is already released. A re-run uses the same commit, so if the code needs a fix, publish a new version.

## Install, update and startup

### Windows install

`src/install.rs` runs first each time the app starts. A release build started from anywhere else, except by `cargo run`, installs itself to `%LOCALAPPDATA%\Token Usage\token-usage.exe`, adds a Start menu shortcut, starts the installed copy and exits. If the installed copy is running, it is closed first. If it is a newer version, it is kept and opened instead.

The folder holds only the program and `Licenses.txt`. Settings are kept apart, in the [data folder](ARCHITECTURE.md#files-the-app-writes).

### Updates

`src/update.rs` looks for the latest stable GitHub release when the app starts and once a day after that. A failed check is repeated after 30 minutes. This covers Windows x64 and Apple silicon Macs. Other builds and the `usage` command never check.

- **Offering:** nothing is downloaded until someone chooses **Update now**. **Delay** puts that version off until the next launch. A Mac is offered a version only once its disk image is in the release.
- **Checking the download:** its size and SHA-256 must match what GitHub lists, or nothing is changed.
- **Replacing:** the app exits, and a helper script replaces it and opens it again. If the new copy cannot be put in place, the previous one is put back.
- **When it cannot be replaced**, for example because its folder is read-only, the downloaded EXE or DMG is opened instead. A Mac app that still runs from its disk image is such a case.

On a Mac, if the previous app cannot be put back either, it stays in a folder named `Token Usage.app.update-*` beside where the app was.

### Opening at startup

`src/startup.rs` puts the app on the system's own list for the current user. The switch in Settings reads that list, so `settings.json` has no copy.

| System | Entry |
| --- | --- |
| Windows | `Token Usage` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| macOS | `~/Library/LaunchAgents/dev.chirag.token-usage.startup.plist` |
| Linux | `~/.config/autostart/token-usage.desktop` |

The entry starts the app with `--tray`. The window stays hidden, and the first checks wait 30 seconds for the network. If the app was moved, the entry is corrected the next time it is opened.

## Generated files

Commit these together with the change that made them necessary. A normal build only reads them.

### License notices

`docs/licenses/THIRD-PARTY.txt` holds the notices of the packages, icons and font inside the app. After changing `Cargo.lock`, write it again with Python 3.10 or later:

```sh
python3 scripts/third-party-notices.py
```

The release stops if the file is out of date. `src/licenses.rs` joins it with `LICENSE` into the `Licenses.txt` that goes along with every copy of the app.

### Icons

The artwork is `assets/AppIcon.svg` for the app, and `glyph.svg` and `alert.svg` in `assets/tray/` for the tray. The alert one adds the warning dot. After changing any of them, make the other sizes and formats again. This needs Node.js and the `sharp` package:

```sh
node scripts/generate-icons.cjs
```
