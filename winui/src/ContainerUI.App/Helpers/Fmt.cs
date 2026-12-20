using System.Globalization;
using ContainerUI.Core.Models;
using Microsoft.UI.Xaml;

namespace ContainerUI.Helpers;

/// <summary>Formatting helpers for x:Bind function bindings.</summary>
public static class Fmt
{
    public static Visibility Vis(bool value) => value ? Visibility.Visible : Visibility.Collapsed;
    public static Visibility NotVis(bool value) => value ? Visibility.Collapsed : Visibility.Visible;
    public static Visibility VisText(string? value) => string.IsNullOrEmpty(value) ? Visibility.Collapsed : Visibility.Visible;
    public static Visibility VisCount(int count) => count > 0 ? Visibility.Visible : Visibility.Collapsed;
    public static Visibility NotVisCount(int count) => count > 0 ? Visibility.Collapsed : Visibility.Visible;

    public static string Size(long bytes)
    {
        string[] units = ["B", "KB", "MB", "GB", "TB"];
        double value = bytes;
        var unit = 0;
        while (value >= 1000 && unit < units.Length - 1) { value /= 1000; unit++; }
        return unit == 0 ? $"{bytes} B" : value.ToString(value < 10 ? "0.0" : "0", CultureInfo.CurrentCulture) + " " + units[unit];
    }

    public static string Size(long? bytes) => bytes is long b ? Size(b) : "—";

    public static string Ago(DateTimeOffset time)
    {
        if (time == DateTimeOffset.MinValue) return "—";
        var span = DateTimeOffset.Now - time;
        if (span.TotalMinutes < 1) return "just now";
        if (span.TotalHours < 1) return Plural((int)span.TotalMinutes, "minute");
        if (span.TotalDays < 1) return Plural((int)span.TotalHours, "hour");
        if (span.TotalDays < 30) return Plural((int)span.TotalDays, "day");
        if (span.TotalDays < 365) return Plural((int)(span.TotalDays / 30), "month");
        return Plural((int)(span.TotalDays / 365), "year");
    }

    public static string Ago(DateTimeOffset? time) => time is { } t ? Ago(t) : "—";

    public static string Date(DateTimeOffset? time) =>
        time is { } t && t > DateTimeOffset.MinValue && t.Year > 1 ? t.ToLocalTime().ToString("g", CultureInfo.CurrentCulture) : "—";

    public static string Plural(int n, string word) => $"{n} {word}{(n == 1 ? "" : "s")} ago";

    public static string Count(int n, string word) => $"{n} {word}{(n == 1 ? "" : "s")}";

    public static string Dash(string? value) => string.IsNullOrWhiteSpace(value) ? "—" : value;

    public static string EngineStateText(EngineState state) => state switch
    {
        EngineState.Running => "Running",
        EngineState.Starting => "Starting",
        EngineState.Restarting => "Restarting",
        EngineState.Connecting => "Connecting",
        EngineState.Error => "Error",
        _ => "Not running",
    };
}
