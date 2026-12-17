using ContainerUI.Core.Models;
using ContainerUI.Core.Settings;
using ContainerUI.Pages;
using ContainerUI.Services;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;
using Windows.Graphics;

namespace ContainerUI;

public sealed partial class MainWindow : Window
{
    private static readonly Dictionary<string, Type> Sections = new()
    {
        ["containers"] = typeof(ContainersPage),
        ["images"] = typeof(ImagesPage),
        ["volumes"] = typeof(VolumesPage),
        ["networks"] = typeof(NetworksPage),
    };

    private readonly App _app = App.Instance!;
    private bool _syncingSelection;
    private bool _everShown;

    public MainWindow()
    {
        InitializeComponent();
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(AppTitleBar);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        AppWindow.Closing += OnClosing;
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = 900;
            presenter.PreferredMinimumHeight = 560;
        }

        ApplyTheme();
        _app.SettingsChanged += (_, _) => ApplyTheme();
        _app.Engines.StateChanged += (_, _) => DispatcherQueue.TryEnqueue(UpdateEngineUi);
        UpdateEngineUi();

        Nav.SelectedItem = Nav.MenuItems[0];
    }

    // ---- Window and tray ----

    public void ShowFromTray()
    {
        if (!_everShown)
        {
            _everShown = true;
            var scale = (Content as FrameworkElement)?.XamlRoot?.RasterizationScale ?? GetDpiScale();
            var size = new SizeInt32((int)(1280 * scale), (int)(820 * scale));
            var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
            size.Width = Math.Min(size.Width, area.Width);
            size.Height = Math.Min(size.Height, area.Height);
            AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width - size.Width) / 2, area.Y + (area.Height - size.Height) / 2, size.Width, size.Height));
        }
        AppWindow.Show();
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } p) p.Restore();
        Activate();
    }

    private double GetDpiScale() => GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;

    [System.Runtime.InteropServices.LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(nint hwnd);

    private void OnClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_app.IsQuitting) return;
        args.Cancel = true;
        if (_app.Settings.CloseToTray) sender.Hide();
        else _app.Quit();
    }

    private void ApplyTheme()
    {
        var theme = _app.Settings.Theme switch
        {
            AppTheme.Light => ElementTheme.Light,
            AppTheme.Dark => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };
        Root.RequestedTheme = theme;
        AppWindow.TitleBar.PreferredTheme = theme switch
        {
            ElementTheme.Light => TitleBarTheme.Light,
            ElementTheme.Dark => TitleBarTheme.Dark,
            _ => TitleBarTheme.UseDefaultAppMode,
        };
    }

    // ---- Messages ----

    public void ShowError(string title, string message) => ShowMessage(title, message, InfoBarSeverity.Error);

    public void ShowMessage(string title, string message, InfoBarSeverity severity = InfoBarSeverity.Success, UIElement? action = null)
    {
        MessageBar.Title = title;
        MessageBar.Message = message;
        MessageBar.Severity = severity;
        MessageBar.ActionButton = action as ButtonBase;
        MessageBar.IsOpen = true;
    }

    public void HideMessage() => MessageBar.IsOpen = false;

    /// <summary>Runs an action and shows any failure in the message bar.</summary>
    public async Task<bool> TryAsync(string failureTitle, Func<Task> action)
    {
        try
        {
            await action();
            return true;
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            ShowError(failureTitle, e.Message);
            return false;
        }
    }

    // ---- Navigation ----

    public void Navigate(Type page, object? parameter = null)
    {
        HideMessage();
        ContentFrame.Navigate(page, parameter);
    }

    public void OpenContainer(string id, string? tab = null) =>
        Navigate(typeof(ContainerDetailsPage), new ContainerDetailsArgs(id, tab));

    private void OnNavSelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (_syncingSelection) return;
        var page = args.IsSettingsSelected ? typeof(SettingsPage)
            : args.SelectedItem is NavigationViewItem { Tag: string tag } && Sections.TryGetValue(tag, out var t) ? t : null;
        if (page is not null && ContentFrame.CurrentSourcePageType != page)
            Navigate(page);
    }

    private void OnNavigated(object sender, NavigationEventArgs e)
    {
        AppTitleBar.IsBackButtonVisible = ContentFrame.CanGoBack;
        var page = e.SourcePageType;
        var section = page == typeof(ContainerDetailsPage) || page == typeof(RunContainerPage) ? typeof(ContainersPage) : page;
        _syncingSelection = true;
        Nav.SelectedItem = section == typeof(SettingsPage)
            ? Nav.SettingsItem
            : Nav.MenuItems.OfType<NavigationViewItem>().FirstOrDefault(i => i.Tag is string tag && Sections[tag] == section);
        _syncingSelection = false;
        UpdateEnginePanel();
    }

    private void OnBackRequested(TitleBar sender, object args)
    {
        if (ContentFrame.CanGoBack)
        {
            HideMessage();
            ContentFrame.GoBack();
        }
    }

    private void OnPaneToggleRequested(TitleBar sender, object args) => Nav.IsPaneOpen = !Nav.IsPaneOpen;

    private void OnOpenSettings(object sender, RoutedEventArgs e) => Navigate(typeof(SettingsPage));

    // ---- Engine ----

    private void OnRefresh(object sender, RoutedEventArgs e) => _app.RequestRefresh();

    private async void OnRestartEngine(object sender, RoutedEventArgs e) => await RestartEngineAsync();

    public async Task RestartEngineAsync()
    {
        var engine = _app.Engines.Current;
        if (engine is null) return;
        if (!await Dialogs.ConfirmAsync($"Restart {engine.DisplayName}?",
                "Running containers stop while the engine restarts. Containers with a restart policy start again afterwards.", "Restart"))
            return;
        await TryAsync($"Couldn't restart {engine.DisplayName}", _app.Engines.RestartCurrentAsync);
    }

    private async void OnStartEngine(object sender, RoutedEventArgs e)
    {
        var engine = _app.Engines.Current;
        if (engine is null) return;
        if (_app.Engines.State == EngineState.Error) _app.Engines.Refresh();
        await TryAsync($"Couldn't start {engine.DisplayName}", _app.Engines.StartCurrentAsync);
    }

    private void OnEngineMenuOpening(object sender, object e)
    {
        EngineMenu.Items.Clear();
        var engines = _app.Engines;
        foreach (var engine in engines.Engines)
        {
            var kind = engine.Kind;
            var reachable = engine == engines.Current ? engines.State == EngineState.Running : engines.Reachable.GetValueOrDefault(kind);
            var item = new RadioMenuFlyoutItem
            {
                Text = $"{engine.DisplayName}  ·  {(reachable ? "running" : "not running")}",
                GroupName = "engine",
                IsChecked = engine == engines.Current,
            };
            item.Click += (_, _) => engines.Select(kind);
            EngineMenu.Items.Add(item);
        }
        if (EngineMenu.Items.Count == 0)
            EngineMenu.Items.Add(new MenuFlyoutItem { Text = "No engines are turned on", IsEnabled = false });
        EngineMenu.Items.Add(new MenuFlyoutSeparator());
        var settings = new MenuFlyoutItem { Text = "Engine settings", Icon = new FontIcon { Glyph = "\uE713" } };
        settings.Click += (_, _) => Navigate(typeof(SettingsPage));
        EngineMenu.Items.Add(settings);
    }

    private void UpdateEngineUi()
    {
        var engines = _app.Engines;
        var current = engines.Current;
        EngineName.Text = current?.DisplayName ?? "No engine";
        EngineDot.Fill = (Brush)Application.Current.Resources[engines.State switch
        {
            EngineState.Running => "SystemFillColorSuccessBrush",
            EngineState.Starting or EngineState.Restarting or EngineState.Connecting => "SystemFillColorCautionBrush",
            _ => "SystemFillColorCriticalBrush",
        }];
        var version = engines.State == EngineState.Running && engines.Version is { } v ? $"\nVersion {v.Version} · API {v.ApiVersion}" : "";
        ToolTipService.SetToolTip(EngineButton, current is null ? "No engine" :
            $"{current.DisplayName}: {Helpers.Fmt.EngineStateText(engines.State).ToLowerInvariant()}{version}\n{current.ConnectionDetail}");
        RestartEngineButton.IsEnabled = current is not null && engines.State is not (EngineState.Starting or EngineState.Restarting);
        UpdateEnginePanel();
    }

    private void UpdateEnginePanel()
    {
        var engines = _app.Engines;
        var onSettings = ContentFrame.CurrentSourcePageType == typeof(SettingsPage);
        var show = engines.State != EngineState.Running && !onSettings;
        EnginePanel.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (!show) return;

        var name = engines.Current?.DisplayName ?? "The engine";
        var busy = engines.State is EngineState.Connecting or EngineState.Starting or EngineState.Restarting;
        EngineProgress.IsActive = busy;
        EngineProgress.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        EngineIcon.Visibility = busy ? Visibility.Collapsed : Visibility.Visible;
        EngineActions.Visibility = busy ? Visibility.Collapsed : Visibility.Visible;
        StartEngineButton.Visibility = engines.Current is null ? Visibility.Collapsed : Visibility.Visible;
        (EngineTitle.Text, EngineMessage.Text) = engines.State switch
        {
            EngineState.Connecting => ($"Connecting to {name}…", ""),
            EngineState.Starting => ($"Starting {name}…", "This can take a minute."),
            EngineState.Restarting => ($"Restarting {name}…", "This can take a minute."),
            EngineState.Error => ($"Couldn't start {name}", engines.StatusMessage ?? ""),
            _ when engines.Current is null => ("No engines are turned on", "Turn on Docker Desktop, Podman or Docker in WSL in Settings."),
            _ => ($"{name} isn't running", engines.StatusMessage ?? ""),
        };
        StartEngineButton.Content = engines.State == EngineState.Error ? "Try again" : $"Start {name}";
    }
}
