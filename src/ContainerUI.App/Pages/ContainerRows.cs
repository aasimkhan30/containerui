using System.Collections.ObjectModel;
using System.Text.RegularExpressions;
using CommunityToolkit.Mvvm.ComponentModel;
using ContainerUI.Controls;
using ContainerUI.Core.Models;
using Microsoft.UI.Xaml;

namespace ContainerUI.Pages;

public sealed partial class ContainerRow(ContainerSummary model)
{
    public ContainerSummary Model { get; } = model;
    public ContainerRow Self => this;
    public string Id => Model.Id;
    public string Name => Model.Name;
    /// <summary>The image name; an image that lost its name shows as a short ID instead of the full digest.</summary>
    public string Image => Model.Image.StartsWith("sha256:", StringComparison.Ordinal) && Model.Image.Length > 19
        ? $"{Model.Image[7..19]} (untagged image)"
        : Model.Image;
    public bool IsRunning => Model.IsRunning;
    public string Ports => Model.Ports.Count == 0 ? "—" : string.Join("\n", Model.Ports.Select(p => p.Label));
    public string StartStopGlyph => IsRunning ? "\uE71A" : "\uE768";
    public string StartStopTip => IsRunning ? "Stop" : "Start";
    public Visibility TerminalVisibility => IsRunning ? Visibility.Visible : Visibility.Collapsed;

    public int? ExitCode => ExitRegex().Match(Model.Status) is { Success: true } m ? int.Parse(m.Groups[1].Value) : null;

    /// <summary>137 and 143 are what a container gets when it is stopped or killed, not a crash.</summary>
    private bool WasStopped => ExitCode is 137 or 143;

    public string ChipText => Model.State switch
    {
        ContainerState.Running => "Running",
        ContainerState.Exited when WasStopped => "Stopped",
        ContainerState.Exited => ExitCode is int c && c != 0 ? $"Exited ({c})" : "Exited",
        ContainerState.Restarting => "Restarting",
        ContainerState.Paused => "Paused",
        ContainerState.Created => "Created",
        ContainerState.Dead => "Dead",
        ContainerState.Removing => "Removing",
        _ => "Unknown",
    };

    public ChipKind ChipKind => Model.State switch
    {
        ContainerState.Running when Model.Status.Contains("(unhealthy)", StringComparison.Ordinal) => ChipKind.Warn,
        ContainerState.Running => ChipKind.Good,
        ContainerState.Restarting => ChipKind.Warn,
        ContainerState.Dead => ChipKind.Bad,
        ContainerState.Exited when ExitCode is int c && c != 0 && !WasStopped => ChipKind.Bad,
        _ => ChipKind.Neutral,
    };

    /// <summary>The engine's status without what the chip already says, e.g. "7 weeks ago" or "Up 15 hours".</summary>
    public string StatusText
    {
        get
        {
            var text = ExitRegex().Replace(Model.Status, "").Replace("(healthy)", "").Trim();
            return string.Equals(text, ChipText, StringComparison.OrdinalIgnoreCase) ? "" : text;
        }
    }

    /// <summary>What changes on screen; used to skip redrawing unchanged rows.</summary>
    public string Signature => $"{Model.Name}|{Model.Image}|{Model.State}|{Model.Status}|{Ports}";

    [GeneratedRegex(@"^Exited \((\d+)\)\s*")]
    private static partial Regex ExitRegex();
}

public sealed partial class ContainerGroup : ObservableObject
{
    public const string StandaloneKey = "";

    public ContainerGroup(string key) => Key = key;

    public string Key { get; }
    public bool IsCompose => Key != StandaloneKey;
    public string Title => IsCompose ? Key : "Standalone containers";
    public ObservableCollection<ContainerRow> Rows { get; } = [];
    public ContainerGroup Self => this;

    [ObservableProperty] public partial string Summary { get; set; } = "";
    [ObservableProperty] public partial string? WorkingDir { get; set; }
    [ObservableProperty] public partial bool IsExpanded { get; set; } = true;
    [ObservableProperty] public partial bool AnyRunning { get; set; }
    [ObservableProperty] public partial bool AnyStopped { get; set; }

    public string ToggleGlyph => AnyRunning ? "\uE71A" : "\uE768";
    public string ToggleTip => AnyRunning ? "Stop all" : "Start all";
    public Visibility FolderVisibility => WorkingDir is null ? Visibility.Collapsed : Visibility.Visible;

    partial void OnAnyRunningChanged(bool value)
    {
        OnPropertyChanged(nameof(ToggleGlyph));
        OnPropertyChanged(nameof(ToggleTip));
    }

    partial void OnWorkingDirChanged(string? value) => OnPropertyChanged(nameof(FolderVisibility));

    public void Update(IReadOnlyList<ContainerRow> rows, int totalInProject, int runningInProject)
    {
        Helpers.CollectionSync.Sync(Rows, rows, r => r.Id, (a, b) => a.Signature == b.Signature);
        Summary = $"{runningInProject} of {totalInProject} running";
        WorkingDir = rows.Select(r => r.Model.ComposeWorkingDir).FirstOrDefault(d => !string.IsNullOrEmpty(d));
        AnyRunning = runningInProject > 0;
        AnyStopped = runningInProject < totalInProject;
    }
}
