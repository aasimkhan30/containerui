using System.Globalization;
using ContainerUI.Core.Models;

namespace ContainerUI.Core.Docker;

/// <summary>Lists a folder inside a container by running a small POSIX shell script that works with GNU and BusyBox.</summary>
public static class FileListing
{
    // Prints one line per entry: <d|f>|<size>|<mtime epoch>|<mode string>|<name>
    public const string Script =
        "cd -- \"$1\" 2>/dev/null || { echo \"cannot open $1\" >&2; exit 3; }; " +
        "for f in * .[!.]* ..?*; do [ -e \"$f\" ] || [ -L \"$f\" ] || continue; " +
        "if [ -d \"$f\" ]; then t=d; else t=f; fi; " +
        "printf '%s|' \"$t\"; stat -c '%s|%Y|%A|%n' -- \"$f\" 2>/dev/null || echo \"0|0|?|$f\"; done";

    public static string[] Command(string path) => ["sh", "-c", Script, "sh", path];

    public static IReadOnlyList<FileEntry> Parse(string output)
    {
        var list = new List<FileEntry>();
        foreach (var raw in output.Split('\n'))
        {
            var line = raw.TrimEnd('\r');
            var parts = line.Split('|', 5);
            if (parts.Length < 5) continue;
            var isDir = parts[0] == "d";
            long.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out var size);
            DateTimeOffset? modified = long.TryParse(parts[2], NumberStyles.Integer, CultureInfo.InvariantCulture, out var epoch) && epoch > 0
                ? DateTimeOffset.FromUnixTimeSeconds(epoch) : null;
            list.Add(new FileEntry(parts[4], isDir, isDir ? 0 : size, modified, parts[3]));
        }
        return list
            .OrderByDescending(f => f.IsDirectory)
            .ThenBy(f => f.Name, StringComparer.OrdinalIgnoreCase)
            .ToList();
    }

    public static string Combine(string folder, string name) => folder.EndsWith('/') ? folder + name : folder + "/" + name;

    public static string Parent(string path)
    {
        var trimmed = path.TrimEnd('/');
        var i = trimmed.LastIndexOf('/');
        return i <= 0 ? "/" : trimmed[..i];
    }
}
