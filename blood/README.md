# Token Usage in Blood

The same app as in `src`, written in [Blood](https://blood-lang.org) 0.0.24 to compare the two. The app people install is still the Rust one. Windows and Linux only.

- `core`: history, limits, prices, forecasts, settings, alerts and updates. `core/native` is the C for what Blood has no safe way to do yet: the tray, notifications, the registry, file dialogs, SQLite and HTTPS.
- `app`: the window and the quick view.
- `cli`: the `usage` program.
- `bench`: a made-up history, and the programs that time both apps.

## Build on Windows

Needs Blood 0.0.24 and LLVM's clang, both on the `PATH`.

```powershell
cd blood
.\scripts\windows-build.ps1
```

`out\usage.exe` can be run at once. **Starting `out\token-usage.exe` replaces an installed Token Usage**, the same as starting a downloaded release does.

## Compare with the Rust version

```powershell
cargo build --release
cd blood
.\scripts\windows-build.ps1
.\scripts\windows-compare.ps1          # reading histories with both `usage` programs
.\scripts\windows-compare.ps1 -Window  # also opens and uses both windows
```

Both get folders of their own under `out`, so your settings and history stay as they are. With `-Window`, quit Token Usage in the tray first and leave the mouse and keyboard alone for about ten minutes. The installed copy is moved aside and put back at the end.
