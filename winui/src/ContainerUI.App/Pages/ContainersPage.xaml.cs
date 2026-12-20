using System.Collections.ObjectModel;
using ContainerUI.Core.Docker;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace ContainerUI.Pages;

public sealed partial class ContainersPage : EnginePage
{
    private IReadOnlyList<ContainerSummary> _all = [];

    public ContainersPage()
    {
        InitializeComponent();
        NavigationCacheMode = Microsoft.UI.Xaml.Navigation.NavigationCacheMode.Enabled;
    }

    public ObservableCollection<ContainerGroup> Groups { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["container"];

    // Exec, attach and file copies don't change the list.
    protected override bool ShouldReload(EngineEvent e) =>
        !e.Action.StartsWith("exec_", StringComparison.Ordinal) &&
        e.Action is not ("attach" or "detach" or "resize" or "top" or "archive-path" or "extract-to-dir" or "export" or "copy");

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        _all = await engine.Api.ListContainersAsync(ct);
        Apply();
    }

    private void Apply()
    {
        var search = SearchBox.Text.Trim();
        var filter = FilterBox.SelectedIndex;
        bool Matches(ContainerSummary c) =>
            (filter == 0 || (filter == 1) == c.IsRunning) &&
            (search.Length == 0 ||
             c.Name.Contains(search, StringComparison.OrdinalIgnoreCase) ||
             c.Image.Contains(search, StringComparison.OrdinalIgnoreCase) ||
             (c.ComposeProject?.Contains(search, StringComparison.OrdinalIgnoreCase) ?? false) ||
             c.Id.StartsWith(search, StringComparison.OrdinalIgnoreCase));

        var groups = _all
            .GroupBy(c => c.ComposeProject ?? ContainerGroup.StandaloneKey)
            .OrderBy(g => g.Key == ContainerGroup.StandaloneKey ? 1 : 0)
            .ThenBy(g => g.Key, StringComparer.OrdinalIgnoreCase)
            .Select(g => (g.Key, Total: g.Count(), Running: g.Count(c => c.IsRunning),
                Rows: g.Where(Matches).OrderBy(c => c.IsRunning ? 0 : 1).ThenBy(c => c.ComposeService ?? c.Name, StringComparer.OrdinalIgnoreCase).Select(c => new ContainerRow(c)).ToList()))
            .Where(g => g.Rows.Count > 0)
            .ToList();

        var existing = Groups.ToDictionary(g => g.Key);
        var updated = groups.Select(g =>
        {
            var group = existing.GetValueOrDefault(g.Key) ?? new ContainerGroup(g.Key);
            group.Update(g.Rows, g.Total, g.Running);
            return group;
        }).ToList();
        Helpers.CollectionSync.Sync(Groups, updated, g => g.Key, ReferenceEquals);

        var running = _all.Count(c => c.IsRunning);
        CountText.Text = _all.Count == 0 ? "" : $"{running} running · {_all.Count} total";
        EmptyPanel.Visibility = Groups.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        EmptyTitle.Text = _all.Count == 0 ? "No containers yet" : "No containers match";
        EmptyRunButton.Visibility = _all.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => Apply();
    private void OnFilterChanged(object sender, SelectionChangedEventArgs e) { if (IsLoaded) Apply(); }

    private void OnRun(object sender, RoutedEventArgs e) => App.Window.Navigate(typeof(RunContainerPage));

    private void OnRowClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is ContainerRow row) App.Window.OpenContainer(row.Id);
    }

    private void OnDetails(object sender, RoutedEventArgs e) { if (Item<ContainerRow>(sender) is { } r) App.Window.OpenContainer(r.Id); }
    private void OnLogs(object sender, RoutedEventArgs e) { if (Item<ContainerRow>(sender) is { } r) App.Window.OpenContainer(r.Id, "logs"); }
    private void OnFiles(object sender, RoutedEventArgs e) { if (Item<ContainerRow>(sender) is { } r) App.Window.OpenContainer(r.Id, "files"); }

    private void OnCopyId(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerRow>(sender) is not { } r) return;
        var data = new DataPackage();
        data.SetText(r.Id);
        Clipboard.SetContent(data);
    }

    private async void OnStartStop(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerRow>(sender) is not { } r) return;
        if (r.IsRunning)
        {
            if (!await Dialogs.ConfirmAsync($"Stop {r.Name}?", "The container stops. You can start it again later.", "Stop")) return;
            await RunAsync($"Couldn't stop {r.Name}", en => en.Api.StopContainerAsync(r.Id, default));
        }
        else
        {
            await RunAsync($"Couldn't start {r.Name}", en => en.Api.StartContainerAsync(r.Id, default));
        }
    }

    private async void OnRestart(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerRow>(sender) is { } r)
            await RunAsync($"Couldn't restart {r.Name}", en => en.Api.RestartContainerAsync(r.Id, default));
    }

    private void OnTerminal(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerRow>(sender) is { } r && Engine is { } engine)
            _ = App.Window.TryAsync("Couldn't open a terminal", () =>
            {
                TerminalLauncher.Open(engine, r.Id, r.Name, App.Settings.Shells);
                return Task.CompletedTask;
            });
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerRow>(sender) is not { } r) return;
        var message = r.IsRunning ? "The container is running. It will be stopped and deleted." : "The container will be deleted.";
        if (!await Dialogs.ConfirmAsync($"Delete {r.Name}?", message + " Its volumes are kept.", "Delete")) return;
        await RunAsync($"Couldn't delete {r.Name}", en => en.Api.RemoveContainerAsync(r.Id, force: true, default));
    }

    private async void OnRemoveStopped(object sender, RoutedEventArgs e)
    {
        var stopped = _all.Count(c => !c.IsRunning);
        if (stopped == 0)
        {
            App.Window.ShowMessage("Nothing to remove", "There are no stopped containers.", InfoBarSeverity.Informational);
            return;
        }
        if (!await Dialogs.ConfirmAsync($"Delete {Helpers.Fmt.Count(stopped, "stopped container")}?",
                "Every container that isn't running is deleted. Their volumes are kept.", "Delete")) return;
        await RunAsync("Couldn't remove stopped containers", en => en.Api.PruneContainersAsync(default));
    }

    // Row buttons show only while the pointer is over the row, to keep the list quiet.
    private void OnRowPointerEntered(object sender, Microsoft.UI.Xaml.Input.PointerRoutedEventArgs e) => SetRowActions(sender, 1);
    private void OnRowPointerExited(object sender, Microsoft.UI.Xaml.Input.PointerRoutedEventArgs e) => SetRowActions(sender, 0);

    private static void SetRowActions(object sender, double opacity)
    {
        if ((sender as Grid)?.Children.OfType<StackPanel>().LastOrDefault() is { } actions) actions.Opacity = opacity;
    }

    private void OnGroupToggle(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is not { } g) return;
        if (g.AnyRunning) OnGroupStop(sender, e);
        else OnGroupStart(sender, e);
    }

    private async void OnGroupStart(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is { } g)
            await RunAsync($"Couldn't start {g.Title}", en => ComposeActions.StartAsync(en.Api, g.Key, default));
    }

    private async void OnGroupStop(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is not { } g) return;
        if (!await Dialogs.ConfirmAsync($"Stop {g.Title}?", "All of the project's running containers stop.", "Stop")) return;
        await RunAsync($"Couldn't stop {g.Title}", en => ComposeActions.StopAsync(en.Api, g.Key, default));
    }

    private async void OnGroupRestart(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is { } g)
            await RunAsync($"Couldn't restart {g.Title}", en => ComposeActions.RestartAsync(en.Api, g.Key, default));
    }

    private async void OnGroupDown(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is not { } g) return;
        if (!await Dialogs.ConfirmAsync($"Take down {g.Title}?",
                "The project's containers and networks are stopped and deleted, like \"compose down\". Volumes are kept.", "Down")) return;
        await RunAsync($"Couldn't take down {g.Title}", en => ComposeActions.DownAsync(en.Api, g.Key, default));
    }

    private void OnGroupFolder(object sender, RoutedEventArgs e)
    {
        if (Item<ContainerGroup>(sender) is not { WorkingDir: { } dir } || Engine is not { } engine) return;
        var path = engine.ToWindowsPath(dir);
        if (path is null) App.Window.ShowError("Can't open the folder", $"{dir} isn't a folder on this PC.");
        else OpenInExplorer(path);
    }
}
