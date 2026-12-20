# ContainerUI

A small Windows app for working with containers. It runs in the notification area and talks to one container engine at a time:

- **Docker Desktop**
- **Podman** (a Podman machine)
- **Docker inside WSL** (for example, Docker installed in an Ubuntu distribution)

Built with WinUI 3 and .NET 10. Windows 10 (version 2004) or later. Linux containers only.

## What it does

- **Containers**, grouped by Compose project: start, stop, restart, delete, and take a whole project down.
- **Container details**: overview, logs (live, searchable, with timestamps), environment variables (secrets hidden until you ask), mounts, a file browser with upload and download, and the raw inspect JSON.
- **Open in terminal**: a shell inside the container in Windows Terminal. It tries the shells you list in Settings, in order.
- **Run a container**: image, name, ports, volumes and folders, environment variables (or import a `.env` file), network, restart policy and command, with a preview of the matching `docker run` command.
- **Images**, **Volumes** and **Networks**: browse, create, delete and clean up.
- **Restart the engine** from the title bar or the notification-area menu.
- Starts with Windows, starts the engine if it isn't running, and tells you when a container stops unexpectedly.

The lists update live from the engine's events.

## Install

Download the zip for your PC (`win-x64` or `win-arm64`) from [Releases](https://github.com/aasimkhan30/containerui/releases), extract it anywhere, and run `ContainerUI.exe`. Nothing else needs to be installed.

### Engine notes

- **Docker Desktop**: works out of the box.
- **Podman**: ContainerUI uses the machine's Docker-compatible named pipe. Starting and restarting the machine needs `podman.exe`; set its location in Settings if it isn't on your PATH.
- **Docker in WSL**: the distribution needs `socat` (`sudo apt install socat`). ContainerUI runs it as root through `wsl.exe` to reach `/var/run/docker.sock`.

## Build from source

You need the .NET 10 SDK. From the `winui` folder:

```powershell
dotnet test --project tests/ContainerUI.Core.Tests
dotnet build src/ContainerUI.App/ContainerUI.App.csproj -p:Platform=x64
```

Debug builds never add themselves to Windows startup.

## Cross-platform version (in progress)

The `gpui` folder holds a rewrite in Rust with [GPUI](https://www.gpui.rs) and GPUI Kit, for Windows, macOS and Linux. It covers containers (with logs, files, environment and inspect), images, volumes, networks, running a container and settings, and talks to Docker Desktop, Docker in WSL, Podman, Colima, OrbStack, Apple container or a plain Docker socket. It doesn't yet have the notification-area icon.

On a Mac, Apple container (macOS 26 on Apple silicon) is reached through [socktainer](https://socktainer.github.io), which serves a Docker-compatible API for it: install it with `brew install socktainer`. Its Docker API support is partial, and both projects are young, so some actions may not work there yet.

You need [rustup](https://rustup.rs); the right Rust version is installed on first build. On Linux, GPUI also needs its system libraries (see the GPUI docs). From the `gpui` folder:

```sh
cargo test -p containerui-core
cargo run -p containerui
```

While working on the UI, run [bacon](https://dystroy.org/bacon/) instead: it rebuilds and restarts the app every time you save. Install it once with `cargo install --locked bacon`, then run `bacon` in the `gpui` folder. Press `c` for clippy, `t` for tests and `q` to quit.

To build an installer, install [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) once with `cargo install --locked cargo-packager`, then run `cargo packager --release -p containerui --formats <format>`, with `nsis` on Windows, `dmg` on macOS, or `deb,appimage` on Linux. Installers land in `gpui/target/installers`. The **Installers** workflow builds all of them on every push to `main` that changes `gpui`, and attaches them to the run. They aren't signed yet, so Windows SmartScreen and macOS Gatekeeper warn before the first launch.

It keeps its settings in your config folder (`ContainerUI/settings.json`). On Windows it starts from the WinUI app's engine choices the first time.

## Project layout

- `winui/src/ContainerUI.Core`: engine connections and the Docker Engine API client, with no UI.
- `winui/src/ContainerUI.App`: the WinUI 3 app.
- `winui/tests/ContainerUI.Core.Tests`: unit tests for the core.
- `gpui/crates/core`: the Rust engine connections and API client, with no UI.
- `gpui/crates/app`: the GPUI app.

## Releases

Releases of the WinUI app are made by the **Release** workflow in the Actions tab. Only the repository owner can run it. Pick `patch`, `minor` or `major`. The workflow then:

1. Bumps `<Version>` in `winui/Directory.Build.props`.
2. Tests and publishes self-contained x64 and ARM64 builds.
3. Commits the bump, tags it `vX.Y.Z` and pushes.
4. Creates a GitHub release with both zips and generated notes.

## License

[MIT](LICENSE)
