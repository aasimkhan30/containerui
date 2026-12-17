using System.Reflection;
using System.Text;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Core.Settings;
using ContainerUI.Core.Util;
using ContainerUI.Services;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Pages;

public sealed partial class SettingsPage : Page
{
    private readonly App _app = App.Instance!;
    private bool _loading = true;

    public SettingsPage()
    {
        InitializeComponent();
        var s = _app.Settings;
        LaunchToggle.IsOn = s.LaunchAtStartup;
        TrayToggle.IsOn = s.StartInTray;
        CloseToggle.IsOn = s.CloseToTray;
        ThemeBox.SelectedIndex = (int)s.Theme;
        DefaultEngineBox.SelectedIndex = (int)s.DefaultEngine;
        AutoStartToggle.IsOn = s.AutoStartEngine;

        DockerEnabled.IsOn = s.DockerDesktop.Enabled;
        DockerEndpoint.Text = s.DockerDesktop.Endpoint;
        DockerCli.Text = s.DockerDesktop.CliPath;
        DockerCli.PlaceholderText = DockerDesktopEngine.FindCli(new DockerDesktopSettings()) ?? "Not found";

        PodmanEnabled.IsOn = s.Podman.Enabled;
        PodmanMachine.Text = s.Podman.Machine;
        PodmanEndpoint.Text = s.Podman.Endpoint;
        PodmanCli.Text = s.Podman.CliPath;
        PodmanCli.PlaceholderText = PodmanEngine.FindCli(new PodmanSettings()) ?? "Not found";

        WslEnabled.IsOn = s.DockerWsl.Enabled;
        WslDistro.Text = s.DockerWsl.Distro;
        WslSocket.Text = s.DockerWsl.Socket;

        ShellsBox.Text = s.Shells;
        TimestampsToggle.IsOn = s.ShowTimestamps;
        NotifyToggle.IsOn = s.NotifyOnUnexpectedExit;

        var version = Assembly.GetEntryAssembly()?.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "";
        AboutCard.Description = "Version " + version.Split('+')[0];

        _loading = false;
        _ = LoadDistrosAsync();
    }

    private async Task LoadDistrosAsync()
    {
        try
        {
            var result = await ProcessRunner.RunAsync("wsl.exe", ["--list", "--quiet"], TimeSpan.FromSeconds(10), default, Encoding.Unicode);
            var distros = result.StdOut.Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                .Select(d => d.Trim('\0'))
                .Where(d => d.Length > 0 && !d.StartsWith("docker-desktop", StringComparison.OrdinalIgnoreCase) && !d.StartsWith("podman", StringComparison.OrdinalIgnoreCase))
                .ToList();
            _loading = true;
            var current = WslDistro.Text;
            foreach (var d in distros) WslDistro.Items.Add(d);
            WslDistro.Text = current;
            _loading = false;
        }
        catch (Exception)
        {
            // WSL isn't installed; the name can still be typed.
        }
    }

    private void OnGeneralChanged(object sender, object e)
    {
        if (_loading) return;
        var launchChanged = LaunchToggle.IsOn != _app.Settings.LaunchAtStartup;
        _app.UpdateSettings(s =>
        {
            s.LaunchAtStartup = LaunchToggle.IsOn;
            s.StartInTray = TrayToggle.IsOn;
            s.CloseToTray = CloseToggle.IsOn;
            s.Theme = (AppTheme)Math.Max(0, ThemeBox.SelectedIndex);
            s.Shells = string.Join(", ", ShellCommand.ParseShellList(ShellsBox.Text));
            s.ShowTimestamps = TimestampsToggle.IsOn;
            s.NotifyOnUnexpectedExit = NotifyToggle.IsOn;
        });
        ShellsBox.Text = _app.Settings.Shells;
        if (launchChanged) StartupRegistration.Apply(LaunchToggle.IsOn);
    }

    private void OnEngineChanged(object sender, object e)
    {
        if (_loading) return;
        var distro = (WslDistro.SelectedItem as string ?? WslDistro.Text ?? "").Trim();
        var updated = _app.Settings.Clone();
        updated.DefaultEngine = (EngineKind)Math.Max(0, DefaultEngineBox.SelectedIndex);
        updated.AutoStartEngine = AutoStartToggle.IsOn;
        updated.DockerDesktop.Enabled = DockerEnabled.IsOn;
        updated.DockerDesktop.Endpoint = Or(DockerEndpoint.Text, new DockerDesktopSettings().Endpoint);
        updated.DockerDesktop.CliPath = DockerCli.Text.Trim();
        updated.Podman.Enabled = PodmanEnabled.IsOn;
        updated.Podman.Machine = Or(PodmanMachine.Text, new PodmanSettings().Machine);
        updated.Podman.Endpoint = Or(PodmanEndpoint.Text, new PodmanSettings().Endpoint);
        updated.Podman.CliPath = PodmanCli.Text.Trim();
        updated.DockerWsl.Enabled = WslEnabled.IsOn;
        updated.DockerWsl.Distro = Or(distro, new DockerWslSettings().Distro);
        updated.DockerWsl.Socket = Or(WslSocket.Text, new DockerWslSettings().Socket);

        // Only rebuild engine connections when something about them changed.
        var before = System.Text.Json.JsonSerializer.Serialize(_app.Settings);
        var after = System.Text.Json.JsonSerializer.Serialize(updated);
        if (before == after) return;
        _app.UpdateSettings(s =>
        {
            s.DefaultEngine = updated.DefaultEngine;
            s.AutoStartEngine = updated.AutoStartEngine;
            s.DockerDesktop = updated.DockerDesktop;
            s.Podman = updated.Podman;
            s.DockerWsl = updated.DockerWsl;
        }, enginesChanged: true);

        static string Or(string? value, string fallback) => string.IsNullOrWhiteSpace(value) ? fallback : value.Trim();
    }
}
