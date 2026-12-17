using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Text.RegularExpressions;
using ContainerUI.Core.Docker;
using ContainerUI.Core.Engines;
using ContainerUI.Core.Models;
using ContainerUI.Core.Util;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using Microsoft.Windows.Storage.Pickers;
using Windows.ApplicationModel.DataTransfer;

namespace ContainerUI.Pages;

public sealed partial class RunContainerPage : EnginePage
{
    private static readonly string[] RestartPolicies = ["no", "on-failure", "always", "unless-stopped"];

    private IReadOnlyList<string> _images = [];
    private IReadOnlyList<string> _volumes = [];
    private string? _lastInspectedImage;
    private bool _running;

    public RunContainerPage()
    {
        InitializeComponent();
        Ports.CollectionChanged += (_, _) => UpdatePreview();
        Volumes.CollectionChanged += (_, _) => UpdatePreview();
        Environment.CollectionChanged += (_, _) => UpdatePreview();
        UpdatePreview();
    }

    public ObservableCollection<PortInput> Ports { get; } = [];
    public ObservableCollection<VolumeInput> Volumes { get; } = [];
    public ObservableCollection<EnvInput> Environment { get; } = [];

    protected override IReadOnlyCollection<string> EventTypes => ["image", "volume", "network"];

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        if (e.Parameter is RunContainerArgs { Image: { } image })
        {
            ImageBox.Text = image;
            _ = FillPortsFromImageAsync(image);
        }
    }

    protected override async Task LoadAsync(ContainerEngine engine, CancellationToken ct)
    {
        var images = engine.Api.ListImagesAsync(ct);
        var volumes = engine.Api.ListVolumesAsync(ct);
        var networks = engine.Api.ListNetworksAsync(ct);
        _images = (await images).Where(i => !i.IsDangling).Select(i => i.Reference).Distinct().Order().ToList();
        _volumes = (await volumes).Select(v => v.Name).Order().ToList();

        var selected = NetworkBox.SelectedItem as string;
        NetworkBox.Items.Clear();
        NetworkBox.Items.Add("Default");
        foreach (var n in await networks) if (n.Name != "none") NetworkBox.Items.Add(n.Name);
        NetworkBox.SelectedItem = selected is not null && NetworkBox.Items.Contains(selected) ? selected : "Default";
        UpdatePreview();
    }

    // ---- Image ----

    private void OnImageTextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        if (args.Reason == AutoSuggestionBoxTextChangeReason.UserInput)
        {
            var text = sender.Text.Trim();
            sender.ItemsSource = text.Length == 0 ? _images : _images.Where(i => i.Contains(text, StringComparison.OrdinalIgnoreCase)).ToList();
        }
        UpdatePreview();
    }

    private void OnImageChosen(AutoSuggestBox sender, AutoSuggestBoxSuggestionChosenEventArgs args)
    {
        if (args.SelectedItem is string image) _ = FillPortsFromImageAsync(image);
    }

    private void OnImageLostFocus(object sender, RoutedEventArgs e) => _ = FillPortsFromImageAsync(ImageBox.Text.Trim());

    /// <summary>Suggests the ports a local image says it uses, if no ports were entered yet.</summary>
    private async Task FillPortsFromImageAsync(string image)
    {
        if (image.Length == 0 || image == _lastInspectedImage || Engine is not { } engine || !EngineRunning) return;
        _lastInspectedImage = image;
        try
        {
            var details = await engine.Api.InspectImageAsync(image, default);
            if (Ports.Any(p => p.ContainerPort.Length > 0)) return;
            Ports.Clear();
            foreach (var exposed in details.ExposedPorts)
            {
                var parts = exposed.Split('/');
                var port = AddPort();
                port.HostPort = port.ContainerPort = parts[0];
                port.ProtocolIndex = parts.Length > 1 && parts[1] == "udp" ? 1 : 0;
            }
        }
        catch (Exception e) when (e is DockerApiException or HttpRequestException or TimeoutException or IOException)
        {
            // The image isn't here yet; it is pulled when the container runs.
        }
    }

    // ---- Rows ----

    private T Track<T>(ObservableCollection<T> list, T item) where T : INotifyPropertyChanged
    {
        item.PropertyChanged += (_, _) => UpdatePreview();
        list.Add(item);
        return item;
    }

    private PortInput AddPort() => Track(Ports, new PortInput());
    private void OnAddPort(object sender, RoutedEventArgs e) => AddPort();
    private void OnAddVolume(object sender, RoutedEventArgs e) => Track(Volumes, new VolumeInput());
    private void OnAddEnv(object sender, RoutedEventArgs e) => Track(Environment, new EnvInput());
    private void OnRemovePort(object sender, RoutedEventArgs e) { if (Item<PortInput>(sender) is { } p) Ports.Remove(p); }
    private void OnRemoveVolume(object sender, RoutedEventArgs e) { if (Item<VolumeInput>(sender) is { } v) Volumes.Remove(v); }
    private void OnRemoveEnv(object sender, RoutedEventArgs e) { if (Item<EnvInput>(sender) is { } v) Environment.Remove(v); }

    private void OnVolumeSourceChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args)
    {
        if (args.Reason != AutoSuggestionBoxTextChangeReason.UserInput || sender.Tag is not VolumeInput { IsFolder: false }) return;
        var text = sender.Text.Trim();
        sender.ItemsSource = _volumes.Where(v => v.Contains(text, StringComparison.OrdinalIgnoreCase)).ToList();
    }

    private async void OnBrowseFolder(object sender, RoutedEventArgs e)
    {
        if (Item<VolumeInput>(sender) is not { } volume) return;
        var folder = await new FolderPicker(App.Window.AppWindow.Id).PickSingleFolderAsync();
        if (folder is not null) volume.Source = folder.Path;
    }

    private async void OnImportEnv(object sender, RoutedEventArgs e)
    {
        var picker = new FileOpenPicker(App.Window.AppWindow.Id);
        picker.FileTypeFilter.Add("*");
        var file = await picker.PickSingleFileAsync();
        if (file is null) return;
        await App.Window.TryAsync("Couldn't read the file", async () =>
        {
            foreach (var (name, value) in EnvFile.Parse(await File.ReadAllTextAsync(file.Path)))
            {
                var row = Environment.FirstOrDefault(r => r.Name == name) ?? Track(Environment, new EnvInput { Name = name });
                row.Value = value;
            }
            Environment.Where(r => r.Name.Length == 0 && r.Value.Length == 0).ToList().ForEach(r => Environment.Remove(r));
        });
    }

    // ---- Request and preview ----

    private void OnFormChanged(object sender, object e) => UpdatePreview();

    private RunContainerRequest BuildRequest() => new(
        ImageBox.Text.Trim(),
        string.IsNullOrWhiteSpace(NameBox.Text) ? null : NameBox.Text.Trim(),
        Ports.Where(p => p.ContainerPort.Trim().Length > 0).Select(p => new PortBinding(p.HostPort.Trim(), p.ContainerPort.Trim(), p.Protocol)).ToList(),
        Volumes.Where(v => v.Source.Trim().Length > 0 || v.Target.Trim().Length > 0)
            .Select(v => new VolumeBinding(v.IsFolder ? VolumeKind.HostFolder : VolumeKind.Named, v.Source.Trim(), v.Target.Trim(), v.ReadOnly == true)).ToList(),
        Environment.Where(v => v.Name.Trim().Length > 0).Select(v => new KeyValuePair<string, string>(v.Name.Trim(), v.Value)).ToList(),
        NetworkBox.SelectedItem is string n && n != "Default" ? n : null,
        RestartPolicies[Math.Max(0, RestartBox.SelectedIndex)],
        string.IsNullOrWhiteSpace(CommandBox.Text) ? null : CommandBox.Text.Trim(),
        AutoRemoveBox.IsChecked == true,
        InteractiveBox.IsChecked == true);

    private void UpdatePreview()
    {
        if (PreviewText is null) return;
        var request = BuildRequest();
        PreviewText.Text = RunRequestBuilder.BuildPreview(request with { Image = request.Image.Length == 0 ? "<image>" : request.Image }, Engine?.CliName ?? "docker");
    }

    private void OnCopyPreview(object sender, RoutedEventArgs e)
    {
        var data = new DataPackage();
        data.SetText(PreviewText.Text);
        Clipboard.SetContent(data);
    }

    private static string? Validate(RunContainerRequest r)
    {
        if (r.Image.Length == 0) return "Enter an image to run.";
        if (r.Name is { } name && !NameRegex().IsMatch(name)) return "Container names can use letters, numbers, and . _ -, and must start with a letter or number.";
        foreach (var p in r.Ports)
        {
            if (!IsPort(p.ContainerPort)) return $"\"{p.ContainerPort}\" isn't a valid container port.";
            if (p.HostPort.Length > 0 && !IsPort(p.HostPort)) return $"\"{p.HostPort}\" isn't a valid port on this PC.";
        }
        foreach (var v in r.Volumes)
        {
            if (v.Source.Length == 0) return $"Choose a {(v.Kind == VolumeKind.HostFolder ? "folder" : "volume")} for {Fmt(v.Target)}.";
            if (!v.Target.StartsWith('/')) return $"The path in the container for {v.Source} must start with /.";
            if (v.Kind == VolumeKind.HostFolder && !Directory.Exists(v.Source)) return $"The folder {v.Source} doesn't exist.";
        }
        foreach (var (key, _) in r.Environment)
            if (key.Contains('=') || key.Any(char.IsWhiteSpace)) return $"\"{key}\" isn't a valid variable name.";
        return null;

        static bool IsPort(string s) => int.TryParse(s, out var n) && n is > 0 and < 65536;
        static string Fmt(string target) => target.Length == 0 ? "the volume" : target;
    }

    [GeneratedRegex("^[A-Za-z0-9][A-Za-z0-9_.-]*$")]
    private static partial Regex NameRegex();

    // ---- Run ----

    private async void OnRun(object sender, RoutedEventArgs e)
    {
        if (_running || Engine is not { } engine) return;
        var request = BuildRequest();
        FormMessage.IsOpen = false;
        if (Validate(request) is { } problem)
        {
            ShowFormError("Check the form", problem);
            return;
        }

        SetRunning(true);
        try
        {
            var api = engine.Api;
            ProgressText.Text = "Checking the image…";
            try
            {
                await api.InspectImageAsync(request.Image, default);
            }
            catch (DockerApiException ex) when (ex.IsNotFound)
            {
                await PullAsync(api, request.Image);
            }

            ProgressText.Text = "Creating the container…";
            Progress.IsIndeterminate = true;
            var id = await api.CreateContainerAsync(RunRequestBuilder.BuildCreateBody(request, engine.ToEngineHostPath), request.Name, default);
            ProgressText.Text = "Starting…";
            try
            {
                await api.StartContainerAsync(id, default);
            }
            catch (DockerApiException)
            {
                // Don't leave a container behind that never started.
                try { await api.RemoveContainerAsync(id, force: true, default); } catch (DockerApiException) { }
                throw;
            }

            App.Window.OpenContainer(id);
            var back = Frame.BackStack;
            if (back.Count > 0 && back[^1].SourcePageType == typeof(RunContainerPage)) back.RemoveAt(back.Count - 1);
        }
        catch (Exception ex) when (ex is DockerApiException or HttpRequestException or TimeoutException or IOException)
        {
            ShowFormError("Couldn't run the container", ex.Message);
        }
        finally
        {
            SetRunning(false);
        }
    }

    private async Task PullAsync(DockerApiClient api, string image)
    {
        ProgressText.Text = $"Downloading {image}…";
        var layers = new Dictionary<string, (long Current, long Total)>();
        var progress = new Progress<PullProgress>(p =>
        {
            if (p.Id is null || p.Total is not > 0) return;
            layers[p.Id] = (p.Current ?? 0, p.Total.Value);
            var total = layers.Values.Sum(l => l.Total);
            Progress.IsIndeterminate = false;
            Progress.Value = total == 0 ? 0 : 100.0 * layers.Values.Sum(l => Math.Min(l.Current, l.Total)) / total;
        });
        await api.PullImageAsync(image, progress, default);
    }

    private void SetRunning(bool running)
    {
        _running = running;
        RunButton.IsEnabled = !running;
        ProgressPanel.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        Progress.IsIndeterminate = true;
    }

    private void ShowFormError(string title, string message)
    {
        FormMessage.Title = title;
        FormMessage.Message = message;
        FormMessage.IsOpen = true;
        FormMessage.StartBringIntoView();
    }

    private void OnCancel(object sender, RoutedEventArgs e)
    {
        if (Frame.CanGoBack) Frame.GoBack();
        else App.Window.Navigate(typeof(ContainersPage));
    }

}
