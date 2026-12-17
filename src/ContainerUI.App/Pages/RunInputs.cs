using CommunityToolkit.Mvvm.ComponentModel;
using Microsoft.UI.Xaml;

namespace ContainerUI.Pages;

public sealed record RunContainerArgs(string? Image);

public sealed partial class PortInput : ObservableObject
{
    [ObservableProperty] public partial string HostPort { get; set; } = "";
    [ObservableProperty] public partial string ContainerPort { get; set; } = "";
    [ObservableProperty] public partial int ProtocolIndex { get; set; }
    public PortInput Self => this;
    public string Protocol => ProtocolIndex == 1 ? "udp" : "tcp";
}

public sealed partial class VolumeInput : ObservableObject
{
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsFolder), nameof(BrowseVisibility), nameof(SourcePlaceholder))]
    public partial int KindIndex { get; set; }

    [ObservableProperty] public partial string Source { get; set; } = "";
    [ObservableProperty] public partial string Target { get; set; } = "";
    [ObservableProperty] public partial bool? ReadOnly { get; set; } = false;

    public VolumeInput Self => this;
    public bool IsFolder => KindIndex == 1;
    public Visibility BrowseVisibility => IsFolder ? Visibility.Visible : Visibility.Collapsed;
    public string SourcePlaceholder => IsFolder ? @"Folder on this PC, e.g. C:\src\app" : "Volume name";
}

public sealed partial class EnvInput : ObservableObject
{
    [ObservableProperty] public partial string Name { get; set; } = "";
    [ObservableProperty] public partial string Value { get; set; } = "";
    public EnvInput Self => this;
}
