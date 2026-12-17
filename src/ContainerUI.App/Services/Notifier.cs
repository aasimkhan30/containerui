using System.Collections.Concurrent;
using ContainerUI.Core.Models;
using Microsoft.Windows.AppNotifications;
using Microsoft.Windows.AppNotifications.Builder;

namespace ContainerUI.Services;

/// <summary>Shows a Windows notification when a container stops on its own with an error.</summary>
public sealed class Notifier : IDisposable
{
    private static readonly TimeSpan StopWindow = TimeSpan.FromSeconds(30);
    private readonly App _app;
    private readonly ConcurrentDictionary<string, DateTimeOffset> _stopRequested = new();
    private readonly bool _registered;

    public Notifier(App app)
    {
        _app = app;
        try
        {
            AppNotificationManager.Default.NotificationInvoked += (_, e) => _app.Dispatcher.TryEnqueue(() => HandleActivation(e));
            AppNotificationManager.Default.Register();
            _registered = true;
        }
        catch (Exception)
        {
            // Notifications aren't available (for example, turned off by policy).
        }
    }

    public void OnEngineEvent(EngineEvent e)
    {
        if (e.Type != "container") return;
        var now = DateTimeOffset.UtcNow;
        switch (e.Action)
        {
            // A stop, kill or removal asked for by someone, here or on the command line, comes before the exit.
            case "kill" or "stop" or "destroy":
                _stopRequested[e.ActorId] = now;
                break;
            case "die":
                var exitCode = e.Attributes.GetValueOrDefault("exitCode");
                var requested = _stopRequested.TryGetValue(e.ActorId, out var at) && now - at < StopWindow;
                if (requested || exitCode is null or "0" || !_app.Settings.NotifyOnUnexpectedExit) return;
                Show(e.ActorId, e.Name ?? e.ActorId[..Math.Min(12, e.ActorId.Length)], exitCode);
                break;
        }
        foreach (var old in _stopRequested.Where(p => now - p.Value > StopWindow).Select(p => p.Key).ToList())
            _stopRequested.TryRemove(old, out _);
    }

    private void Show(string id, string name, string exitCode)
    {
        if (!_registered) return;
        var engine = _app.Engines.Current?.DisplayName ?? "";
        var notification = new AppNotificationBuilder()
            .AddArgument("action", "details").AddArgument("id", id)
            .AddText($"{name} stopped unexpectedly")
            .AddText($"Exit code {exitCode} · {engine}")
            .AddButton(new AppNotificationButton("View logs").AddArgument("action", "logs").AddArgument("id", id))
            .BuildNotification();
        try { AppNotificationManager.Default.Show(notification); } catch (Exception) { }
    }

    public void HandleActivation(AppNotificationActivatedEventArgs e)
    {
        _app.Window.ShowFromTray();
        if (e.Arguments.TryGetValue("id", out var id))
            _app.Window.OpenContainer(id, e.Arguments.TryGetValue("action", out var action) && action == "logs" ? "logs" : null);
    }

    public void Dispose()
    {
        if (_registered)
            try { AppNotificationManager.Default.Unregister(); } catch (Exception) { }
    }
}
