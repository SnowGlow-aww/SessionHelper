# Sessions Helper

A dashboard for your coding agents, in the macOS menu bar: how many sessions are open, how many agents are running, which model and effort each one uses, how much memory they take, and what it all costs. A [Windows and Linux version](#windows-and-linux) lives in the system tray.

[简体中文](README.md)

![Sessions](docs/en/sessions.png)

## Features

### Sessions

- The menu bar shows how many sessions need attention and how many sessions and agents are running. You can add CPU, memory, GPU, today's cost and more
- Running agents are totaled by model and effort
- Every session is listed with its state (running, background, needs attention or idle) and its current model and effort. Click one to open it in its app
- In a Claude Code workflow, each agent appears as a small square marked as running, completed, failed, or rate limited; expand the workflow to list the agents by phase with their model, effort, and time. Subagents are shown in their hierarchy
- Agents that have produced no output for a while are marked
- Tool icons come from the installed desktop apps, including any custom icon you gave them. You can also use the built-in icons or your own pictures, and change the menu bar symbols

Model and effort are read from the requests the agents actually make, not from the options they were started with.

| Tool | Sessions | Subagents | Workflows | Automatic actions |
| --- | --- | --- | --- | --- |
| Claude Code (terminal, desktop, IDE) | ✓ | ✓ | ✓ | ✓ |
| Codex | ✓ | ✓ | — | Alerts only |
| Antigravity (`agy`, desktop, IDE) | ✓ | ✓ | — | Alerts only |
| OpenCode (1.x and 2.x) | ✓ | ✓ | — | Alerts only |
| Pi | ✓ | ✓ | — | Alerts only |
| DeepSeek Harness | ✓ | ✓ | — | Alerts only |
| FtAi (desktop, CLI) | ✓ | ✓ | — | Alerts only |
| Grok Build | ✓ | ✓ | — | Alerts only |

Some states aren’t written to a tool’s records and can only be inferred, or not known at all. In OpenCode, waiting for permission is inferred from a command marked as running that hasn’t started, so it shows about three seconds late; Pi has no permission step; commands FtAi runs in the background aren’t recorded, so the session shows as idle meanwhile, and its sessions are no longer listed after five or six idle minutes with no window showing them. Usage statistics cover more tools; see below.

Cloud sessions started from a session on this Mac are listed too. Their names and states come from the Claude desktop app's cache; when the desktop app isn't running, only the names are shown.

### Alerts

Get a notification when a session asks a question, requests permission or finishes; click it to open the session. You can also be told when a workflow finishes, when agents stop because of a limit, or when an agent goes quiet. Sounds, quiet hours and muted sessions are configurable.

### Performance & Actions

![Performance](docs/en/performance.png)

CPU, memory and GPU are measured per session, alongside the system's memory pressure. The app watches for memory that keeps growing (possible leaks), idle leftover processes, memory above a limit, critical memory pressure, runaway processes (the command has finished, yet the process keeps using the CPU and writes no files), and a GPU that stays saturated (off by default). Builds, tests and other commands a session is running are never treated as a problem, however busy they keep the CPU.

**By default it only alerts you and never touches a process.** In Settings you can choose Pause Automatically or Fully Automatic, or set each threshold and response yourself:

- Only commands run by Claude Code sessions are affected, never the sessions themselves, MCP servers or other apps
- A process is paused briefly before it is ended, and you can let it continue. If memory has recovered by then, it is not ended
- Services listening on a port are paused at most, unless their own memory keeps growing
- When memory is critical, only the largest command is handled at a time. If that doesn't help, commands that aren't growing are left alone
- The number of pauses and terminations in any half hour is capped, and you can exempt processes and sessions
- Paused processes are marked in the menu bar and on the Performance page, and resume when you quit the app

Ending a process loses its unsaved results. Keep that in mind before you turn this on.

### Usage

![Usage](docs/en/usage.png)

Totals and trends for tokens, cost, requests, cache hit rate, TPS, TTFT and time per request, broken down by model and effort, by tool or by session, with every request available for inspection. The statistics core is ported from [cc-switch](https://github.com/farion1231/cc-switch) and reads the session logs of 17 tools. Currency, exchange rates and model prices are configurable, and history can be imported from CC Switch. Costs are estimated from each model's API prices; they are not what a subscription charges you.

### Phone access

<img src="docs/en/phone.png" alt="Phone page" width="760">

Turn it on in Settings › Phone Access, and a phone on the same local network can view sessions, performance and usage in its browser, change settings, and receive notifications. It is off by default. A phone cannot act on sessions or processes directly, but it can change the settings for automatic actions.

- Encrypted with HTTPS and signed in with a passkey (face, fingerprint or screen lock). There is no password to guess
- A phone can only be added from the Mac: first the phone trusts this Mac's certificate (send it by AirDrop, or scan to download and compare the fingerprint), then it scans a code to register a passkey. A code works once and expires after ten minutes
- The certificate is made on the Mac and is valid only for this Mac's name. The key that signed it is discarded right away, so trusting it does not affect any other site
- Only connections from local network addresses are accepted. Removing a phone signs it out immediately, and every phone added triggers a notification, even during quiet hours
- Settings changed on the phone take effect on the Mac at once. Phone access itself and folder locations can only be changed on the Mac, where you can also turn off Allow Phones to Change Settings
- Notifications can go to the phone as well, even away from the local network. On iPhone, add the page to the Home Screen first, open it from there, and turn notifications on in its settings
- Away from the Mac, `SessionHelper --add-phone <folder> [minutes]` turns phone access on and saves the certificate and codes
- Passkeys require a name, so use `https://<Mac's name>.local:8443`, not an IP address. If the Mac's name changes, existing passkeys stop working until you change it back

### Appearance and backup

- The sidebar, top bar and menu bar panel use Liquid Glass (macOS 26 or later), with adjustable background strength, or none
- Several themes are built in. Change the accent color, or duplicate a theme and edit every color and the corner radius. Text sizes, panel width and what is shown are all adjustable
- Settings, usage data and the action log can be backed up regularly to iCloud Drive or another folder, and restored. Backups from several Macs are kept apart
- Settings can be exported and imported
- The interface is available in English and Simplified Chinese, following the system or set separately

## Installation

Get the app from the [download page](https://sakimizuki.accr.cc/web/en.html) or [GitHub](https://github.com/SnowGlow-aww/SessionHelper/releases/latest), unzip it, and drag it to Applications. It requires macOS 15 or later and Apple silicon. Versions 1.1.1 and earlier aren’t notarized by Apple, so their first launch is blocked; choose Open Anyway in System Settings › Privacy & Security.

To build it from source instead, you need Xcode and [Rust](https://rustup.rs) 1.89 or later:

```sh
git clone https://github.com/SnowGlow-aww/SessionHelper.git
cd SessionHelper
./build.sh
```

`build.sh` compiles and signs the app, installs it to `/Applications/Sessions Helper.app` and opens it. `./build.sh --test` runs the tests; `./build.sh --package` only creates the package.

Launch at login is off by default; turn it on in Settings › General.

### Updates

Starting with 1.1.0, the app checks for updates two minutes after it starts and every six hours after that. By default, updates are installed automatically: the download’s signature and SHA-256 are verified, and once the panel and windows are closed and no process is paused, the app is replaced and restarted. If the new version doesn’t start, or quits unexpectedly right after starting, the previous one is restored.

In Settings › General you can switch to Alert Only or Off, check manually, and see what’s new. Copies you build from source, and copies in a folder that can’t be changed, only alert you.

## Windows and Linux

![On Windows](docs/en/desktop.png)

The features and interface match the macOS version: sessions, alerts, performance, usage and pricing, phone access, themes, backup, and both languages. Settings and backups work in both directions. The source is in [desktop/](desktop/); see [its README](desktop/README.en.md) for the command line, where data is kept, and more.

Requires Windows 10 22H2 or later, or Linux with WebKitGTK 4.1 (2.44 or later) and kernel 5.3 or later. x86_64 only.

### What’s different

- The tray icon shows a single number: sessions needing attention or, if there are none, running sessions. The rest is in its tooltip. GNOME needs the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/), which can also show text next to the icon
- By default it only alerts you. Pausing and automatic actions can be turned on in Settings and need Windows 11 or Linux; on Windows 10 it only alerts you and you can end a process yourself. This part has been checked against real processes on GitHub’s test machines, but not yet over everyday use
- On Windows, a process can’t be asked to quit first. It ends immediately, and unsaved results are lost
- Backups have no default location; choose a folder first
- Phone access uses a fixed name, `sessions-xxxx.local`, unrelated to the computer’s name
- Sessions inside WSL aren’t supported yet

### Install

Get it from the [download page](https://sakimizuki.accr.cc/web/en.html) or [GitHub](https://github.com/SnowGlow-aww/SessionHelper/releases/latest): `.exe` (installs for the current user, no administrator rights needed) or `.msi` for Windows, `.deb` for Debian and Ubuntu, and `.AppImage` for other distributions (`chmod +x` first; some systems also need FUSE 2).

The packages aren’t code-signed, so your system will warn about an unknown source:

- On first launch, SmartScreen shows “Windows protected your PC”; Run anyway appears after you click More info. With the `.msi`, the administrator prompt shows “Unknown publisher”. Computers with Smart App Control turned on block the app outright, with no way to allow it individually, so it can’t be used there
- The app reads information about other processes, so security software may flag it

Download only from those two places, and compare the SHA-256 listed there. We don’t recommend turning off your system’s protection for this; to verify the app yourself, build it from source.

Starting with 0.2.0, updates work as in the macOS version and are installed automatically by default. Copies installed with the `.exe`, and the `.AppImage`, update in the background. The `.msi` and `.deb` need administrator rights, so the app only alerts you; click Update Now and the system asks for permission.

### Build from source

You need [Rust](https://rustup.rs) 1.94 or later and Node.js 24.15 or later; also the C++ build tools for Visual Studio on Windows, or `libwebkit2gtk-4.1-dev`, `librsvg2-dev` and `patchelf` on Debian and Ubuntu.

```sh
cd desktop
npm ci --ignore-scripts
npm run tauri -- build        # packages are in src-tauri/target/release/bundle/
```

## Data and privacy

- Sessions and usage are read from the records each tool keeps on this Mac. No file is changed, and no hooks are installed
- To find out which session a process belongs to, the app reads the process's environment and takes only the session identifier. Nothing else is stored or shown
- Data is kept in `~/Library/Application Support/SessionHelper`
- The names and states of cloud sessions are read from the session list in the Claude desktop app's cache. Only identifiers, names and states are taken; no credentials are read, and nothing is sent
- The app collects nothing. By default it regularly contacts `sakimizuki.accr.cc` to check for updates, and only fetches version information and the package. Starting with 1.1.3, if the download is too slow or fails, the same package is also fetched from GitHub. Nothing is sent along; the servers see only the request itself, which includes this Mac's public IP address. You can turn this off in Settings › General
- Phone access stays on the local network and is off by default. Exchange rate and model price sites are contacted only if you turn on automatic updates or update manually
- Once you turn on notifications on a phone, their content (session names, process names and so on) is encrypted on the Mac, then delivered by the push service behind the phone's browser: Apple for iPhone, Google for Chrome on Android. The push service cannot read the content, but it can tell that a notification came from SessionHelper, when it was sent, how large it is, and this Mac's public IP address. Nothing more is sent after you remove the phone, sign it out, or turn off notifications on it
- Backup is off by default. In iCloud Drive, uploading is done by the system. The usage database contains session identifiers and full paths of log files, which may include the names of project folders

## Notes

The tools' record formats are not public interfaces and may need adjusting after they update. This command prints the result of one scan, for troubleshooting:

```sh
"/Applications/Sessions Helper.app/Contents/MacOS/SessionHelper" --json
```

It contains session names and similar details. Check it before sharing.

## License

[Apache License 2.0](LICENSE). Sources and licenses of third-party code and artwork are listed in [THIRD-PARTY.md](THIRD-PARTY.md).
