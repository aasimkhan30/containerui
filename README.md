# ContainerUI

A desktop app for your containers. It comes in two versions: a Windows app built with WinUI 3, and a cross-platform app for Windows, macOS and Linux built with Rust and [GPUI](https://www.gpui.rs).

![ContainerUI listing containers from Docker Desktop and Podman in one table](docs/screenshot.png)

## Features

- **Containers**: start, stop, restart or delete them, or take a whole Compose project down.
- **Details**: live, searchable logs, environment variables, mounts, a file browser and the inspect JSON.
- **Terminal**: open a shell inside a running container.
- **Run**: start a container from an image.
- **Images, volumes and networks**: browse, create, delete and clean up.
- **Engines**: Docker, Docker Desktop, Podman, Docker in WSL, Colima, OrbStack and Apple container.
- **Tray icon**: open the window, start, restart or switch the engine, and quit. Closing the window keeps the app running there.
- **Alerts**: a notification when a container stops unexpectedly.
- **Live**: lists update from the engine's events. The app can start at sign-in and start the engine for you.

The Windows app works with Docker Desktop, Podman and Docker in WSL. It groups containers by Compose project and previews the `docker run` command.

The cross-platform app also has:

- **All engines at once**: containers, images, volumes and networks from every engine in one list. Pick an engine in the sidebar to see only its own.
- **Tables**: sort by any column header, resize columns, choose which ones to show, and search them all.
- **Image suggestions**: the Run page suggests images you have and images on Docker Hub as you type, and fills in a free port. What you type goes to Docker Hub; you can turn that off in Settings.
- **Engine updates**: it checks twice a day for a newer engine and can install it with apt, winget or Homebrew. You can turn the check off in Settings.

The cross-platform app has the tray icon on Windows and Linux. On Linux it shows in KDE, and in GNOME with the AppIndicator extension, which Ubuntu turns on by default.

## Install

Download from [Releases](https://github.com/aasimkhan30/containerui/releases):

- **Windows**: the `win-x64` or `win-arm64` zip of the Windows app (extract it and run `ContainerUI.exe`), or the cross-platform app's `setup.exe`.
- **macOS**: the `.dmg`.
- **Linux**: the `.deb`, or the `.AppImage` to run without installing.

The installers aren't signed yet, so Windows SmartScreen and macOS Gatekeeper warn before the first launch.

Docker in WSL needs `socat` in the distribution (`sudo apt install socat`). Apple container is reached through [socktainer](https://socktainer.github.io) (`brew install socktainer`).

## Build

Windows app, from `winui` with the .NET 10 SDK:

```powershell
dotnet test --project tests/ContainerUI.Core.Tests
dotnet build src/ContainerUI.App/ContainerUI.App.csproj -p:Platform=x64
```

Cross-platform app, from `gpui` with [rustup](https://rustup.rs) (on Linux, also GPUI's system libraries):

```sh
cargo test -p containerui-core
cargo run -p containerui
```

## Releases

Every push to `main` publishes a release with all the downloads above. The version is the last one with the patch number bumped. To bump the minor or major number, run the **Release** workflow from the Actions tab. To push without releasing, put `[skip release]` in the commit message.

## License

[MIT](LICENSE)
