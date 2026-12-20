using System.Collections.Concurrent;
using System.Collections.ObjectModel;
using System.Text;
using ContainerUI.Controls;
using ContainerUI.Core.Docker;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Core.Util;
using ContainerUI.Helpers;
using ContainerUI.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Navigation;
using Microsoft.Windows.Storage.Pickers;
using Windows.ApplicationModel.DataTransfer;
using VirtualKey = Windows.System.VirtualKey;

namespace ContainerUI.Pages;

public sealed partial class ContainerDetailsPage : EnginePage
{
    private const int MaxLinesPerFlush = 4000;

    private string _id = "";
    private string? _initialTab;
    private ContainerDetails? _details;
    private bool _wasRunning;

    // Logs
    private readonly List<LogLine> _logLines = [];
    private readonly ConcurrentQueue<LogLine> _pendingLines = new();
    private readonly DispatcherQueueTimer _flushTimer;
    private CancellationTokenSource? _logCts;

    // Files
    private string _filesPath = "/";
    private bool _filesLoaded;
    private string? _mountedFolder;

    public ContainerDetailsPage()
    {
        InitializeComponent();
        _flushTimer = DispatcherQueue.CreateTimer();
        _flushTimer.Interval = TimeSpan.FromMilliseconds(150);
        _flushTimer.Tick += (_, _) => FlushLogs();
        TimestampsToggle.IsChecked = App.Settings.ShowTimestamps;
        ApplyLogTemplate();
    }

    public ObservableCollection<LogRow> LogRows { get; } = [];
    public ObservableCollection<EnvRow> EnvRows { get; } = [];
    public ObservableCollection<MountRow> MountRows { get; } = [];
    public ObservableCollection<FileRow> FileRows { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["container"];

    protected override bool ShouldReload(EngineEvent e) =>
        e.ActorId == _id && !e.Action.StartsWith("exec_", StringComparison.Ordinal) &&
        e.Action is not ("attach" or "detach" or "resize" or "top" or "archive-path" or "extract-to-dir" or "copy");

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        if (e.Parameter is ContainerDetailsArgs args)
        {
            _id = args.Id;
            _initialTab = args.Tab;
        }
        if (_initialTab is { } tab)
            Tabs.SelectedItem = Tabs.Items.FirstOrDefault(i => (string)i.Tag == tab) ?? Tabs.Items[0];
    }

    protected override void OnLeaving()
    {
        _logCts?.Cancel();
        _flushTimer.Stop();
    }

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        ContainerDetails details;
        try
        {
            details = await engine.Api.InspectContainerAsync(_id, ct);
        }
        catch (DockerApiException e) when (e.IsNotFound)
        {
            OnLeaving();
            App.Window.ShowMessage("Container deleted", "The container no longer exists.", InfoBarSeverity.Informational);
            if (Frame.CanGoBack) Frame.GoBack();
            return;
        }

        var first = _details is null;
        _id = details.Id;
        _details = details;
        Render(engine, details);

