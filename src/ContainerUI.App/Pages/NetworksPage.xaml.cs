using System.Collections.ObjectModel;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Helpers;
using ContainerUI.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace ContainerUI.Pages;

public sealed partial class NetworksPage : EnginePage
{
    private List<NetworkRow> _all = [];

    public NetworksPage()
    {
        InitializeComponent();
        NavigationCacheMode = Microsoft.UI.Xaml.Navigation.NavigationCacheMode.Enabled;
    }

    public ObservableCollection<NetworkRow> Rows { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["network", "container"];

    protected override bool ShouldReload(EngineEvent e) => e.Type == "network" || e.Action is "start" or "die" or "destroy";

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        var networks = await engine.Api.ListNetworksAsync(ct);
        _all = networks.Select(n => new NetworkRow(n)).ToList();
        CountText.Text = Fmt.Count(networks.Count, "network");
        Apply();
    }

    private void Apply()
    {
        var search = SearchBox.Text.Trim();
        var rows = _all.Where(r => search.Length == 0 || r.Name.Contains(search, StringComparison.OrdinalIgnoreCase) || r.Subnet.Contains(search, StringComparison.OrdinalIgnoreCase)).ToList();
        var selected = (List.SelectedItem as NetworkRow)?.Model.Id;
        CollectionSync.Sync(Rows, rows, r => r.Model.Id, (a, b) => a.Signature == b.Signature);
        if (selected is not null && List.SelectedItem is null) List.SelectedItem = Rows.FirstOrDefault(r => r.Model.Id == selected);
        else if (List.SelectedItem is NetworkRow row) ShowPane(row);
        EmptyText.Visibility = Fmt.NotVisCount(Rows.Count);
        EmptyText.Text = "No networks match";
    }

    private void OnSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => Apply();

    private void OnSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (List.SelectedItem is NetworkRow row) ShowPane(row);
        else
        {
            PaneTitle.Text = "Select a network";
            PaneList.Children.Clear();
        }
    }

    private void ShowPane(NetworkRow row)
    {
        var n = row.Model;
        PaneTitle.Text = n.Name;
        DetailsList.Fill(PaneList, [
            ("Network ID", DetailsList.Text(n.Id.Length > 12 ? n.Id[..12] : n.Id, mono: true)),
            ("Driver", n.Driver),
            ("Subnet", DetailsList.Text(n.Subnet, mono: true)),
            ("Gateway", DetailsList.Text(n.Gateway, mono: true)),
            ("Internal only", n.Internal ? "Yes" : "No"),
            ("IPv6", n.EnableIPv6 ? "On" : "Off"),
            ("Containers", DetailsList.Lines(n.Containers.Select(c => c.IPv4 is null ? c.Name : $"{c.Name} · {c.IPv4}"))),
        ], labelWidth: 90);
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (Item<NetworkRow>(sender) is not { CanDelete: true } row) return;
        if (row.Model.Containers.Count > 0)
        {
            App.Window.ShowError($"{row.Name} is in use", $"Disconnect or delete {string.Join(", ", row.Model.Containers.Select(c => c.Name))} first.");
            return;
        }
        if (!await Dialogs.ConfirmAsync($"Delete {row.Name}?", "The network is deleted.", "Delete")) return;
        await RunAsync($"Couldn't delete {row.Name}", en => en.Api.RemoveNetworkAsync(row.Model.Id, default));
    }

    private async void OnPrune(object sender, RoutedEventArgs e)
    {
        if (!await Dialogs.ConfirmAsync("Remove unused networks?", "Networks you created that no container is connected to are deleted.", "Remove")) return;
        await RunAsync("Couldn't remove networks", en => en.Api.PruneNetworksAsync(default));
    }

    private async void OnCreate(object sender, RoutedEventArgs e)
    {
        var name = new TextBox { Header = "Name", PlaceholderText = "e.g. backend" };
        var subnet = new TextBox { Header = "Subnet (optional)", PlaceholderText = "e.g. 172.30.0.0/16", FontFamily = (Microsoft.UI.Xaml.Media.FontFamily)Application.Current.Resources["MonoFont"] };
        var gateway = new TextBox { Header = "Gateway (optional)", PlaceholderText = "e.g. 172.30.0.1", FontFamily = subnet.FontFamily };
        var isInternal = new CheckBox { Content = "Internal only: no access outside this network" };
        var form = new StackPanel { Spacing = 12, Width = 380, Children = { name, subnet, gateway, isInternal } };
        var dialog = Dialogs.Create("Create network", form);
        dialog.PrimaryButtonText = "Create";
        dialog.CloseButtonText = "Cancel";
        dialog.DefaultButton = ContentDialogButton.Primary;
        if (await Dialogs.ShowAsync(dialog) != ContentDialogResult.Primary || name.Text.Trim() is not { Length: > 0 } n) return;
        await RunAsync($"Couldn't create {n}", en => en.Api.CreateNetworkAsync(n, "bridge", subnet.Text, gateway.Text, isInternal.IsChecked == true, ipv6: false, default));
    }
}
