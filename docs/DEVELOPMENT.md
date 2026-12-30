# Development and releases

## Updates

On Windows x64 and Apple Silicon Macs, the desktop app checks the latest stable GitHub release when it starts and once a day while it runs, also from the tray. A check that fails is repeated after 30 minutes. A newer version offers **Update now** or **Delay**. Downloads and installation begin only when you choose **Update now**; the app then exits so a helper can replace it and relaunch it. **Delay** dismisses that version until the next launch; a version newer than the delayed one is still offered. You can also use **Settings → About → Check for updates**.

On Windows, **Update now** replaces the per-user install at `%LOCALAPPDATA%\Token Usage\token-usage.exe` and relaunches it. That folder is only the program and `Licenses.txt`, which the installed app writes when it starts. Settings stay in `%LOCALAPPDATA%\token-usage`. On macOS, copy the app out of the DMG before updating. If the installed copy cannot be replaced, the downloaded EXE or DMG is opened for manual installation. Mac replacement prepares the new app on the installation volume and keeps the previous app until replacement succeeds. A failed replacement restores the previous app; if restoration also fails, its backup remains in a folder named `Token Usage.app.update-*` beside the installation.

Intel Mac builds and other architectures do not receive automatic updates. The CLI does not check for app updates.

Settings and cache live in `%LOCALAPPDATA%/token-usage` on Windows or `~/Library/Application Support/token-usage` on macOS. `TOKEN_USAGE_DATA_DIR` overrides that location.

## Alerts and startup

`src/alerts.rs` decides what is worth a notification and remembers it in `alerts.json` in the data folder, so a restart does not repeat it. `src/ui/notify.rs` shows it: a toast on Windows, the notification center on macOS (only from the app bundle), and the desktop's D-Bus service on Linux.

A tool is announced once per limit period, when its weekly or monthly limit is set to run out early. That is the same case that puts a dot on the tray icon. The reset is announced after that. Five-hour limits and close calls stay quiet. In privacy mode, a notification does not name the tool.

`src/startup.rs` puts the app on the system's own per-user list, which is also where the switch in Settings reads its state. There is no copy in `settings.json`.

| System | Entry |
| --- | --- |
| Windows | `Token Usage` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| macOS | `~/Library/LaunchAgents/dev.chirag.token-usage.startup.plist` |
| Linux | `~/.config/autostart/token-usage.desktop` |

The entry starts the app with `--tray`: the window stays hidden, and the first checks wait 30 seconds for the network. If the app was moved, the entry is corrected the next time it is opened.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo run --bin package
```

Packaging creates a release build in `dist/` for the current platform. The macOS app is ad-hoc signed; the DMG container is unsigned. No Apple Developer credentials are needed. See the [README installation notes](../README.md#install) for first-launch approval.

## App icons

The green gauge artwork lives in `assets/AppIcon.svg`; `assets/tray/glyph.svg` and `assets/tray/alert.svg` are the monochrome tray marks (the alert one adds a dot when an allowance will run out before it resets). Run `node scripts/generate-icons.cjs` with the `sharp` package available to regenerate the PNG, multi-size Windows ICO, macOS ICNS, and tray RGBA assets. Commit the generated assets with artwork changes. Builds do not require Node.js.

## Licenses

`LICENSE` covers the app. `docs/licenses/THIRD-PARTY.txt` holds the notices of the packages, icons and font inside it. After changing `Cargo.lock`, write it again with Python 3.10 or later and commit it:

```sh
python3 scripts/third-party-notices.py
```

The release stops if the file is out of date. `src/licenses.rs` puts both into one `Licenses.txt`: beside the installed program on Windows, in the app's `Contents/Resources` on macOS, and in the Linux folder.

## Font

The app ships Figtree (`assets/fonts`, SIL Open Font License in `docs/licenses/Figtree-OFL.txt`) in the three weights it uses, so the window looks the same on every system. Letters Figtree does not have fall back to the system font.

## Publishing a release

The **Release** workflow is the only one. Pushes and pull requests start no checks, so run the commands under [Development](#development) before you push.

1. Open **Actions → Release → Run workflow** and select `main`.
2. Choose a `patch`, `minor`, or `major` version bump. Choose `finish` only when an earlier run committed the version and did not publish it; it builds and publishes the current version.
3. Run the workflow. These jobs run side by side from the commit you started it on, with the new version set in each build:
   - The tests run on Linux and Windows. Linux also checks formatting and the license notices, and runs Clippy.
   - The Windows job builds `token-usage-X.Y.Z.exe`.
   - The Apple Silicon Mac job runs the tests on macOS, tests the update helper, builds the app, checks that it is ARM64, and builds `token-usage-X.Y.Z.dmg`. It then verifies and mounts the disk image. The app is ad-hoc signed; the DMG container is unsigned.
4. When the Linux and Windows tests and the Windows build have passed, the publish job goes ahead without waiting for the Mac job. It commits the version to `Cargo.toml` and `Cargo.lock` on the selected branch, together with anything pushed in the meantime. It uploads the EXE to a draft release, plus an identical `token-usage.exe` for updaters that require a fixed filename. Then it publishes the release, which creates the `vX.Y.Z` tag, so desktop update checks can discover it. The release notes say that the macOS build is pending.
5. When the Mac job has passed too, the last job adds the DMG and an identical `token-usage.dmg` to that release, and puts the macOS first-launch instructions in its notes.

What to do when something fails depends on the part:

- **A Linux or Windows test, or the Windows build:** nothing is committed or published. Fix it and start the workflow again.
- **The Windows publish job:** use **Re-run failed jobs** within a day, while the EXE is kept. After that, choose `finish` if the version was committed, whether or not the draft is there. If it was not, start the workflow again with the same bump.
- **The Mac job, or adding its files:** the Windows release may already be out. Use **Re-run failed jobs**; the built DMG is kept for 7 days. `finish` does not work here, because it refuses a version that is already released. A re-run uses the same commit, so if the code needs a fix, publish a new version.

The workflow needs permission to push the version commit and write releases; branch rules must allow that push.
