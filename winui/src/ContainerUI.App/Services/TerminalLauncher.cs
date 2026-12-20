using System.Diagnostics;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Util;

namespace ContainerUI.Services;

/// <summary>Opens a shell into a container in Windows Terminal, or in a console window when Windows Terminal isn't installed.</summary>
public static class TerminalLauncher
{
    public static void Open(ContainerEngine engine, string containerId, string title, string shellSetting)
    {
        var command = engine.GetTerminalCommand(containerId, ShellCommand.ParseShellList(shellSetting));
        var wt = FindWindowsTerminal();
        ProcessStartInfo start;
        if (wt is not null)
        {
            start = new ProcessStartInfo(wt) { UseShellExecute = false };
            foreach (var a in new[] { "-w", "0", "new-tab", "--title", title, "--suppressApplicationTitle", "--", command.FileName })
                start.ArgumentList.Add(a);
            // Windows Terminal reads an unescaped ; as the start of another command.
            foreach (var a in command.Arguments) start.ArgumentList.Add(a.Replace(";", @"\;"));
        }
        else
        {
            start = new ProcessStartInfo(command.FileName) { UseShellExecute = false, CreateNoWindow = false };
            foreach (var a in command.Arguments) start.ArgumentList.Add(a);
        }
        Process.Start(start)?.Dispose();
    }

    private static string? FindWindowsTerminal()
    {
        var alias = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "WindowsApps", "wt.exe");
        return File.Exists(alias) ? alias : ProcessRunner.FindOnPath("wt.exe");
    }
}
