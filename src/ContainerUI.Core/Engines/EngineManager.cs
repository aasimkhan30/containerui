using System.Collections.Concurrent;
using ContainerUI.Core.Models;
using ContainerUI.Core.Settings;

namespace ContainerUI.Core.Engines;

/// <summary>
/// Owns the engines, tracks which one is selected and whether it is reachable, and relays its live events.
/// Events are raised on background threads.
/// </summary>
public sealed class EngineManager : IDisposable
{
    private static readonly TimeSpan PollInterval = TimeSpan.FromSeconds(4);
    private static readonly TimeSpan StartupGrace = TimeSpan.FromMinutes(3);

    private readonly object _gate = new();
    private Dictionary<EngineKind, ContainerEngine> _engines = [];
    private AppSettings _settings;
    private CancellationTokenSource _loopCts = new();
    private SemaphoreSlim _poke = new(0);
    private bool _busy;
    private bool _autoStartPending;
    private DateTimeOffset _startingSince;

    public EngineManager(AppSettings settings)
    {
        _settings = settings;
        _autoStartPending = settings.AutoStartEngine;
        Build(settings);
        var initial = settings.IsEnabled(settings.DefaultEngine) ? settings.DefaultEngine : _engines.Keys.FirstOrDefault();
        Current = _engines.GetValueOrDefault(initial);
    }

    public IReadOnlyList<ContainerEngine> Engines { get { lock (_gate) return _engines.Values.OrderBy(e => e.Kind).ToList(); } }
    public ContainerEngine? Current { get; private set; }
    public EngineState State { get; private set; } = EngineState.Connecting;
    public string? StatusMessage { get; private set; }
    public EngineVersionInfo? Version { get; private set; }

    /// <summary>Last known state of every enabled engine, for the engine picker.</summary>
    public IReadOnlyDictionary<EngineKind, bool> Reachable => _reachable;
    private readonly ConcurrentDictionary<EngineKind, bool> _reachable = new();

    public event EventHandler? StateChanged;
    public event EventHandler<EngineEvent>? EventReceived;

    public void Start() => _ = Task.Run(() => LoopAsync(_loopCts.Token));

    public void ApplySettings(AppSettings settings)
    {
        var currentKind = Current?.Kind;
        _settings = settings;
        var old = _engines;
        Build(settings);
        Current = currentKind is EngineKind k && _engines.TryGetValue(k, out var e) ? e
            : _engines.GetValueOrDefault(settings.DefaultEngine) ?? _engines.Values.FirstOrDefault();
        Restartloop();
        foreach (var engine in old.Values) engine.Dispose();
    }

    public void Select(EngineKind kind)
    {
        if (!_engines.TryGetValue(kind, out var engine) || engine == Current) return;
        Current = engine;
        Version = null;
        SetState(EngineState.Connecting, null);
        Restartloop();
    }

    /// <summary>Checks the engine right away instead of waiting for the next poll.</summary>
    public void Refresh() => _poke.Release();

    public Task StartCurrentAsync() => RunEngineCommandAsync(EngineState.Starting, (e, ct) => e.StartAsync(ct));
    public Task RestartCurrentAsync() => RunEngineCommandAsync(EngineState.Restarting, (e, ct) => e.RestartAsync(ct));

    private async Task RunEngineCommandAsync(EngineState state, Func<ContainerEngine, CancellationToken, Task> action)
    {
        var engine = Current ?? throw new InvalidOperationException("No engine is selected.");
        lock (_gate) _busy = true;
        SetState(state, null);
        try
        {
            await action(engine, CancellationToken.None);
            _startingSince = DateTimeOffset.UtcNow;
            SetState(EngineState.Starting, null);
        }
        catch (Exception e)
        {
            SetState(EngineState.Error, e.Message);
            throw;
        }
        finally
        {
            lock (_gate) _busy = false;
            Refresh();
        }
    }

    private void Build(AppSettings settings)
    {
        var engines = new Dictionary<EngineKind, ContainerEngine>();
        foreach (var kind in Enum.GetValues<EngineKind>())
            if (settings.IsEnabled(kind)) engines[kind] = ContainerEngine.Create(kind, settings);
        lock (_gate) _engines = engines;
    }

    private void Restartloop()
    {
        var old = _loopCts;
        _loopCts = new CancellationTokenSource();
        old.Cancel();
        old.Dispose();
        _poke = new SemaphoreSlim(0);
        Start();
    }

    private void SetState(EngineState state, string? message)
    {
        if (State == state && StatusMessage == message) return;
        State = state;
        StatusMessage = message;
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    private async Task LoopAsync(CancellationToken ct)
    {
        _ = Task.Run(() => CheckOthersAsync(ct), ct);
        while (!ct.IsCancellationRequested)
        {
            try
            {
                var engine = Current;
                bool busy;
                lock (_gate) busy = _busy;
                if (engine is null)
                {
                    SetState(EngineState.Error, "No engines are turned on. Turn one on in Settings.");
                }
                else if (!busy)
                {
                    if (await engine.Api.PingAsync(ct))
                    {
                        _reachable[engine.Kind] = true;
                        _autoStartPending = false;
                        Version = await engine.Api.GetVersionAsync(ct);
                        SetState(EngineState.Running, null);
                        await foreach (var ev in engine.Api.MonitorEventsAsync(ct))
                            EventReceived?.Invoke(this, ev);
                        // The event stream ended: the engine went away. Fall through and check again.
                        continue;
                    }

                    _reachable[engine.Kind] = false;
                    var starting = State is EngineState.Starting or EngineState.Restarting && DateTimeOffset.UtcNow - _startingSince < StartupGrace;
                    if (!starting)
                    {
                        if (_autoStartPending && engine.Kind == _settings.DefaultEngine)
                        {
                            _autoStartPending = false;
                            _ = StartCurrentAsync().ContinueWith(_ => { }, TaskScheduler.Default);
                        }
                        else if (State != EngineState.Error || StatusMessage is null)
                        {
                            var why = await engine.DiagnoseAsync(ct);
                            SetState(EngineState.Stopped, why);
                        }
                    }
                }
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested)
            {
                return;
            }
            catch (Exception e)
            {
                if (State == EngineState.Running) SetState(EngineState.Stopped, null);
                else if (State is not (EngineState.Starting or EngineState.Restarting)) SetState(EngineState.Stopped, e.Message);
            }

            try { await _poke.WaitAsync(PollInterval, ct); }
            catch (OperationCanceledException) { return; }
        }
    }

    private async Task CheckOthersAsync(CancellationToken ct)
    {
        foreach (var e in Engines.Where(e => e != Current))
        {
            try { _reachable[e.Kind] = await e.Api.PingAsync(ct); }
            catch (OperationCanceledException) { return; }
            catch { _reachable[e.Kind] = false; }
        }
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    public void Dispose()
    {
        _loopCts.Cancel();
        foreach (var e in _engines.Values) e.Dispose();
    }
}
