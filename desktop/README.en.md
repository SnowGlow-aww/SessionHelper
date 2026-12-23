# Sessions Helper for Windows and Linux

The Windows and Linux version of [Sessions Helper](../README.en.md), a macOS menu bar app. It shows the sessions, performance, and usage of the coding agents on your computer, alerts you when a session needs attention, and can be viewed from your phone.

[简体中文](README.md)

## Requirements

- Windows 10 22H2 or later, x86_64. WebView2 is required; most computers already have it, and the installer downloads it if missing
- Linux, x86_64, kernel 5.3 or later, WebKitGTK 4.1 (2.44 or later): Ubuntu 22.04, Debian 12, Fedora 38 and later, and similar
- GNOME needs the [AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/) to show the icon in the top bar. Without an icon, closing the main window minimizes it instead

## Install

Get it from the [download page](https://sakimizuki.accr.cc/web/en.html): `.exe` (installs for the current user, no administrator rights needed) or `.msi` for Windows, `.deb` for Debian and Ubuntu, and `.AppImage` for other distributions.

The packages aren’t code-signed, so your system will warn about an unknown source:

- **Windows**: The browser may say the file isn’t commonly downloaded. On first launch, SmartScreen shows “Windows protected your PC”; Run anyway appears after you click More info. With the `.msi`, the administrator prompt shows “Unknown publisher”. Computers with Smart App Control turned on block the app outright, with no way to allow it individually, so the app can’t be used there
- The app reads information about other processes, so security software may flag it. Download only from the download page, and compare the SHA-256 listed there
- **Linux**: Make the `.AppImage` executable first (`chmod +x`); some systems also need FUSE 2. Installing the `.deb` from a graphical software center shows a third-party notice
- To verify the app yourself, build it from source as described below

We don’t recommend turning off your system’s protection for this.

## Updates

The app checks for updates two minutes after it starts and every six hours after that. In Settings › General you can choose Install Automatically (the default), Alert Only, or Off, check manually, and see what’s new.

| Installed with | With Install Automatically |
| --- | --- |
| `.exe` | Updates in the background; no administrator rights needed |
| `.AppImage` | Replaces the file in the background. If the file or its folder can’t be written to, the app only alerts you |
| `.msi`, `.deb` | Only alerts you. Click Update Now and the system asks for administrator permission |
| Running the built program directly, without a package | How it was installed can’t be determined, so the app only alerts you |

Automatic installation waits until the panel and windows are closed and no process is paused, then restarts the app in the background. Downloads must pass signature and SHA-256 checks. If the new version doesn’t start, the previous one is restored for the `.exe` and the `.AppImage`. A version that fails three times isn’t tried again; the app alerts you instead.

Checking for updates only contacts `sakimizuki.accr.cc`, and nothing is sent along. Packages you build and install yourself are also updated to the version on the download page; switch to Alert Only or Off if you don’t want that.

## Differences from the macOS version

- The tray icon shows a single number (sessions needing attention, otherwise running sessions); the rest is in its tooltip. GNOME can show text next to the icon
- On Windows, ending a process can’t ask it to quit first. It ends immediately, and unsaved results are lost
- By default it only alerts you. Pausing and automatic actions can be turned on in Settings and need Windows 11 or Linux; on Windows 10 it only alerts you and you can end a process yourself. This part has been checked against real processes on GitHub’s test machines, but not yet over everyday use
- Backups have no default location; choose a folder first. Backups use the same format as the macOS version, so either can restore the other’s from a synced folder
- Phone access uses a fixed name, `sessions-xxxx.local`, unrelated to the computer’s name
- Sessions inside WSL aren’t supported yet

Settings can be imported from and exported to the macOS version.

## Command line

| Command | Purpose |
| --- | --- |
| `sessions-helper --background` | Start without opening a window, as when launched at login |
| `sessions-helper --quit` | Quit the running app and resume paused processes; returns after it has quit |
| `sessions-helper --add-phone <folder> [minutes]` | Turn on phone access and save the certificate, QR codes, and instructions to the folder, for when you’re away from the computer |
| `sessions-helper --import-cc-switch` | Import usage, prices, and display settings from CC Switch; quit the app first |
| `sessions-helper --json` | Print the result of one scan for troubleshooting. It includes session names, so check it before sharing |

On Windows, the program is at `%LOCALAPPDATA%\Sessions Helper\sessions-helper.exe`. It’s a graphical program, so terminals don’t wait for it; to wait, use `start /wait "" "%LOCALAPPDATA%\Sessions Helper\sessions-helper.exe" --quit`.

## Data

Kept in `%LOCALAPPDATA%\org.sessionshelper.desktop\data` on Windows and `~/.local/share/org.sessionshelper.desktop/data` on Linux. It’s kept by default when you uninstall. During an update, its `update` folder holds the downloaded package and the previous program; both are deleted afterwards. The tools’ records are only read, never changed; network use and privacy are the same as in the macOS version.

When you restore a backup, your previous data moves to a folder there whose name begins with “恢复前” (“before restore”). Delete it once you no longer need it.

Warnings and errors are written to `log.txt` there to help with troubleshooting. It contains file paths, so check it before sharing.

## Build from source

You need [Rust](https://rustup.rs) 1.94 or later and Node.js 24.15 or later; also the C++ build tools for Visual Studio on Windows, or `libwebkit2gtk-4.1-dev`, `librsvg2-dev`, and `patchelf` on Linux.

```sh
cd desktop
npm ci --ignore-scripts
npm run tauri -- build        # packages are in src-tauri/target/release/bundle/
```

For development:

```sh
npm run dev                   # view the interface in a browser with made-up data; see the top of src/api/demo.ts
npm run tauri -- dev          # run the app
npm test && npm run check
cargo test --manifest-path src-tauri/Cargo.toml
```

`scripts/update-test.mjs` tests updating from end to end. It installs and removes the app, so it only runs in CI. `sessions-helper --demo` uses made-up data and reads or writes no files. `sessions-helper --shot <folder>` captures each page listed in [scripts/scenes.json](scripts/scenes.json), on Windows and Linux only.

See [DESIGN.md](DESIGN.md) (in Chinese) for the structure and conventions.

## License

[Apache License 2.0](../LICENSE). See [THIRD-PARTY.md](../THIRD-PARTY.md) for third-party code and assets, and [LICENSES.txt](LICENSES.txt) for the bundled dependencies.
