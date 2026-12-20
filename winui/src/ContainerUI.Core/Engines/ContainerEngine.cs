using System.Diagnostics;
using ContainerUI.Core.Docker;
using ContainerUI.Core.Models;
using ContainerUI.Core.Settings;
using ContainerUI.Core.Util;

namespace ContainerUI.Core.Engines;

/// <summary>An executable and its arguments, for opening a terminal into a container.</summary>
public sealed record TerminalCommand(string FileName, IReadOnlyList<string> Arguments);

public abstract class ContainerEngine(DockerApiClient api) : IDisposable
{
    public DockerApiClient Api { get; } = api;
    public abstract EngineKind Kind { get; }
    public abstract string DisplayName { get; }
    public abstract string ConnectionDetail { get; }

    /// <summary>The CLI name used in the command preview.</summary>
    public virtual string CliName => "docker";

    public abstract Task StartAsync(CancellationToken ct);
    public abstract Task RestartAsync(CancellationToken ct);
    public abstract TerminalCommand GetTerminalCommand(string containerId, IReadOnlyList<string> shells);

    /// <summary>How the engine should see a folder on this PC when it is mounted into a container.</summary>
    public abstract string ToEngineHostPath(string windowsPath);

    /// <summary>A path Explorer can open for a path the engine reports, or null.</summary>
    public abstract string? ToWindowsPath(string enginePath);

    /// <summary>Explains why the engine can't be reached, when there is something specific to say.</summary>
    public virtual Task<string?> DiagnoseAsync(CancellationToken ct) => Task.FromResult<string?>(null);

    public void Dispose()
    {
        Api.Dispose();
        GC.SuppressFinalize(this);
    }

    protected static string[] ExecArgs(string containerId, IReadOnlyList<string> shells) =>
        ["exec", "-it", containerId, "sh", "-c", ShellCommand.BuildTryShellsScript(shells)];

    protected static async Task RunOrThrowAsync(string exe, IEnumerable<string> args, TimeSpan timeout, CancellationToken ct)
    {
        var r = await ProcessRunner.RunAsync(exe, args, timeout, ct);
        if (!r.Success)
            throw new InvalidOperationException(string.IsNullOrWhiteSpace(r.Message) ? $"{Path.GetFileName(exe)} exited with code {r.ExitCode}." : r.Message.Replace("\0", ""));
    }

    protected static string? FirstExisting(params string?[] candidates) =>
        candidates.FirstOrDefault(c => !string.IsNullOrWhiteSpace(c) && File.Exists(c));

    public static ContainerEngine Create(EngineKind kind, AppSettings settings) => kind switch
    {
        EngineKind.DockerDesktop => new DockerDesktopEngine(settings.DockerDesktop),
        EngineKind.Podman => new PodmanEngine(settings.Podman, settings.DockerDesktop),
        EngineKind.DockerWsl => new DockerWslEngine(settings.DockerWsl),
        _ => throw new ArgumentOutOfRangeException(nameof(kind)),
    };

    public static string NameOf(EngineKind kind) => kind switch
    {
        EngineKind.DockerDesktop => "Docker Desktop",
        EngineKind.Podman => "Podman",
        EngineKind.DockerWsl => "Docker in WSL",
        _ => kind.ToString(),
    };
}

public sealed class DockerDesktopEngine(DockerDesktopSettings settings) : ContainerEngine(new DockerApiClient(Transports.NamedPipe(settings.Endpoint)))
{
    private static readonly string ProgramFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);

    public override EngineKind Kind => EngineKind.DockerDesktop;
    public override string DisplayName => "Docker Desktop";
    public override string ConnectionDetail => "Named pipe " + Transports.PipeName(settings.Endpoint);

    public static string? FindCli(DockerDesktopSettings s) => FirstExisting(
        s.CliPath, ProcessRunner.FindOnPath("docker.exe"), Path.Combine(ProgramFiles, "Docker", "Docker", "resources", "bin", "docker.exe"));

    private string Cli => FindCli(settings) ?? throw new InvalidOperationException("docker.exe wasn't found. Set its location in Settings.");
    private static string DesktopExe => Path.Combine(ProgramFiles, "Docker", "Docker", "Docker Desktop.exe");

    public override async Task StartAsync(CancellationToken ct)
    {
        try
        {
            await RunOrThrowAsync(Cli, ["desktop", "start", "--detach"], TimeSpan.FromMinutes(1), ct);
        }
        catch (InvalidOperationException) when (File.Exists(DesktopExe))
        {
            // Older Docker Desktop versions have no "docker desktop" command; open the app instead.
            Process.Start(new ProcessStartInfo(DesktopExe) { UseShellExecute = true });
        }
    }

    public override async Task RestartAsync(CancellationToken ct)
    {
        try
        {
            await RunOrThrowAsync(Cli, ["desktop", "restart", "--detach"], TimeSpan.FromMinutes(1), ct);
        }
        catch (InvalidOperationException) when (File.Exists(DesktopExe))
        {
            foreach (var p in Process.GetProcessesByName("Docker Desktop"))
            {
                try { p.Kill(entireProcessTree: true); } catch { }
                p.Dispose();
            }
            await Task.Delay(TimeSpan.FromSeconds(3), ct);
            Process.Start(new ProcessStartInfo(DesktopExe) { UseShellExecute = true });
        }
    }

    public override TerminalCommand GetTerminalCommand(string containerId, IReadOnlyList<string> shells) =>
        new(Cli, ["-H", settings.Endpoint, .. ExecArgs(containerId, shells)]);

    public override string ToEngineHostPath(string windowsPath) => windowsPath;
    public override string? ToWindowsPath(string enginePath) => PathTranslator.ToWindows(enginePath);
}

