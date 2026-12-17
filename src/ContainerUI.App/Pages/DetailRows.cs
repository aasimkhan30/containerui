using ContainerUI.Core.Models;
using ContainerUI.Helpers;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;

namespace ContainerUI.Pages;

public sealed record ContainerDetailsArgs(string Id, string? Tab);

public sealed class LogRow(LogLine line)
{
    private static Brush? _errorBrush;

    public LogLine Line { get; } = line;
    public string Time => Line.Timestamp is { } t ? t.ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss.fff") : "";
    public string Text => Line.Text;

    public Brush Foreground => Line.Stream == LogStream.Stderr
        ? _errorBrush ??= (Brush)Application.Current.Resources["SystemFillColorCriticalBrush"]
        : (Brush)Application.Current.Resources["TextFillColorPrimaryBrush"];
}

public sealed class EnvRow(string name, string value, string display, bool isSecret)
{
    public string Name { get; } = name;
    public string Value { get; } = value;
    public string Display { get; } = display;
    public bool IsSecret { get; } = isSecret;
}

public sealed class MountRow(string kind, string source, string destination, string mode, string? windowsPath)
{
    public string Kind { get; } = kind;
    public string Source { get; } = source;
    public string Destination { get; } = destination;
    public string Mode { get; } = mode;
    public string? WindowsPath { get; } = windowsPath;
    public MountRow Self => this;
    public Visibility OpenVisibility => WindowsPath is null ? Visibility.Collapsed : Visibility.Visible;
}

public sealed class FileRow(FileEntry entry, string path)
{
    public FileEntry Entry { get; } = entry;
    public string Path { get; } = path;
    public string Name => Entry.Name;
    public string Glyph => Entry.IsDirectory ? "\uE8B7" : "\uE8A5";
    public string SizeText => Entry.IsDirectory ? "" : Fmt.Size(Entry.Size);
    public string Modified => Fmt.Date(Entry.Modified);
    public string Mode => Entry.Mode;
}
