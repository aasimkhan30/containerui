using Microsoft.Win32;

namespace ContainerUI.Services;

/// <summary>Starts ContainerUI with Windows through the current user's Run key.</summary>
public static class StartupRegistration
{
    public const string StartupArgument = "--startup";
    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string ValueName = "ContainerUI";

    public static void Apply(bool enabled)
    {
#if DEBUG
        // Development builds never register themselves to start with Windows.
        return;
#else
        try
        {
            using var key = Registry.CurrentUser.CreateSubKey(RunKey, writable: true);
            if (enabled && Environment.ProcessPath is { } exe)
                key.SetValue(ValueName, $"\"{exe}\" {StartupArgument}");
            else if (key.GetValue(ValueName) is not null)
                key.DeleteValue(ValueName, throwOnMissingValue: false);
        }
        catch (Exception e) when (e is UnauthorizedAccessException or System.Security.SecurityException or IOException)
        {
            // Not being able to change the Run key shouldn't stop the app.
        }
#endif
    }
}
