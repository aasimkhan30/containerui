using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Core.Settings;
using ContainerUI.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace ContainerUI;

public partial class App : Application
{
    public static App? Instance { get; private set; }

    public SettingsStore Store { get; } = new(SettingsStore.DefaultPath);
    public AppSettings Settings { get; private set; }
    public EngineManager Engines { get; private set; } = null!;
    public MainWindow Window { get; private set; } = null!;
    public DispatcherQueue Dispatcher { get; private set; } = null!;
    public bool IsQuitting { get; private set; }

    /// <summary>Raised when settings change, on the UI thread.</summary>
    public event EventHandler? SettingsChanged;

    /// <summary>Raised when the user asks for a manual refresh.</summary>
    public event EventHandler? RefreshRequested;

    private TrayIcon? _tray;
    private Notifier? _notifier;

    public App()
    {
        Instance = this;
        Settings = Store.Load();
        if (Settings.Theme != AppTheme.System)
            RequestedTheme = Settings.Theme == AppTheme.Dark ? ApplicationTheme.Dark : ApplicationTheme.Light;
        InitializeComponent();
        UnhandledException += (_, e) =>
        {
            e.Handled = true;
            Window?.ShowError("Something went wrong", e.Exception.Message);
        };
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Dispatcher = DispatcherQueue.GetForCurrentThread();
        StartupRegistration.Apply(Settings.LaunchAtStartup);

        Engines = new EngineManager(Settings);
        Window = new MainWindow();
        _tray = new TrayIcon(this);
        _notifier = new Notifier(this);
        Engines.StateChanged += (_, _) => Dispatcher.TryEnqueue(() => _tray?.Update());
        Engines.EventReceived += (_, e) => _notifier.OnEngineEvent(e);
        Engines.Start();

        var activation = AppInstance.GetCurrent().GetActivatedEventArgs();
        if (activation.Kind == ExtendedActivationKind.AppNotification)
        {
            _notifier.HandleActivation((Microsoft.Windows.AppNotifications.AppNotificationActivatedEventArgs)activation.Data);
            return;
        }

        var startedWithWindows = Environment.GetCommandLineArgs().Contains(StartupRegistration.StartupArgument);
        if (!(startedWithWindows && Settings.StartInTray))
            Window.ShowFromTray();
    }

    /// <summary>A second launch of the app: show the window, unless it was the Windows startup launch.</summary>
    public void OnRedirectedActivation(AppActivationArguments e)
    {
        Dispatcher.TryEnqueue(() =>
        {
            if (e.Kind == ExtendedActivationKind.Launch &&
                e.Data is Windows.ApplicationModel.Activation.ILaunchActivatedEventArgs launch &&
                launch.Arguments?.Contains(StartupRegistration.StartupArgument) == true)
                return;
            Window.ShowFromTray();
        });
    }

    public void UpdateSettings(Action<AppSettings> change, bool enginesChanged = false)
    {
        var updated = Settings.Clone();
        change(updated);
        Settings = updated;
        try
        {
            Store.Save(updated);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Window.ShowError("Settings weren't saved", e.Message);
        }
        if (enginesChanged) Engines.ApplySettings(updated);
        SettingsChanged?.Invoke(this, EventArgs.Empty);
        _tray?.Update();
    }

    public void RequestRefresh()
    {
        Engines.Refresh();
        RefreshRequested?.Invoke(this, EventArgs.Empty);
    }

    public string EngineName(EngineKind kind) => ContainerEngine.NameOf(kind);

    public void Quit()
    {
        IsQuitting = true;
        _notifier?.Dispose();
        _tray?.Dispose();
        Engines.Dispose();
        Window.Close();
        Exit();
    }
}
