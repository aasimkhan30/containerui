using System.Collections.ObjectModel;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Helpers;
using ContainerUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Pages;

public sealed partial class ImagesPage : EnginePage
{
    private List<ImageRow> _all = [];
    private int _paneVersion;

    public ImagesPage()
    {
        InitializeComponent();
        NavigationCacheMode = Microsoft.UI.Xaml.Navigation.NavigationCacheMode.Enabled;
    }

    public ObservableCollection<ImageRow> Rows { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["image", "container"];

    protected override bool ShouldReload(EngineEvent e) =>
        e.Type == "image" || e.Action is "create" or "destroy";

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        var imagesTask = engine.Api.ListImagesAsync(ct);
        var containers = await engine.Api.ListContainersAsync(ct);
        var images = await imagesTask;
        var usedBy = containers.GroupBy(c => c.ImageId).ToDictionary(g => g.Key, g => (IReadOnlyList<string>)g.Select(c => c.Name).Order().ToList());
        _all = images
            .OrderBy(i => i.IsDangling ? 1 : 0).ThenBy(i => i.Repository, StringComparer.OrdinalIgnoreCase).ThenBy(i => i.Tag)
            .Select(i => new ImageRow(i, usedBy.GetValueOrDefault(i.Id) ?? []))
            .ToList();
        var totalSize = images.DistinctBy(i => i.Id).Sum(i => i.Size);
        CountText.Text = $"{Fmt.Count(images.Select(i => i.Id).Distinct().Count(), "image")} · {Fmt.Size(totalSize)}";
        Apply();
    }

    private void Apply()
    {
        var search = SearchBox.Text.Trim();
        var rows = _all.Where(r => search.Length == 0 || r.Model.Reference.Contains(search, StringComparison.OrdinalIgnoreCase) || r.ShortId.StartsWith(search, StringComparison.OrdinalIgnoreCase)).ToList();
        var selected = (List.SelectedItem as ImageRow)?.Key;
        CollectionSync.Sync(Rows, rows, r => r.Key, (a, b) => a.Signature == b.Signature);
        if (selected is not null && List.SelectedItem is null)
            List.SelectedItem = Rows.FirstOrDefault(r => r.Key == selected);
        EmptyText.Visibility = Fmt.NotVisCount(Rows.Count);
        EmptyText.Text = _all.Count == 0 ? "No images yet" : "No images match";
    }

    private void OnSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => Apply();

    private async void OnSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        var version = ++_paneVersion;
        if (List.SelectedItem is not ImageRow row || Engine is not { } engine)
        {
            PaneTitle.Text = "Select an image";
            PaneList.Children.Clear();
            return;
        }
        PaneTitle.Text = row.Model.Reference;
        try
        {
            var d = await engine.Api.InspectImageAsync(row.Model.Id, default);
            if (version != _paneVersion) return;
            DetailsList.Fill(PaneList, [
                ("Image ID", DetailsList.Text(row.ShortId, mono: true)),
                ("Platform", d.Platform),
                ("Size", row.Size),
                ("Created", Fmt.Date(row.Model.Created)),
                ("Entrypoint", DetailsList.Text(d.Entrypoint, mono: true)),
                ("Command", DetailsList.Text(d.Command, mono: true)),
                ("Ports", DetailsList.Lines(d.ExposedPorts, mono: true)),
                ("Used by", DetailsList.Lines(row.UsedBy)),
                ("Environment", DetailsList.Lines(d.Environment, mono: true)),
            ], labelWidth: 90);
        }
        catch (Exception ex) when (ex is DockerApiException or HttpRequestException or TimeoutException)
        {
            if (version == _paneVersion) DetailsList.Fill(PaneList, [("Error", ex.Message)], labelWidth: 90);
        }
    }

    private void OnRunImage(object sender, RoutedEventArgs e)
    {
        if (Item<ImageRow>(sender) is { } row)
            App.Window.Navigate(typeof(RunContainerPage), new RunContainerArgs(row.Model.IsDangling ? row.Model.Id : row.Model.Reference));
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (Item<ImageRow>(sender) is not { } row) return;
        var usedNote = row.UsedBy.Count > 0
            ? $" It's used by {string.Join(", ", row.UsedBy)}; delete those containers first."
            : "";
        if (!await Dialogs.ConfirmAsync($"Delete {row.Model.Reference}?", "The image is deleted from this engine." + usedNote, "Delete")) return;
        // Delete by name when tagged, so other tags of the same image are kept.
        await RunAsync($"Couldn't delete {row.Model.Reference}", en => en.Api.RemoveImageAsync(row.Model.IsDangling ? row.Model.Id : row.Model.Reference, force: false, default));
    }

    private async void OnPruneDangling(object sender, RoutedEventArgs e)
    {
        if (!await Dialogs.ConfirmAsync("Remove untagged images?", "Images with no name or tag that no container uses are deleted.", "Remove")) return;
        await RunAsync("Couldn't remove images", en => en.Api.PruneImagesAsync(allUnused: false, default));
    }

    private async void OnPruneUnused(object sender, RoutedEventArgs e)
    {
        if (!await Dialogs.ConfirmAsync("Remove all unused images?", "Every image that no container uses is deleted, including tagged ones. You'll need to download them again to use them.", "Remove")) return;
        await RunAsync("Couldn't remove images", en => en.Api.PruneImagesAsync(allUnused: true, default));
    }

    private async void OnPull(object sender, RoutedEventArgs e)
    {
        var box = new TextBox { PlaceholderText = "e.g. postgres:16 or ghcr.io/org/app:latest", Width = 380 };
        var dialog = Dialogs.Create("Pull image", box);
        dialog.PrimaryButtonText = "Pull";
        dialog.CloseButtonText = "Cancel";
        dialog.DefaultButton = ContentDialogButton.Primary;
        if (await Dialogs.ShowAsync(dialog) != ContentDialogResult.Primary || box.Text.Trim() is not { Length: > 0 } image) return;

        PullPanel.Visibility = Visibility.Visible;
        PullText.Text = $"Downloading {image}…";
        PullProgress.IsIndeterminate = true;
        var layers = new Dictionary<string, (long Current, long Total)>();
        var progress = new Progress<PullProgress>(p =>
        {
            if (p.Id is null || p.Total is not > 0) return;
            layers[p.Id] = (p.Current ?? 0, p.Total.Value);
            var total = layers.Values.Sum(l => l.Total);
            PullProgress.IsIndeterminate = false;
            PullProgress.Value = 100.0 * layers.Values.Sum(l => Math.Min(l.Current, l.Total)) / total;
        });
        var ok = await RunAsync($"Couldn't pull {image}", en => en.Api.PullImageAsync(image, progress, default));
        PullPanel.Visibility = Visibility.Collapsed;
        if (ok) App.Window.ShowMessage("Image downloaded", $"{image} is ready to run.");
    }
}
