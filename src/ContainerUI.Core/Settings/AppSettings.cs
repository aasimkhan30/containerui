using System.Text.Json;
using System.Text.Json.Serialization;
using ContainerUI.Core.Models;

namespace ContainerUI.Core.Settings;

public enum AppTheme { System, Light, Dark }

public sealed class AppSettings
{
    public bool LaunchAtStartup { get; set; } = true;
    public bool StartInTray { get; set; } = true;
    public bool CloseToTray { get; set; } = true;
    public AppTheme Theme { get; set; } = AppTheme.System;
    public EngineKind DefaultEngine { get; set; } = EngineKind.DockerDesktop;
    public bool AutoStartEngine { get; set; } = true;
    public DockerDesktopSettings DockerDesktop { get; set; } = new();
    public PodmanSettings Podman { get; set; } = new();
    public DockerWslSettings DockerWsl { get; set; } = new();
    public string Shells { get; set; } = "bash, sh";
    public bool ShowTimestamps { get; set; } = true;
    public bool NotifyOnUnexpectedExit { get; set; } = true;

    public bool IsEnabled(EngineKind kind) => kind switch
    {
        EngineKind.DockerDesktop => DockerDesktop.Enabled,
        EngineKind.Podman => Podman.Enabled,
        EngineKind.DockerWsl => DockerWsl.Enabled,
        _ => false,
    };

    public AppSettings Clone() => JsonSerializer.Deserialize<AppSettings>(JsonSerializer.Serialize(this, SettingsStore.Options), SettingsStore.Options)!;
}

public sealed class DockerDesktopSettings
{
    public bool Enabled { get; set; } = true;
    public string Endpoint { get; set; } = "npipe:////./pipe/docker_engine";
    public string CliPath { get; set; } = "";
}

public sealed class PodmanSettings
{
    public bool Enabled { get; set; } = true;
    public string Machine { get; set; } = "podman-machine-default";
    public string Endpoint { get; set; } = "npipe:////./pipe/podman-machine-default";
    public string CliPath { get; set; } = "";
}

public sealed class DockerWslSettings
{
    public bool Enabled { get; set; } = true;
    public string Distro { get; set; } = "Ubuntu";
    public string Socket { get; set; } = "/var/run/docker.sock";
}

public sealed class SettingsStore(string path)
{
    internal static readonly JsonSerializerOptions Options = new()
    {
        WriteIndented = true,
        Converters = { new JsonStringEnumConverter() },
    };

    public string Path { get; } = path;

    public static string DefaultPath => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "ContainerUI", "settings.json");

    public AppSettings Load()
    {
        try
        {
            if (File.Exists(Path))
                return JsonSerializer.Deserialize<AppSettings>(File.ReadAllText(Path), Options) ?? new AppSettings();
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException)
        {
            // A damaged settings file falls back to defaults rather than stopping the app.
        }
        return new AppSettings();
    }

    public void Save(AppSettings settings)
    {
        Directory.CreateDirectory(System.IO.Path.GetDirectoryName(Path)!);
        var temp = Path + ".tmp";
        File.WriteAllText(temp, JsonSerializer.Serialize(settings, Options));
        File.Move(temp, Path, overwrite: true);
    }
}
