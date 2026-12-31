# ContainerUI

A desktop app for your containers. It comes in two versions: a Windows app built with WinUI 3, and a cross-platform app for Windows, macOS and Linux built with Rust and [GPUI](https://www.gpui.rs).

![ContainerUI showing two Compose projects and their containers](docs/screenshot.png)

## Features

- **Containers**: grouped by Compose project. Start, stop, restart or delete them, or take a whole project down.
- **Details**: live, searchable logs, environment variables, mounts, a file browser and the inspect JSON.
- **Terminal**: open a shell inside a running container.
- **Run**: start a container from an image, with a preview of the `docker run` command.
- **Images, volumes and networks**: browse, create, delete and clean up.
- **Engines**: Docker, Docker Desktop, Podman, Docker in WSL, Colima, OrbStack and Apple container.
- **Tray icon**: open the window, start, restart or switch the engine, and quit. Closing the window keeps the app running there.
- **Alerts**: a notification when a container stops unexpectedly.
- **Live**: lists update from the engine's events. The app can start at sign-in and start the engine for you.

The Windows app works with Docker Desktop, Podman and Docker in WSL. The cross-platform app has the tray icon on Windows and Linux. On Linux it shows in KDE, and in GNOME with the AppIndicator extension, which Ubuntu turns on by default.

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
