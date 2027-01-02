# Architecture

How Token Usage fits together, for someone opening the code for the first time. [Development and releases](DEVELOPMENT.md) covers building, testing and publishing it.

- [The short version](#the-short-version)
- [Where things are](#where-things-are)
- [The data](#the-data)
- [What happens in a refresh](#what-happens-in-a-refresh)
- [From records to numbers](#from-records-to-numbers)
- [The interface](#the-interface)
- [Files the app writes](#files-the-app-writes)
- [Before you change something](#before-you-change-something)

## The short version

The app answers two questions about six AI tools, from two separate places:

- **How much of each limit is left?** This comes from the provider, mostly through its own command-line tool.
- **What does the usage add up to?** This comes from the history files that the tools keep on this computer. Cursor is the exception: its history comes from its account service or a CSV export.

A refresh gathers both into one `Snapshot`. The window, the tray, the alerts and the command-line report all read that snapshot.

```mermaid
flowchart LR
    tools["Provider tools and services"] -->|limits| collect
    files["History files on this computer"] -->|token records| collect
    collect["providers::collect_with"] --> snapshot["Snapshot"]
    snapshot <--> db[("usage.db")]
    snapshot --> analytics["analytics: totals and charts"]
    prices["pricing: public rates"] --> analytics
    snapshot --> runway["runway: will it last?"]
    analytics --> screen["Window and quick view"]
    analytics --> cli["usage command"]
    runway --> screen
    runway --> notices["Alerts and tray dot"]
```

## Where things are

The crate is a library with three programs on top. The library never depends on the interface, so `--no-default-features` builds the `usage` command without GPUI.

| Path | What it holds |
| --- | --- |
| `src/main.rs` | The desktop app: starts GPUI and opens the window |
| `src/ui/` | Everything drawn on screen, the tray, and notifications. Part of the desktop program, not the library |
| `src/bin/usage.rs` | The `usage` command, with text or JSON output |
| `src/bin/package.rs` | Packages a build into `dist/` |
| `src/model.rs` | The shared types: `Provider`, `UsageRecord`, `LimitWindow`, `ProviderStatus`, `Snapshot` |
| `src/providers/` | Finding the tools, asking for limits, reading history |
| `src/analytics.rs`, `src/pricing.rs` | Totals, chart buckets, CSV export, and cost estimates |
| `src/runway.rs`, `src/alerts.rs` | Whether a limit lasts until its reset, and what is worth a notification |
| `src/config.rs`, `src/store.rs`, `src/storage.rs` | Settings, the database, and safe file writes |
| `src/connections.rs` | The rules behind the list of tools in Settings |
| `src/install.rs`, `src/update.rs`, `src/startup.rs` | Windows install, app updates, and opening at startup |

## The data

`Snapshot` in `src/model.rs` is the center of the app. It holds two lists:

- **`records`**: one `UsageRecord` for each piece of usage, with its time, model, session, project and tokens. `reported_cost` is set only when the provider named an amount.
- **`providers`**: one `ProviderStatus` for each tool, with its plan, its `LimitWindow`s, and when they were read. `stale` marks limits from an older check.

Kiro has limits but no records, because it reports credits and not tokens.

Two details matter when you add up tokens:

- `input` never includes cached tokens. Some source files do include them, so each reader converts.
- `cache_write_1h` is a part of `cache_write`, not an extra amount.

## What happens in a refresh

`collect_with` in `src/providers/mod.rs` runs the whole refresh. It starts from the previous snapshot and starts up to two threads for each tool that is switched on:

1. **Limits**, through `live::fetch`. This is skipped when online checks are off, or when there is no sign of the tool.
2. **History**, through `scan_local`.

Results are merged as they arrive, and each one is passed to a `progress` callback. Limits therefore show up without waiting for a long history to be read. The finished snapshot is saved once, at the end.

One tool failing does not stop the others. The error text goes into that tool's `detail`, and its older limits stay, marked `stale`.

Data that could belong to another account is not kept:

- **Limits** are cleared when the tool turns out to be signed out (`tool::SignedOut`), or when the OpenCode key is gone or different.
- **Cursor's account history** is dropped when a different Cursor account answers.

### Limits

`src/providers/live.rs` hands each tool to its own file, which returns a `LiveData`.

| Tool | Code | How it asks |
| --- | --- | --- |
| Codex | `codex.rs` | Runs `codex app-server` |
| Claude Code | `claude.rs` | Runs `claude -p /usage` |
| Kiro | `kiro/` | Runs `kiro-cli`, or reads the credits the Kiro app saved |
| Antigravity | `antigravity/` | Runs `agy` |
| OpenCode Go | `opencode/` | Calls OpenCode's usage address with the Go key |
| Cursor | `cursor.rs`, `cursor/auth.rs` | Calls Cursor's services with the saved sign-in |

The first four go through `src/providers/tool.rs`. It finds the program, runs it in an empty folder, and stops it when the time limit passes. The provider's tool keeps its own sign-in, and the app never reads it. A test in `tests/privacy.rs` guards that: it fails if the source mentions certain private sign-ins or addresses.

Two of them are not asked on every refresh:

- **`kiro-cli`** is asked at most every 15 minutes, because each report leaves an empty chat in Kiro.
- **`agy`** is left alone for 15 minutes after it fails, because it takes long to say so. A refresh that someone asks for tries it anyway.

#### Cursor

Cursor has not documented or approved its account services for other apps.

- **Sign-in:** `CURSOR_AUTH_TOKEN` or `CURSOR_ACCESS_TOKEN` is used alone when set. Otherwise the app tries the command line's sign-in, then the desktop app's when that one is missing or refused. An encrypted desktop sign-in can be read only on Windows, by the same Windows user. On macOS and Linux, sign in with the Cursor command line or set one of the variables.
- **Limits:** new plans have one shared weekly allowance, and third-party models are paid usage on top of it. Legacy plans have monthly pools for Cursor's own models and for other models, and can have a weekly one for Grok Bot.
- **Costs:** the amounts Cursor reports win. The Cursor prices written in `src/pricing.rs` cover Composer 2.5 and Grok 4.5 to 4.7, with their fast variants, when an amount is missing.

### History

`src/providers/scan.rs` decides which files to read and what to do when one cannot be read. The formats are parsed in `history.rs` (Codex and Claude JSONL, and Cursor CSV), `opencode/history.rs` and `antigravity/history.rs` (SQLite databases).

- **The tools' own files are never changed.** Databases are opened read-only, through `local::database` or the same SQLite setting.
- **Unchanged files are not read again.** Parsed records are cached by path, size and modification time. For a database, its `-wal` file counts too, since new rows land there first. Cursor CSVs, the Codex usage inside OpenCode, and files with lines that could not be read are read each time.
- **Usage of deleted files is kept.** Claude Code deletes its sessions after 30 days by default. Codex, Claude Code and Antigravity write a file for each session, so `scan::deleted_files` adds the saved records of files that are gone. They go through the same checks for copies as the others, so a moved file counts once. They are dropped a year after the file's last record, or hidden when their folder is removed in Settings.
- **OpenCode is the exception.** It keeps everything in one database. When that is deleted, its saved records go too, unless its folder is only out of reach (`local::deleted`).
- **The same usage counts once.** Tools copy lines when a session is resumed or forked. Record IDs are built so that copies get the same ID, and the fullest copy wins. Forked Codex sessions have new IDs, so `remove_copied_usage` drops the lines that repeat the parent.
- **A bad file does not erase its usage.** The records it gave last time are kept, and a notice says that something could not be read.

OpenCode's databases feed two tools. Messages through OpenCode's own services count as OpenCode, and messages through a ChatGPT sign-in count as Codex. Usage of other providers inside OpenCode is not counted.

## From records to numbers

**Totals.** `analytics::analyze` adds up the records in a period, by tool, by model and by chart bucket. `analytics::insights` does it by project. "Today" and the 7, 30 and 90 day periods start at local midnight. Only the command's `2h` and `24h` count back from now.

**Costs.** `analytics::record_cost` decides what a record cost. A reported amount always wins. Otherwise `pricing::estimate` uses LiteLLM's public price table, downloaded again once it is a day old, plus a few Cursor prices written in the code. A model with no known price gives `None`, which the window shows as `-` and never as $0.

**Forecasts.** `runway::forecast` takes the average pace since a limit window began and works out whether it runs out before the reset. `runway::binding` picks the one limit that decides for a tool, leaving out windows of a day or less. The bands on the main page, the dot on the tray icon and the alerts all use these two functions, so they agree with each other.

**Alerts.** `src/alerts.rs` announces a tool once per limit period, when the limit that decides is set to run out early. After that it announces the reset. Five-hour limits and close calls stay quiet. What was announced is kept in `alerts.json`, so a restart does not repeat it.

## The interface

`Dashboard` in `src/ui/mod.rs` holds all of the interface's state. The pages are `impl Dashboard` blocks in other files.

| File in `src/ui/` | What it draws or does |
| --- | --- |
| `usage.rs`, `columns.rs` | The main page: bands for limits, cost and tokens, and the chart |
| `activity.rs`, `table.rs` | The Activity page and its sorting and filters |
| `settings.rs` | The Settings page |
| `pocket.rs`, `tray.rs` | The quick view and the tray icon |
| `outlook.rs` | The wording about limits, with no drawing, so tests can check it |
| `derived.rs` | Calculations that are kept until their inputs change |
| `theme.rs`, `controls.rs`, `views.rs` | Colors, sizes, fonts, and shared pieces |
| `window.rs`, `notify.rs` | Window handling and notifications for each system |

- **A click becomes a `UiAction`**, and `Dashboard::perform` carries it out. The tray menu and nearly all keyboard shortcuts go the same way.
- **Slow work stays off the interface thread.** A background thread sends a `RefreshMsg` through the `Inbox`, which wakes the window, and `drain` applies it.
- **`housekeep` runs once a second** for things that depend on time: the next refresh, the daily update check, alerts, and saving the window's position.
- **Drawing does not add up the history.** `render` runs often, so it only reads finished values from `derived.rs`. When the history, the period or a filter changes, the value is worked out again in the background and the old one stays on screen until then.
- **Closing the window hides it** while the tray icon is there, and the app goes on refreshing. The quick view is a second small window that draws from the same `Dashboard`.
- **A left click on the tray icon opens the quick view, and a right click opens the menu.** A Linux desktop can decide otherwise: GNOME's AppIndicator extension opens the menu on a single click and the quick view on a double click.
- **On macOS, closing the window hides the whole app.** Unhiding it brings back every window it had, so `window::unhide_without` takes the main one off the screen before the quick view opens. The quick view does not make the app active, which would bring the main window forward too.

`notify.rs` shows a toast on Windows, uses the notification center on macOS (only from the app bundle), and the desktop's D-Bus service on Linux. In privacy mode, a notification does not name the tool.

The app ships its font, Figtree, so the window looks the same on every system. Letters that Figtree does not have come from the system font.

On Windows, `window::follow_screens` handles screen changes before GPUI does. Otherwise GPUI would show a hidden window whenever its screen goes away or comes back. If that screen is still gone when the window is opened, the window moves to another one.

## Files the app writes

Everything is in one data folder, which `config::data_dir` picks: `%LOCALAPPDATA%\token-usage` on Windows, `~/Library/Application Support/token-usage` on macOS, and usually `~/.local/share/token-usage` on Linux. The desktop app uses `token-usage-development` in the same place when it is [a build from `cargo run`](DEVELOPMENT.md#set-up-and-check).

| File | Contents |
| --- | --- |
| `settings.json` | `Config`: the choices made in Settings |
| `usage.db` | The last snapshot, and the parsed records of each history file |
| `usage-model-rates.json` | The downloaded price table |
| `alerts.json` | Warnings already sent, so a restart does not repeat them |
| `window.json` | Where the window was |
| `tools/` | The empty folder that provider commands run in |
| `updates/` | Used while the app is installed or updated on Windows, and updated on macOS |
| `icon.png` | Windows only: the icon on notifications |
| `instance.lock`, `instance.sock` | Linux only: keep a second copy from opening |

`usage.db` is mostly a cache, but it is the only place with the usage of files that a tool has deleted. If it is damaged, `Store` starts a new one, and the next refresh fills it again from the files that are left. The damaged one stays beside it as `usage.db.damaged`.

The app and the `usage` command share this folder. The command never changes the settings, but a refresh it runs does update `usage.db`.

Outside the folder are the [Windows install](DEVELOPMENT.md#windows-install) with its Start menu shortcut, the [startup entry](DEVELOPMENT.md#opening-at-startup), and a registry entry for Windows notifications.

## Before you change something

- **The order of `Provider` is part of the settings file.** `settings.json` stores the tools' switches and folders as lists in that order. Add a new tool at the end, and never reorder them.
- **A changed parser needs a new database version.** Cached records are reused while a file stays the same. Raise `user_version` in `src/store.rs`, or old results remain. Set `size` to -1 in `files` there, and do not drop the table: it holds the usage of deleted files. If record IDs changed too, look at `forget_renamed_records` there.
- **Error wording has an effect.** `outlook::gap` in `src/ui/outlook.rs` reads words such as "command-line tool" and "could not" in a tool's `detail` to choose between "install it", "try again" and "sign in". Settings also recognizes some lines by their exact text, in `reported_error` in `src/connections.rs`.
- **Display privacy is applied where a value is drawn.** Use `Dashboard::money`, `number` and `count` for new figures, so they are hidden with the rest.
- **System-specific code is not compiled everywhere.** Much of the install, update, tray and notification code is behind `cfg`. A build on one system says nothing about the others.

### Adding a tool

1. Add it to `Provider` in `src/model.rs`, at the end, and raise `COUNT`. The compiler then points to most of the places that need it.
2. Say where its files are in `homes` (`src/providers/mod.rs`) and how to recognize it in `src/providers/discovery.rs`.
3. Write its adapter in `src/providers/`, then add it to `live::fetch` for limits and to `scan_local` for history.
4. Add it to `src/connections.rs`, and give it a color and a logo in `src/ui/theme.rs`.
5. Test it with small files shaped like the real ones.
