<div align="center">

<img src="assets/AppIcon.svg" width="80" height="80" alt="">

# Token Usage

**See what is left of your AI coding limits, and what your usage costs, in one desktop app.**

Claude Code · ChatGPT / Codex · Cursor · Kiro · Antigravity · OpenCode

[**Download for Windows or macOS**](https://github.com/ChiragVijay/token-usage/releases/latest)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/limits-dark.png">
  <img src="docs/images/limits-light.png" alt="The Limits page: a band for each tool shows how much is left and whether it lasts until the reset">
</picture>

## Features

- **Limits:** what is left for each tool, when it resets, and whether it will last at your pace.
- **Cost and tokens:** totals by day, tool, model and project.
- **Activity:** search and filter your history, and export it as CSV.
- **Tray:** click the icon to check your limits in the quick view, without opening the window. Right-click it for the menu.
- **Alerts:** get a notification when a weekly or monthly limit is set to run out early, and when it resets. Off until you turn them on in **Settings**.
- **Privacy mode:** hide amounts and project names on screen. Exports keep the real values.

![The Cost page: a column for each day, and a band for each tool's share](docs/images/cost-dark.png)

*Screenshots show sample data.*

## Install

| System | How to install |
| --- | --- |
| **Windows** (x64) | Download the `.exe` from the [latest release](https://github.com/ChiragVijay/token-usage/releases/latest) and run it. It needs no administrator access. |
| **macOS 13 or later** (Apple silicon) | Download the `.dmg` from the [latest release](https://github.com/ChiragVijay/token-usage/releases/latest), open it, and drag **Token Usage** into **Applications**. |
| **Linux** (x64) | [Build it from source](#build-from-source). |

The Mac app is not notarized by Apple. If macOS blocks it, go to **System Settings → Privacy & Security → Open Anyway**. Only do this for a download you trust.

Then open Token Usage. It finds the tools you use and the history they keep on your computer. Limits appear for the tools you are signed in to. On Windows and macOS it tells you when there is a new version, and installs it only when you choose **Update now**.

<details>
<summary><strong>Remove the app</strong></summary>

<br>

Turn off **Settings → Open at startup** if you use it, quit from the tray, then delete the program. On Windows it is in `%LOCALAPPDATA%\Token Usage`.

</details>

## Supported tools

| Tool | Limits come from | History comes from |
| --- | --- | --- |
| Claude Code | The `claude` command, 2.1.317 or later | Files on your computer |
| ChatGPT / Codex | The `codex` command, or the copy inside OpenAI's Mac apps | Files on your computer |
| Cursor | Your Cursor account | Your Cursor account, or a CSV you import |
| Kiro | The `kiro-cli` command, or the credits the Kiro app last showed | Not available. Kiro reports credits, not tokens |
| Antigravity | The `agy` command | Files on your computer |
| OpenCode | Your OpenCode Go key | Files on your computer |

Checking limits never asks a model or uses up your allowance.

Cursor has not documented or approved its account services for use by other apps. If you would rather not use them, turn Cursor off in **Settings**.

## Privacy and costs

- **Your data stays with you.** History and settings are kept on your computer. There is no telemetry, and prompts and conversations are never uploaded.
- **Only two saved sign-ins are used.** They are Cursor's and your OpenCode Go key, and each is sent only to its own company.
- **The network is for checks.** The app looks up your limits, your Cursor history, model prices and new versions. Turning off **Online checks** stops all but the version check.
- **Costs are not your bill.** They are the amounts your tools report, or estimates at public API prices. A model with no known price shows `-`.

## Build from source

You need Rust 1.100.1, which `mise install` sets up, and the build tools for your system:

- **Windows:** Visual Studio C++ Build Tools and a Windows SDK.
- **macOS:** the Xcode command-line tools.
- **Linux** (Debian or Ubuntu):

  ```sh
  sudo apt-get install libglib2.0-dev libxkbcommon-x11-dev \
    libwayland-dev libvulkan-dev libfontconfig-dev libssl-dev libxcb1-dev
  ```

Run the app:

```sh
cargo run --release
```

To install it on Linux, package it and run the installer. The tray icon needs a desktop that supports StatusNotifierItem icons, such as KDE Plasma. On GNOME, that takes the AppIndicator extension, and a double-click opens the quick view because a single click opens the menu.

```sh
cargo run --release --bin package
dist/token-usage-linux/install.sh
```

There is also a `usage` command that prints a report as text or JSON. `--help` lists its options.

```sh
cargo run --release --no-default-features --bin usage -- --online --period 7d --json
```

To work on the code, start with [Architecture](docs/ARCHITECTURE.md) and [Development and releases](docs/DEVELOPMENT.md).

## Credits

Built with [GPUI](https://gpui.rs/) and [gpui-component](https://github.com/longbridge/gpui-kit). Integrations and design draw on [OpenUsage](https://github.com/robinebers/openusage), its [Windows fork](https://github.com/mesomya/openusage-windows), [ai-usagebar](https://github.com/akitaonrails/ai-usagebar), and [t3code](https://github.com/pingdotgg/t3code). History formats were checked against [ccusage](https://github.com/ccusage/ccusage) and [CodexBar](https://github.com/steipete/CodexBar). Provider icons come from OpenUsage and its Windows fork.

## License

[MIT](LICENSE). The software inside the app keeps its own licenses, listed in the [third-party notices](docs/licenses/THIRD-PARTY.txt).
