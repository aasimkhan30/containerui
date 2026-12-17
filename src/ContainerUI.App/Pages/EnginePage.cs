using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Pages;

/// <summary>
/// A screen that shows engine data. Loads when the engine is reachable and reloads, debounced,
/// on live engine events of the types it cares about and on a manual refresh.
/// </summary>
public partial class EnginePage : Page
{
    private readonly DispatcherQueueTimer _debounce;
    private CancellationTokenSource? _loadCts;
    private ContainerEngine? _loadedEngine;
    private bool _active;

    public EnginePage()
    {
        _debounce = DispatcherQueue.GetForCurrentThread().CreateTimer();
        _debounce.Interval = TimeSpan.FromMilliseconds(350);
        _debounce.IsRepeating = false;
        _debounce.Tick += (_, _) => _ = ReloadAsync();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
    }

    protected static App App => App.Instance!;
    protected ContainerEngine? Engine => App.Engines.Current;
    protected bool EngineRunning => App.Engines.State == EngineState.Running;

    /// <summary>Engine event types ("container", "image", "volume", "network") that should trigger a reload.</summary>
    protected virtual IReadOnlyCollection<string> EventTypes => [];

    protected virtual Task LoadAsync(ContainerEngine engine, CancellationToken ct) => Task.CompletedTask;

    /// <summary>Called when an event arrives, before the debounced reload. Return false to skip the reload.</summary>
    protected virtual bool ShouldReload(EngineEvent e) => true;

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _active = true;
        App.Engines.StateChanged += OnEngineStateChanged;
        App.Engines.EventReceived += OnEngineEvent;
        App.RefreshRequested += OnRefreshRequested;
        _ = ReloadAsync();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        _active = false;
        App.Engines.StateChanged -= OnEngineStateChanged;
        App.Engines.EventReceived -= OnEngineEvent;
        App.RefreshRequested -= OnRefreshRequested;
        _debounce.Stop();
        _loadCts?.Cancel();
        OnLeaving();
    }

    /// <summary>Stop background work, such as log streams, when the page goes away.</summary>
    protected virtual void OnLeaving() { }

    private void OnRefreshRequested(object? sender, EventArgs e) => _ = ReloadAsync();

    private void OnEngineStateChanged(object? sender, EventArgs e) => DispatcherQueue.TryEnqueue(() =>
    {
        if (EngineRunning && (_loadedEngine != Engine || !_loadedOnce)) _ = ReloadAsync();
    });

    private void OnEngineEvent(object? sender, EngineEvent e)
    {
        if (!EventTypes.Contains(e.Type)) return;
        DispatcherQueue.TryEnqueue(() =>
        {
            if (!_active || !ShouldReload(e)) return;
            _debounce.Stop();
            _debounce.Start();
        });
    }

    private bool _loadedOnce;

    protected async Task ReloadAsync()
    {
        if (!_active || !EngineRunning || Engine is not { } engine) return;
        _loadCts?.Cancel();
        var cts = _loadCts = new CancellationTokenSource();
        try
        {
            await LoadAsync(engine, cts.Token);
            _loadedEngine = engine;
            _loadedOnce = true;
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested) { }
        catch (Exception ex) when (ex is not OutOfMemoryException)
        {
            if (EngineRunning) App.Window.ShowError("Couldn't load from the engine", ex.Message);
        }
    }

    /// <summary>Runs an engine action, reporting failures in the window's message bar.</summary>
    protected Task<bool> RunAsync(string failureTitle, Func<ContainerEngine, Task> action)
    {
        if (Engine is not { } engine) return Task.FromResult(false);
        return App.Window.TryAsync(failureTitle, () => action(engine));
    }

    protected static T? Item<T>(object sender) where T : class =>
        (sender as FrameworkElement)?.Tag as T ?? (sender as FrameworkElement)?.DataContext as T;

    protected static void OpenInExplorer(string path) =>
        System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"\"{path}\"") { UseShellExecute = true })?.Dispose();
}
