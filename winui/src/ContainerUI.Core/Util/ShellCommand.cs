using System.Text.RegularExpressions;

namespace ContainerUI.Core.Util;

public static partial class ShellCommand
{
    [GeneratedRegex(@"^[A-Za-z0-9_./-]+$")]
    private static partial Regex SafeShell();

    public static IReadOnlyList<string> ParseShellList(string? setting)
    {
        var shells = (setting ?? "").Split([',', ';'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Where(s => SafeShell().IsMatch(s)).Distinct().ToList();
        return shells.Count > 0 ? shells : ["bash", "sh"];
    }

    /// <summary>The script passed to "sh -c": try each shell in order and exec the first one the container has.</summary>
    public static string BuildTryShellsScript(IReadOnlyList<string> shells)
    {
        if (shells.Count == 1) return $"exec {shells[0]}";
        // Chained with || rather than ; because Windows Terminal treats ; as a command separator.
        var tries = shells.Take(shells.Count - 1).Select(s => $"command -v {s} >/dev/null 2>&1 && exec {s}");
        return string.Join(" || ", tries) + $" || exec {shells[^1]}";
    }
}
