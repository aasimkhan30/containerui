using System.Collections.ObjectModel;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Helpers;
using ContainerUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Pages;

public sealed partial class VolumesPage : EnginePage
{
    private List<VolumeRow> _all = [];

    public VolumesPage()
    {
        InitializeComponent();
        NavigationCacheMode = Microsoft.UI.Xaml.Navigation.NavigationCacheMode.Enabled;
    }

    public ObservableCollection<VolumeRow> Rows { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["volume", "container"];

    protected override bool ShouldReload(EngineEvent e) => e.Type == "volume" || e.Action is "create" or "destroy";

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        var volumesTask = engine.Api.ListVolumesAsync(ct);
        var containers = await engine.Api.ListContainersAsync(ct);
        var volumes = await volumesTask;
        var usedBy = containers.SelectMany(c => c.VolumeNames.Select(v => (Volume: v, c.Name)))
            .GroupBy(x => x.Volume).ToDictionary(g => g.Key, g => (IReadOnlyList<string>)g.Select(x => x.Name).Order().ToList());
        _all = volumes.OrderBy(v => v.Name, StringComparer.OrdinalIgnoreCase)
            .Select(v => new VolumeRow(v, usedBy.GetValueOrDefault(v.Name) ?? [])).ToList();
        var size = volumes.Sum(v => v.Size ?? 0);
        CountText.Text = $"{Fmt.Count(volumes.Count, "volume")}{(size > 0 ? " · " + Fmt.Size(size) : "")}";
        Apply();
    }

    private void Apply()
    {
        var search = SearchBox.Text.Trim();
        var rows = _all.Where(r => search.Length == 0 || r.Name.Contains(search, StringComparison.OrdinalIgnoreCase) || r.Project.Contains(search, StringComparison.OrdinalIgnoreCase)).ToList();
        var selected = (List.SelectedItem as VolumeRow)?.Name;
        CollectionSync.Sync(Rows, rows, r => r.Name, (a, b) => a.Signature == b.Signature);
        if (selected is not null && List.SelectedItem is null) List.SelectedItem = Rows.FirstOrDefault(r => r.Name == selected);
        EmptyText.Visibility = Fmt.NotVisCount(Rows.Count);
        EmptyText.Text = _all.Count == 0 ? "No volumes yet" : "No volumes match";
    }

    private void OnSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => Apply();

    private void OnSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (List.SelectedItem is not VolumeRow row)
        {
            PaneTitle.Text = "Select a volume";
            PaneList.Children.Clear();
            return;
        }
        PaneTitle.Text = row.Name;
        DetailsList.Fill(PaneList, [
            ("Driver", row.Driver),
            ("Size", row.Size),
            ("Created", Fmt.Date(row.Model.Created)),
            ("Used by", DetailsList.Lines(row.UsedBy)),
            ("Path in engine", DetailsList.Text(row.Model.Mountpoint, mono: true)),
            ("Labels", DetailsList.Lines(row.Model.Labels.OrderBy(l => l.Key).Select(l => $"{l.Key}={l.Value}"), mono: true)),
        ], labelWidth: 90);
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (Item<VolumeRow>(sender) is not { } row) return;
        if (row.UsedBy.Count > 0)
        {
            App.Window.ShowError($"{row.Name} is in use", $"Delete {string.Join(", ", row.UsedBy)} first.");
            return;
        }
        if (!await Dialogs.ConfirmAsync($"Delete {row.Name}?", "The volume and all the data in it are deleted. This can't be undone.", "Delete")) return;
        await RunAsync($"Couldn't delete {row.Name}", en => en.Api.RemoveVolumeAsync(row.Name, default));
    }

    private async void OnPrune(object sender, RoutedEventArgs e)
    {
        var unused = _all.Count(r => r.UsedBy.Count == 0);
        if (unused == 0)
        {
            App.Window.ShowMessage("Nothing to remove", "Every volume is used by a container.", InfoBarSeverity.Informational);
            return;
        }
        if (!await Dialogs.ConfirmAsync($"Delete {Fmt.Count(unused, "unused volume")}?",
                "Volumes that no container uses are deleted with all their data. This can't be undone.", "Delete")) return;
        await RunAsync("Couldn't remove volumes", en => en.Api.PruneVolumesAsync(default));
    }

    private async void OnCreate(object sender, RoutedEventArgs e)
    {
        var box = new TextBox { Header = "Name", PlaceholderText = "e.g. pg-data", Width = 360 };
        var dialog = Dialogs.Create("Create volume", box);
        dialog.PrimaryButtonText = "Create";
        dialog.CloseButtonText = "Cancel";
        dialog.DefaultButton = ContentDialogButton.Primary;
        if (await Dialogs.ShowAsync(dialog) != ContentDialogResult.Primary || box.Text.Trim() is not { Length: > 0 } name) return;
        await RunAsync($"Couldn't create {name}", en => en.Api.CreateVolumeAsync(name, default));
    }
}
