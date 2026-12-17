using System.Text.RegularExpressions;

namespace ContainerUI.Core.Util;

public static partial class PathTranslator
{
    [GeneratedRegex(@"^(?<d>[A-Za-z]):[\\/]?(?<rest>.*)$")]
    private static partial Regex WindowsPath();

    [GeneratedRegex(@"^(?:/run/desktop/mnt/host|/host_mnt|/mnt)/(?<d>[a-zA-Z])(?:/(?<rest>.*))?$")]
    private static partial Regex MountedDrivePath();

    public static bool IsWindowsPath(string path) => WindowsPath().IsMatch(path);

    /// <summary>C:\src\app → /mnt/c/src/app (how WSL distros and the Podman machine see Windows drives).</summary>
    public static string WindowsToWsl(string path)
    {
        var m = WindowsPath().Match(path);
        if (!m.Success) return path;
        var rest = m.Groups["rest"].Value.Replace('\\', '/').TrimEnd('/');
        return $"/mnt/{char.ToLowerInvariant(m.Groups["d"].Value[0])}" + (rest.Length > 0 ? "/" + rest : "");
    }

    /// <summary>
    /// Turns a path reported by an engine into a path Explorer can open, or null if it lives only inside the engine.
    /// Handles Windows paths, Docker Desktop's /run/desktop/mnt/host/c/..., WSL's /mnt/c/..., and (with a distro) other Linux paths.
    /// </summary>
    public static string? ToWindows(string path, string? wslDistro = null)
    {
        if (string.IsNullOrEmpty(path)) return null;
        if (IsWindowsPath(path)) return path.Replace('/', '\\');
        var m = MountedDrivePath().Match(path);
        if (m.Success)
            return $"{char.ToUpperInvariant(m.Groups["d"].Value[0])}:\\" + m.Groups["rest"].Value.Replace('/', '\\');
        if (wslDistro is not null && path.StartsWith('/'))
            return $@"\\wsl.localhost\{wslDistro}" + path.Replace('/', '\\');
        return null;
    }
}
