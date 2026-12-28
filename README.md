<img src="assets/AppIcon.svg" width="64" height="64" alt="Token Usage icon">

# Token Usage

Track AI usage, costs, and limits in one desktop app.

Supports **ChatGPT / Codex, Claude Code, Cursor, Kiro, Antigravity, and OpenCode**. Built with Rust and GPUI. Your history stays on your device.

[Download the latest release](https://github.com/ChiragVijay/token-usage/releases/latest)

![Limits in light mode: a band for each tool shows what is left and when it runs out, with sample data](docs/images/limits-light.png)

## Install

| Platform | Download | Setup |
| --- | --- | --- |
| Windows x64 | `token-usage-X.Y.Z.exe` | Run the installer. No administrator access required. |
| macOS 13+ · Apple Silicon | `token-usage-X.Y.Z.dmg` | Open the disk image and drag **Token Usage.app** into **Applications**. |
| Linux x64 | Build from source (below) | Run `cargo run --release --bin package`, then `dist/token-usage-linux/install.sh`. |

Mac builds are not notarized. If macOS blocks the download or app, open **System Settings → Privacy & Security → Open Anyway**, then confirm. Only do this for a download you trust. Intel Mac downloads are not available.

To remove the app, turn off **Settings → Open at startup** if you use it, quit from the tray, then delete the program. On Windows it is in `%LOCALAPPDATA%\Token Usage`.

## Connect your tools

Sign in through your provider’s app or CLI, then open Token Usage. It finds the tools you use and their local history. Use **Settings** to add folders or import a Cursor CSV.

- See what is left of each tool's limit, when it runs out at your pace, and when it resets. Point at a tool for the details.
- Switch the same view to cost or tokens, by tool, model, project, and day.
- Search activity, filter results, and export CSV.
- Switch between light and dark themes, hide figures with display privacy, or check usage from the tray.
- Get a notification when a tool is set to run out before it resets, and when that limit has reset.
- Open the app at startup, in the tray. Both this and notifications are off until you turn them on in **Settings**.

Provider data varies. Kiro reports credits separately from tokens and dollars.

### Alerts

Alerts are off until you turn them on in **Settings**. They work while the app is running, with or without its window. You hear once per limit period when a tool's weekly or monthly limit is set to run out early, the same case that puts a dot on the tray icon. After that, you hear when the limit has reset. Five-hour limits and close calls stay quiet. With display privacy on, a notification does not name the tool.

macOS asks for permission when you turn them on. On Linux, your desktop needs a notification service.

### How limits are read

Token Usage asks each provider's own tool for your limits where the provider offers a way to do that, so that tool keeps its own sign-in. Cursor is the exception.

| Provider | Where limits come from |
| --- | --- |
| Claude Code | Its `/usage` report, through the `claude` command (2.1.317 or later) |
| ChatGPT / Codex | The Codex app server, through the `codex` command or the copy inside OpenAI's Mac apps |
| Kiro | The `/usage` report of `kiro-cli`, at most every 15 minutes because each one leaves an empty chat in Kiro. Without the command, the credits the Kiro app last showed |
| Antigravity | The `agy` command, once you have signed in there |
| OpenCode Go | OpenCode's documented usage address, with your Go key |
| Cursor | Cursor's account services, with your saved Cursor sign-in: the command line's, or the app's when that one has expired. This is not something Cursor documents or has approved for other apps. Importing its CSV export is the alternative for history |

None of these asks a model or uses up your allowance. Local history is read from files on this computer.

Cursor supports the shared weekly allowance on new plans and the monthly Cursor Models / Other Models pools on legacy plans. Reset times and plan names come from Cursor's account APIs. Third-party models on new plans are paid usage, not a separate included allowance. Cursor-reported event costs take priority over estimates; built-in Composer 2.5 and Grok 4.5–4.7 rates cover missing reported costs, including Fast variants.

Encrypted Cursor desktop credentials are supported on Windows under the same Windows user. On macOS and Linux, sign in with Cursor CLI or supply `CURSOR_AUTH_TOKEN` / `CURSOR_ACCESS_TOKEN` when desktop credentials are encrypted.

![Cost in dark mode: a column for each day and a band for each tool, with sample data](docs/images/cost-dark.png)

*Screenshots show sample data.*

## Privacy and costs

History and settings stay local. No telemetry; prompts and conversations are never uploaded. The only saved sign-ins this app uses to check an account are Cursor's and your OpenCode Go key, each sent only to the company it belongs to. This app never writes to a provider's files; the providers' own tools may update theirs when asked for limits.

Costs use provider-reported amounts when available, otherwise public API-rate estimates. Estimates price each request the way the API would, including one-hour cache writes, long prompts and faster processing. They exclude subscription fees and are **not your subscription bill**. Unknown prices display **-**.

Network requests check provider usage, fetch model prices, and check releases. The app checks for updates when it starts and once a day while it runs, even when provider online refresh is off; app downloads start only after you choose **Update now**. Display privacy hides on-screen figures; CSV exports retain actual values.

## Build and CLI

Install Rust **1.97.1** (`mise install`), plus Xcode command-line tools on macOS or Visual Studio C++ Build Tools and a Windows SDK on Windows.

On Linux (Debian or Ubuntu), install the GTK, tray and windowing libraries first:

```sh
sudo apt-get install libgtk-3-dev libxdo-dev libayatana-appindicator3-dev \
  libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev libssl-dev libxcb1-dev
```

The tray icon needs an AppIndicator host; on GNOME, enable the AppIndicator extension. Linux builds do not update themselves.

```sh
cargo run --release --bin token-usage
```

For a JSON usage report:

```sh
cargo run --release --no-default-features --bin usage -- --online --period 7d --json
```

Use `--offline --refresh` for local history and cached allowances. See `--help` for options.

[Development, updates, and release instructions](docs/DEVELOPMENT.md)

## Credits

Built with [GPUI](https://gpui.rs/) and [gpui-component](https://github.com/longbridge/gpui-component). Integrations and design draw on [OpenUsage](https://github.com/robinebers/openusage), its [Windows fork](https://github.com/mesomya/openusage-windows), [ai-usagebar](https://github.com/akitaonrails/ai-usagebar), and [t3code](https://github.com/pingdotgg/t3code). History formats were checked against [ccusage](https://github.com/ryoppippi/ccusage) and [CodexBar](https://github.com/steipete/CodexBar).

Provider icons come from OpenUsage and its Windows fork.

## License

Token Usage is available under the [MIT license](LICENSE). The software inside it keeps its own licenses, listed in the [third-party notices](docs/licenses/THIRD-PARTY.txt). Every build comes with both in `Licenses.txt`.
