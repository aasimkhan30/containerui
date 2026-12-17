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

You need the .NET 10 SDK.

```powershell
dotnet test --project tests/ContainerUI.Core.Tests
dotnet build src/ContainerUI.App/ContainerUI.App.csproj -p:Platform=x64
```

Debug builds never add themselves to Windows startup.

## Project layout

- `src/ContainerUI.Core`: engine connections and the Docker Engine API client, with no UI.
- `src/ContainerUI.App`: the WinUI 3 app.
- `tests/ContainerUI.Core.Tests`: unit tests for the core.

## Releases

Releases are made by the **Release** workflow in the Actions tab. Only the repository owner can run it. Pick `patch`, `minor` or `major`. The workflow then:

1. Bumps `<Version>` in `Directory.Build.props`.
2. Tests and publishes self-contained x64 and ARM64 builds.
3. Commits the bump, tags it `vX.Y.Z` and pushes.
4. Creates a GitHub release with both zips and generated notes.

## License

[MIT](LICENSE)