        var running = details.State == ContainerState.Running;
        // Logs follow the container while it runs; when it starts again, read them afresh.
        if (first || (running && !_wasRunning)) StartLogs(engine, details);
        if (FilesPanel.Visibility == Visibility.Visible && (!_filesLoaded || running != _wasRunning)) _ = LoadFilesAsync(_filesPath);
        _wasRunning = running;
    }

    // ---- Overview, environment, mounts, inspect ----

    private void Render(ContainerEngine engine, ContainerDetails d)
    {
        var running = d.State == ContainerState.Running;
        TitleText.Text = d.Name;
        SubtitleText.Text = $"{d.Image} · {d.ShortId}";
        (StateChip.Text, StateChip.Kind) = d.State switch
        {
            ContainerState.Running => (d.Health is { } h ? $"Running ({h})" : "Running", d.Health == "unhealthy" ? ChipKind.Warn : ChipKind.Good),
            ContainerState.Restarting => ("Restarting", ChipKind.Warn),
            ContainerState.Exited when d.ExitCode is int c && c != 0 => ($"Exited ({c})", ChipKind.Bad),
            ContainerState.Exited => ("Exited", ChipKind.Neutral),
            ContainerState.Dead => ("Dead", ChipKind.Bad),
            var s => (s.ToString(), ChipKind.Neutral),
        };
        StartStopIcon.Glyph = running ? "\uE71A" : "\uE768";
        StartStopText.Text = running ? "Stop" : "Start";
        TerminalButton.IsEnabled = running;

        var ports = new StackPanel { Spacing = 2 };
        foreach (var p in d.Ports.OrderBy(p => p.PublicPort ?? int.MaxValue))
        {
            if (p.PublicPort is int pub && p.Protocol == "tcp")
                ports.Children.Add(new HyperlinkButton
                {
                    Content = $"localhost:{pub} → {p.PrivatePort}",
                    NavigateUri = new Uri($"http://localhost:{pub}"),
                    Padding = new Thickness(0),
                });
            else
                ports.Children.Add(DetailsList.Text(p.Label, mono: true));
        }
        if (ports.Children.Count == 0) ports.Children.Add(DetailsList.Text(null));

        var command = string.Join(" ", new[] { d.Entrypoint, d.Command }.Where(s => !string.IsNullOrWhiteSpace(s)));
        var rows = new List<(string, object?)>
        {
            ("Image", d.Image),
            ("Container ID", DetailsList.Text(d.Id, mono: true)),
            ("Created", Fmt.Date(d.Created)),
            (running ? "Started" : "Last started", Fmt.Date(d.StartedAt)),
            ("Command", DetailsList.Text(command, mono: true)),
            ("Working folder", DetailsList.Text(d.WorkingDir, mono: true)),
            ("Ports", ports),
            ("Networks", DetailsList.Lines(d.Networks.Select(n => n.IpAddress is null ? n.Network : $"{n.Network} · {n.IpAddress}"))),
            ("Restart policy", Fmt.Dash(d.RestartPolicy)),
            ("Hostname", Fmt.Dash(d.Hostname)),
        };
        if (d.Health is not null) rows.Add(("Health", d.Health));
        if (d.ComposeProject is not null) rows.Add(("Compose project", $"{d.ComposeProject} · service {d.ComposeService}"));
        DetailsList.Fill(OverviewList, rows);

        RenderEnv();

        MountRows.Clear();
        foreach (var m in d.Mounts)
        {
            var windowsPath = m.Type == "bind" ? engine.ToWindowsPath(m.Source) : null;
            var (kind, source) = m.Type switch
            {
                "volume" => ("Volume", m.Name ?? m.Source),
                "bind" => ("Folder", windowsPath ?? m.Source),
                "tmpfs" => ("Memory (tmpfs)", "—"),
                var t => (t, m.Source),
            };
            MountRows.Add(new MountRow(kind, source, m.Destination, m.ReadWrite ? "Read-write" : "Read-only", windowsPath));
        }
        NoMountsText.Visibility = Fmt.NotVisCount(MountRows.Count);

        InspectText.Text = d.RawJson;
    }

    private void RenderEnv()
    {
        if (_details is null) return;
        var show = ShowSecretsToggle.IsOn;
        EnvRows.Clear();
        foreach (var (name, value) in _details.Environment.OrderBy(e => e.Key, StringComparer.OrdinalIgnoreCase))
        {
            var masked = SecretMasker.MaskValue(name, value);
            EnvRows.Add(new EnvRow(name, value, show ? value : masked, masked != value));
        }
    }

    private void OnShowSecretsToggled(object sender, RoutedEventArgs e) => RenderEnv();

    private void OnCopyEnv(object sender, RoutedEventArgs e) =>
        CopyText(string.Join("\n", EnvRows.Select(r => $"{r.Name}={(ShowSecretsToggle.IsOn ? r.Value : r.Display)}")));

    private void OnCopyInspect(object sender, RoutedEventArgs e) => CopyText(InspectText.Text);

    private void OnOpenMount(object sender, RoutedEventArgs e)
    {
        if (Item<MountRow>(sender) is { WindowsPath: { } path }) OpenInExplorer(path);
    }

    // ---- Tabs ----

    private void OnTabChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        var tab = (string?)sender.SelectedItem?.Tag ?? "overview";
        OverviewPanel.Visibility = Fmt.Vis(tab == "overview");
        LogsPanel.Visibility = Fmt.Vis(tab == "logs");
        EnvPanel.Visibility = Fmt.Vis(tab == "environment");
        MountsPanel.Visibility = Fmt.Vis(tab == "mounts");
        FilesPanel.Visibility = Fmt.Vis(tab == "files");
        InspectPanel.Visibility = Fmt.Vis(tab == "inspect");
        if (tab == "files" && !_filesLoaded && _details is not null) _ = LoadFilesAsync(_filesPath);
        if (tab == "logs") ScrollLogsToEnd();
    }

    // ---- Header actions ----

    private async void OnStartStop(object sender, RoutedEventArgs e)
    {
        if (_details is not { } d) return;
        if (d.State == ContainerState.Running)
        {
            if (!await Dialogs.ConfirmAsync($"Stop {d.Name}?", "The container stops. You can start it again later.", "Stop")) return;
            await RunAsync($"Couldn't stop {d.Name}", en => en.Api.StopContainerAsync(_id, default));
        }
        else
        {
            await RunAsync($"Couldn't start {d.Name}", en => en.Api.StartContainerAsync(_id, default));
        }
    }

    private async void OnRestart(object sender, RoutedEventArgs e) =>
        await RunAsync($"Couldn't restart {_details?.Name}", en => en.Api.RestartContainerAsync(_id, default));

    private async void OnTerminal(object sender, RoutedEventArgs e) =>
        await RunAsync("Couldn't open a terminal", en =>
        {
            TerminalLauncher.Open(en, _id, _details?.Name ?? _id, App.Settings.Shells);
            return Task.CompletedTask;
        });

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (_details is not { } d) return;
        var message = d.State == ContainerState.Running ? "The container is running. It will be stopped and deleted." : "The container will be deleted.";
        if (!await Dialogs.ConfirmAsync($"Delete {d.Name}?", message + " Its volumes are kept.", "Delete")) return;
        if (await RunAsync($"Couldn't delete {d.Name}", en => en.Api.RemoveContainerAsync(_id, force: true, default)) && Frame.CanGoBack)
        {
            OnLeaving();
            Frame.GoBack();
        }
    }

    // ---- Logs ----

    private void StartLogs(ContainerEngine engine, ContainerDetails details)
    {
        _logCts?.Cancel();
        var cts = _logCts = new CancellationTokenSource();
        _logLines.Clear();
        LogRows.Clear();
        _pendingLines.Clear();
        LogStatus.Text = "Loading logs…";
        _flushTimer.Start();
        var follow = details.State is ContainerState.Running or ContainerState.Restarting;
        _ = Task.Run(async () =>
        {
            try
            {
                await foreach (var line in engine.Api.GetLogsAsync(details.Id, details.Tty, follow, cts.Token))
                    _pendingLines.Enqueue(line);
            }
            catch (OperationCanceledException) { }
            catch (Exception ex) when (!cts.IsCancellationRequested)
            {
                DispatcherQueue.TryEnqueue(() => LogStatus.Text = "Couldn't read logs: " + ex.Message);
            }
        });
    }

    private void FlushLogs()
    {
        if (_pendingLines.IsEmpty)
        {
            if (LogStatus.Text == "Loading logs…" || LogStatus.Text.EndsWith("lines", StringComparison.Ordinal)) UpdateLogStatus();
            return;
        }
        var added = false;
        for (var i = 0; i < MaxLinesPerFlush && _pendingLines.TryDequeue(out var line); i++)
        {
            _logLines.Add(line);
            if (LogMatches(line))
            {
                LogRows.Add(new LogRow(line));
                added = true;
            }
        }
        UpdateLogStatus();
        if (added) ScrollLogsToEnd();
    }

    private void UpdateLogStatus() =>
        LogStatus.Text = LogRows.Count == _logLines.Count ? $"{_logLines.Count:N0} lines" : $"{LogRows.Count:N0} of {_logLines.Count:N0} lines";

    private bool LogMatches(LogLine line)
    {
        var stream = LogStreamBox.SelectedIndex;
        if (stream == 1 && line.Stream != LogStream.Stdout) return false;
        if (stream == 2 && line.Stream != LogStream.Stderr) return false;
        var search = LogSearch.Text;
        return string.IsNullOrEmpty(search) || line.Text.Contains(search, StringComparison.OrdinalIgnoreCase);
    }

    private void RefilterLogs()
    {
        LogRows.Clear();
        foreach (var line in _logLines.Where(LogMatches)) LogRows.Add(new LogRow(line));
        UpdateLogStatus();
        ScrollLogsToEnd();
    }

    private void ScrollLogsToEnd()
    {
        if (FollowToggle.IsChecked == true && LogRows.Count > 0 && LogsPanel.Visibility == Visibility.Visible)
            LogList.ScrollIntoView(LogRows[^1]);
    }

    private void OnLogFilterChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => RefilterLogs();
    private void OnLogStreamChanged(object sender, SelectionChangedEventArgs e) { if (IsLoaded) RefilterLogs(); }
    private void OnFollowToggled(object sender, RoutedEventArgs e) => ScrollLogsToEnd();

    private void OnTimestampsToggled(object sender, RoutedEventArgs e) => ApplyLogTemplate();

    private void ApplyLogTemplate() =>
        LogList.ItemTemplate = (DataTemplate)Resources[TimestampsToggle.IsChecked == true ? "LogWithTime" : "LogNoTime"];

    private string LogText(IEnumerable<LogRow> rows)
    {
        var withTime = TimestampsToggle.IsChecked == true;
        var sb = new StringBuilder();
        foreach (var r in rows) sb.Append(withTime && r.Time.Length > 0 ? r.Time + " " : "").Append(r.Text).Append('\n');
        return sb.ToString();
    }

    private void OnCopyLogs(object sender, RoutedEventArgs e)
    {
        var rows = LogList.SelectedItems.Count > 0 ? LogList.SelectedItems.Cast<LogRow>().OrderBy(LogRows.IndexOf) : LogRows.AsEnumerable();
        CopyText(LogText(rows));
    }

    private async void OnSaveLogs(object sender, RoutedEventArgs e)
    {
        var picker = new FileSavePicker(App.Window.AppWindow.Id) { SuggestedFileName = $"{_details?.Name ?? "container"}-logs" };
        picker.FileTypeChoices.Add("Text file", [".log", ".txt"]);
        var result = await picker.PickSaveFileAsync();
        if (result is null) return;
        var text = LogText(LogRows);
        await App.Window.TryAsync("Couldn't save the logs", () => File.WriteAllTextAsync(result.Path, text));
    }

    // ---- Files ----

    private async Task LoadFilesAsync(string path)
    {
        if (Engine is not { } engine || _details is null) return;
        _filesLoaded = true;
        _filesPath = path;
        ShowPath(path);
        UpButton.IsEnabled = path != "/";
        UpdateMountNote(engine);

        var running = _details.State == ContainerState.Running;
        UploadButton.IsEnabled = DownloadButton.IsEnabled = running;
        if (!running)
        {
            FileRows.Clear();
            ShowFilesMessage("Start the container to browse its files.");
            return;
        }

        ShowFilesMessage("", busy: true);
        try
        {
            var entries = await engine.Api.ListFilesAsync(_id, path, default);
            if (_filesPath != path) return;
            FileRows.Clear();
            foreach (var entry in entries) FileRows.Add(new FileRow(entry, FileListing.Combine(path, entry.Name)));
            ShowFilesMessage(FileRows.Count == 0 ? "This folder is empty." : null);
        }
        catch (Exception ex) when (ex is DockerApiException or IOException or HttpRequestException or TimeoutException)
        {
            FileRows.Clear();
            ShowFilesMessage(ex.Message);
        }
    }

    private void ShowFilesMessage(string? message, bool busy = false)
    {
        FilesMessage.Visibility = message is null ? Visibility.Collapsed : Visibility.Visible;
        FilesMessageText.Text = message ?? "";
        FilesProgress.IsActive = busy;
        FilesProgress.Visibility = Fmt.Vis(busy);
    }

    private void UpdateMountNote(ContainerEngine engine)
    {
        _mountedFolder = null;
        var mount = _details?.Mounts
            .Where(m => m.Type == "bind" && (_filesPath == m.Destination || _filesPath.StartsWith(m.Destination.TrimEnd('/') + "/", StringComparison.Ordinal)))
            .OrderByDescending(m => m.Destination.Length)
            .FirstOrDefault();
        if (mount is not null && engine.ToWindowsPath(mount.Source) is { } root)
        {
            var rest = _filesPath[mount.Destination.TrimEnd('/').Length..].Trim('/').Replace('/', '\\');
            _mountedFolder = rest.Length == 0 ? root : Path.Combine(root, rest);
        }
        MountNote.IsOpen = _mountedFolder is not null;
        MountNote.Message = _mountedFolder is null ? "" : $"This folder is mounted from {_mountedFolder}";
    }

    private void OnOpenMountedFolder(object sender, RoutedEventArgs e)
    {
        if (_mountedFolder is not null) OpenInExplorer(_mountedFolder);
    }

    private void OnFolderUp(object sender, RoutedEventArgs e) => _ = LoadFilesAsync(FileListing.Parent(_filesPath));
    private void OnFilesRefresh(object sender, RoutedEventArgs e) => _ = LoadFilesAsync(_filesPath);

    // ---- Path bar: a breadcrumb, or a text box while typing a path ----

    private sealed class Crumb(string label, string path)
    {
        public string Path { get; } = path;
        public override string ToString() => label;
    }

    private void ShowPath(string path)
    {
        var crumbs = new List<Crumb> { new("/", "/") };
        var current = "";
        foreach (var part in path.Split('/', StringSplitOptions.RemoveEmptyEntries))
        {
            current += "/" + part;
            crumbs.Add(new Crumb(part, current));
        }
        PathCrumbs.ItemsSource = crumbs;
        PathBox.Text = path;
        SetPathEditing(false);
    }

    private void SetPathEditing(bool editing)
    {
        PathCrumbs.Visibility = Fmt.NotVis(editing);
        PathBox.Visibility = Fmt.Vis(editing);
        if (!editing) return;
        PathBox.Text = _filesPath;
        PathBox.Focus(FocusState.Programmatic);
        PathBox.SelectAll();
    }

    private void OnCrumbClicked(BreadcrumbBar sender, BreadcrumbBarItemClickedEventArgs args)
    {
        if (args.Item is Crumb crumb && crumb.Path != _filesPath) _ = LoadFilesAsync(crumb.Path);
    }

    private void OnPathBarTapped(object sender, TappedRoutedEventArgs e)
    {
        // Clicks on a crumb navigate; clicks on the empty space switch to typing.
        for (var element = e.OriginalSource as DependencyObject; element is not null && element != PathBar;
             element = Microsoft.UI.Xaml.Media.VisualTreeHelper.GetParent(element))
            if (element is BreadcrumbBarItem or TextBox) return;
        if (PathBox.Visibility != Visibility.Visible) SetPathEditing(true);
    }

    private void OnPathKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            var path = PathBox.Text.Trim();
            _ = LoadFilesAsync(path.StartsWith('/') ? path : "/" + path);
            e.Handled = true;
        }
        else if (e.Key == VirtualKey.Escape)
        {
            SetPathEditing(false);
            e.Handled = true;
        }
    }

    private void OnPathBoxLostFocus(object sender, RoutedEventArgs e) => SetPathEditing(false);

    private void OnFileSelectionChanged(object sender, SelectionChangedEventArgs e) =>
        DownloadText.Text = FileList.SelectedItem is FileRow { Entry.IsDirectory: false } ? "Download file" : "Download folder";

    private void OpenSelected()
    {
        if (FileList.SelectedItem is FileRow { Entry.IsDirectory: true } row) _ = LoadFilesAsync(row.Path);
    }

    private void OnFileDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if ((e.OriginalSource as FrameworkElement)?.DataContext is FileRow row)
        {
            FileList.SelectedItem = row;
            OpenSelected();
        }
    }

    private void OnFileKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter) { OpenSelected(); e.Handled = true; }
        else if (e.Key == VirtualKey.Back) { OnFolderUp(sender, e); e.Handled = true; }
    }

    private async void OnUpload(object sender, RoutedEventArgs e)
    {
        var picker = new FileOpenPicker(App.Window.AppWindow.Id);
        picker.FileTypeFilter.Add("*");
        var files = await picker.PickMultipleFilesAsync();
        if (files is null || files.Count == 0) return;
        var target = _filesPath;
        if (await RunAsync("Couldn't upload", en => en.Api.UploadAsync(_id, target, files.Select(f => f.Path), default)))
        {
            App.Window.ShowMessage("Uploaded", $"{Fmt.Count(files.Count, "file")} copied to {target}.");
            await LoadFilesAsync(target);
        }
    }

    private async void OnDownload(object sender, RoutedEventArgs e)
    {
        var source = (FileList.SelectedItem as FileRow)?.Path ?? _filesPath;
        var picker = new FolderPicker(App.Window.AppWindow.Id);
        var folder = await picker.PickSingleFolderAsync();
        if (folder is null) return;
        if (await RunAsync("Couldn't download", en => en.Api.DownloadAsync(_id, source, folder.Path, default)))
        {
            var open = new Button { Content = "Open folder" };
            open.Click += (_, _) => OpenInExplorer(folder.Path);
            App.Window.ShowMessage("Downloaded", $"{source} was copied to {folder.Path}.", InfoBarSeverity.Success, open);
        }
    }

    private static void CopyText(string text)
    {
        var data = new DataPackage();
        data.SetText(text);
        Clipboard.SetContent(data);
    }
}
