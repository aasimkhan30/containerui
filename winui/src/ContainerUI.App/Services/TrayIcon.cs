using System.Drawing;
using CommunityToolkit.Mvvm.Input;
using ContainerUI.Core.Models;
using H.NotifyIcon;
using H.NotifyIcon.Core;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Services;

/// <summary>The notification-area icon and its menu: Open, Restart engine, Switch engine, Quit.</summary>
public sealed class TrayIcon : IDisposable
{
    private readonly App _app;
    private readonly TaskbarIcon _icon;

    public TrayIcon(App app)
    {
        _app = app;
        _icon = new TaskbarIcon
        {
            Icon = new Icon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico")),
            ContextMenuMode = ContextMenuMode.PopupMenu,
            NoLeftClickDelay = true,
            LeftClickCommand = new RelayCommand(() => _app.Window.ShowFromTray()),
            DoubleClickCommand = new RelayCommand(() => _app.Window.ShowFromTray()),
        };
        Update();
        _icon.ForceCreate(enablesEfficiencyMode: false);
    }

    public void Update()
    {
        var engines = _app.Engines;
        var current = engines.Current;
        var state = engines.State switch
        {
            EngineState.Running => "running",
            EngineState.Starting => "starting",
            EngineState.Restarting => "restarting",
            EngineState.Connecting => "connecting",
            _ => "not running",
        };
        _icon.ToolTipText = current is null ? "ContainerUI" : $"ContainerUI · {current.DisplayName} {state}";

        var menu = new MenuFlyout();
        menu.Items.Add(new MenuFlyoutItem { Text = "Open ContainerUI", Command = new RelayCommand(() => _app.Window.ShowFromTray()) });
        menu.Items.Add(new MenuFlyoutSeparator());
        if (current is not null)
            menu.Items.Add(new MenuFlyoutItem
            {
                Text = $"Restart {current.DisplayName}",
                Command = new RelayCommand(() => { _app.Window.ShowFromTray(); _ = _app.Window.RestartEngineAsync(); }),
                IsEnabled = engines.State is not (EngineState.Starting or EngineState.Restarting),
            });
        var sub = new MenuFlyoutSubItem { Text = "Switch engine" };
        foreach (var engine in engines.Engines)
        {
            var kind = engine.Kind;
            sub.Items.Add(new MenuFlyoutItem
            {
                Text = (engine == current ? "✓  " : "     ") + engine.DisplayName,
                Command = new RelayCommand(() => _app.Engines.Select(kind)),
            });
        }
        menu.Items.Add(sub);
        menu.Items.Add(new MenuFlyoutSeparator());
        menu.Items.Add(new MenuFlyoutItem { Text = "Quit", Command = new RelayCommand(_app.Quit) });
        _icon.ContextFlyout = menu;
    }

    public void Dispose() => _icon.Dispose();
}