public sealed class PodmanEngine(PodmanSettings settings, DockerDesktopSettings docker) : ContainerEngine(new DockerApiClient(Transports.NamedPipe(settings.Endpoint)))
{
    public override EngineKind Kind => EngineKind.Podman;
    public override string DisplayName => "Podman";
    public override string ConnectionDetail => $"{settings.Machine} · named pipe {Transports.PipeName(settings.Endpoint)}";
    public override string CliName => "podman";

    public static string? FindCli(PodmanSettings s) => FirstExisting(
        s.CliPath, ProcessRunner.FindOnPath("podman.exe"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "RedHat", "Podman", "podman.exe"));

    private string Cli => FindCli(settings) ?? throw new InvalidOperationException("podman.exe wasn't found. Set its location in Settings.");

    public override Task StartAsync(CancellationToken ct) =>
        RunOrThrowAsync(Cli, ["machine", "start", settings.Machine], TimeSpan.FromMinutes(5), ct);

    public override async Task RestartAsync(CancellationToken ct)
    {
        var stop = await ProcessRunner.RunAsync(Cli, ["machine", "stop", settings.Machine], TimeSpan.FromMinutes(3), ct);
        if (!stop.Success && !stop.Message.Contains("not running", StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException(stop.Message);
        await StartAsync(ct);
    }

    public override TerminalCommand GetTerminalCommand(string containerId, IReadOnlyList<string> shells)
    {
        if (FindCli(settings) is { } podman) return new(podman, ExecArgs(containerId, shells));
        // The Docker CLI also works against Podman's Docker-compatible API.
        if (DockerDesktopEngine.FindCli(docker) is { } dockerCli) return new(dockerCli, ["-H", settings.Endpoint, .. ExecArgs(containerId, shells)]);
        throw new InvalidOperationException("Neither podman.exe nor docker.exe was found. Set the Podman location in Settings.");
    }

    public override string ToEngineHostPath(string windowsPath) => PathTranslator.WindowsToWsl(windowsPath);
    public override string? ToWindowsPath(string enginePath) => PathTranslator.ToWindows(enginePath);

    public override Task<string?> DiagnoseAsync(CancellationToken ct) =>
        Task.FromResult(FindCli(settings) is null ? "podman.exe wasn't found on PATH, so ContainerUI can't start or restart Podman. Set its location in Settings." : null);
}

public sealed class DockerWslEngine(DockerWslSettings settings) : ContainerEngine(new DockerApiClient(Transports.WslSocat(settings.Distro, settings.Socket)))
{
    public override EngineKind Kind => EngineKind.DockerWsl;
    public override string DisplayName => "Docker in WSL";
    public override string ConnectionDetail => $"{settings.Distro} · {settings.Socket}";

    private Task RootShellAsync(string script, TimeSpan timeout, CancellationToken ct) =>
        RunOrThrowAsync("wsl.exe", ["-d", settings.Distro, "-u", "root", "--", "sh", "-c", script], timeout, ct);

    public override Task StartAsync(CancellationToken ct) =>
        RootShellAsync("service docker start 2>/dev/null || systemctl start docker", TimeSpan.FromMinutes(2), ct);

    public override Task RestartAsync(CancellationToken ct) =>
        RootShellAsync("service docker restart 2>/dev/null || systemctl restart docker", TimeSpan.FromMinutes(2), ct);

    public override TerminalCommand GetTerminalCommand(string containerId, IReadOnlyList<string> shells) =>
        new("wsl.exe", ["-d", settings.Distro, "-u", "root", "--", "docker", .. ExecArgs(containerId, shells)]);

    public override string ToEngineHostPath(string windowsPath) => PathTranslator.WindowsToWsl(windowsPath);
    public override string? ToWindowsPath(string enginePath) => PathTranslator.ToWindows(enginePath, settings.Distro);

    public override async Task<string?> DiagnoseAsync(CancellationToken ct)
    {
        var script = $"command -v socat >/dev/null 2>&1 || echo NOSOCAT; [ -S '{settings.Socket.Replace("'", "")}' ] || echo NOSOCKET";
        ProcessResult r;
        try
        {
            r = await ProcessRunner.RunAsync("wsl.exe", ["-d", settings.Distro, "-u", "root", "--", "sh", "-c", script], TimeSpan.FromSeconds(30), ct);
        }
        catch (Exception e) when (e is TimeoutException or System.ComponentModel.Win32Exception)
        {
            return "WSL didn't respond. Check that WSL is installed and working.";
        }
        if (!r.Success && !r.StdOut.Contains("NO", StringComparison.Ordinal))
            return $"The WSL distro \"{settings.Distro}\" couldn't be started. Check the distro name in Settings.";
        if (r.StdOut.Contains("NOSOCAT", StringComparison.Ordinal))
            return $"socat isn't installed in {settings.Distro}. ContainerUI uses it to reach Docker. Install it with: sudo apt install socat";
        if (r.StdOut.Contains("NOSOCKET", StringComparison.Ordinal))
            return $"Docker isn't running in {settings.Distro} ({settings.Socket} wasn't found).";
        return null;
    }
}
