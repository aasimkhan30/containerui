using System.Formats.Tar;
using System.Net;
using System.Net.Http.Headers;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using ContainerUI.Core.Models;
using ContainerUI.Core.Util;

namespace ContainerUI.Core.Docker;

/// <summary>
/// A small client for the Docker Engine API. Docker Desktop, Podman (its Docker-compatible API) and
/// Docker inside WSL all speak it; only the way we connect differs.
/// </summary>
public sealed class DockerApiClient : IDisposable
{
    private static readonly TimeSpan DefaultTimeout = TimeSpan.FromSeconds(30);
    private readonly HttpClient _http;

    public DockerApiClient(ConnectStream connect)
    {
        var handler = new SocketsHttpHandler
        {
            ConnectCallback = async (_, ct) => await connect(ct),
            PooledConnectionIdleTimeout = TimeSpan.FromSeconds(20),
            MaxConnectionsPerServer = 8,
        };
        _http = new HttpClient(handler) { BaseAddress = new Uri("http://localhost/"), Timeout = Timeout.InfiniteTimeSpan };
    }

    public void Dispose() => _http.Dispose();

    // ---- System ----

    public async Task<bool> PingAsync(CancellationToken ct)
    {
        try
        {
            using var cts = Linked(ct, TimeSpan.FromSeconds(4));
            using var r = await _http.GetAsync("_ping", cts.Token);
            return r.IsSuccessStatusCode;
        }
        catch (Exception e) when (e is HttpRequestException or IOException or OperationCanceledException or TimeoutException)
        {
            if (ct.IsCancellationRequested) throw;
            return false;
        }
    }

    public async Task<EngineVersionInfo> GetVersionAsync(CancellationToken ct)
    {
        using var doc = await GetJsonAsync("version", ct);
        var e = doc.RootElement;
        return new EngineVersionInfo(e.Str("Version") ?? "?", e.Str("ApiVersion") ?? "?", e.Str("Os") ?? "linux");
    }

    public async IAsyncEnumerable<EngineEvent> MonitorEventsAsync([EnumeratorCancellation] CancellationToken ct)
    {
        var filters = Uri.EscapeDataString("""{"type":["container","image","volume","network"]}""");
        using var response = await SendAsync(HttpMethod.Get, $"events?filters={filters}", null, ct, streaming: true);
        await using var stream = await response.Content.ReadAsStreamAsync(ct);
        using var reader = new StreamReader(stream, Encoding.UTF8);
        while (await reader.ReadLineAsync(ct) is { } line)
        {
            if (line.Length == 0) continue;
            EngineEvent? ev = null;
            try
            {
                using var doc = JsonDocument.Parse(line);
                var e = doc.RootElement;
                var actor = e.Obj("Actor");
                ev = new EngineEvent(
                    e.Str("Type") ?? e.Str("type") ?? "",
                    e.Str("Action") ?? e.Str("status") ?? "",
                    actor.Str("ID") ?? e.Str("id") ?? "",
                    actor.StrMap("Attributes"));
            }
            catch (JsonException) { }
            if (ev is not null) yield return ev;
        }
    }

    // ---- Containers ----

    public async Task<IReadOnlyList<ContainerSummary>> ListContainersAsync(CancellationToken ct)
    {
        using var doc = await GetJsonAsync("containers/json?all=true", ct);
        return doc.RootElement.EnumerateArray().Select(DockerMapper.ToContainerSummary).ToList();
    }

    public async Task<ContainerDetails> InspectContainerAsync(string id, CancellationToken ct)
    {
        using var doc = await GetJsonAsync($"containers/{Esc(id)}/json", ct);
        return DockerMapper.ToContainerDetails(doc.RootElement);
    }

    public Task StartContainerAsync(string id, CancellationToken ct) => PostAsync($"containers/{Esc(id)}/start", null, ct);
    public Task StopContainerAsync(string id, CancellationToken ct) => PostAsync($"containers/{Esc(id)}/stop", null, ct, TimeSpan.FromSeconds(60));
    public Task RestartContainerAsync(string id, CancellationToken ct) => PostAsync($"containers/{Esc(id)}/restart", null, ct, TimeSpan.FromSeconds(90));
    public Task RemoveContainerAsync(string id, bool force, CancellationToken ct) => DeleteAsync($"containers/{Esc(id)}?force={Lower(force)}", ct);
    public Task PruneContainersAsync(CancellationToken ct) => PostAsync("containers/prune", null, ct, TimeSpan.FromMinutes(2));

    public async Task<string> CreateContainerAsync(JsonObject body, string? name, CancellationToken ct)
    {
        var path = "containers/create" + (string.IsNullOrWhiteSpace(name) ? "" : "?name=" + Uri.EscapeDataString(name.Trim()));
        using var response = await SendAsync(HttpMethod.Post, path, JsonContent(body), ct);
        using var doc = await JsonDocument.ParseAsync(await response.Content.ReadAsStreamAsync(ct), cancellationToken: ct);
        return doc.RootElement.Str("Id") ?? throw new DockerApiException(500, "The engine did not return the new container's ID.");
    }

    public async IAsyncEnumerable<LogLine> GetLogsAsync(string id, bool tty, bool follow, [EnumeratorCancellation] CancellationToken ct)
    {
        var path = $"containers/{Esc(id)}/logs?stdout=true&stderr=true&timestamps=true&tail=all&follow={Lower(follow)}";
        using var response = await SendAsync(HttpMethod.Get, path, null, ct, streaming: true);
        await using var stream = await response.Content.ReadAsStreamAsync(ct);
        await foreach (var (s, line) in StreamDecoder.ReadLinesAsync(stream, tty, ct))
            yield return StreamDecoder.ParseTimestamped(s, line);
    }

    /// <summary>Runs a command in a running container and returns its output.</summary>
    public async Task<ProcessResult> ExecAsync(string id, IReadOnlyList<string> command, CancellationToken ct)
    {
        var create = new JsonObject
        {
            ["AttachStdout"] = true,
            ["AttachStderr"] = true,
            ["Tty"] = false,
            ["Cmd"] = new JsonArray(command.Select(c => (JsonNode)c).ToArray()),
        };
        string execId;
        using (var r = await SendAsync(HttpMethod.Post, $"containers/{Esc(id)}/exec", JsonContent(create), ct))
        using (var doc = await JsonDocument.ParseAsync(await r.Content.ReadAsStreamAsync(ct), cancellationToken: ct))
            execId = doc.RootElement.Str("Id") ?? throw new DockerApiException(500, "The engine did not start the command.");

        var stdout = new StringBuilder();
        var stderr = new StringBuilder();
        using (var r = await SendAsync(HttpMethod.Post, $"exec/{execId}/start", JsonContent(new JsonObject { ["Detach"] = false, ["Tty"] = false }), ct, streaming: true, timeout: TimeSpan.FromSeconds(60)))
        await using (var s = await r.Content.ReadAsStreamAsync(ct))
        {
            await foreach (var (stream, line) in StreamDecoder.ReadLinesAsync(s, tty: false, ct))
                (stream == LogStream.Stderr ? stderr : stdout).Append(line).Append('\n');
        }

        using var inspect = await GetJsonAsync($"exec/{execId}/json", ct);
        var exit = (int)(inspect.RootElement.Long("ExitCode") ?? 0);
        return new ProcessResult(exit, stdout.ToString(), stderr.ToString());
    }

    public async Task<IReadOnlyList<FileEntry>> ListFilesAsync(string id, string path, CancellationToken ct)
    {
        var result = await ExecAsync(id, FileListing.Command(path), ct);
        if (result.ExitCode == 127 || result.StdErr.Contains("executable file not found", StringComparison.OrdinalIgnoreCase) || result.StdErr.Contains("no such file or directory: sh", StringComparison.OrdinalIgnoreCase))
            throw new DockerApiException(500, "This container has no shell, so its files can't be listed.");
        if (!result.Success)
            throw new DockerApiException(500, string.IsNullOrWhiteSpace(result.StdErr) ? $"Couldn't open {path}." : result.StdErr.Trim());
        return FileListing.Parse(result.StdOut);
    }

    /// <summary>Copies a file or folder out of a container into a folder on this PC.</summary>
    public async Task DownloadAsync(string id, string containerPath, string destinationFolder, CancellationToken ct)
    {
        using var response = await SendAsync(HttpMethod.Get, $"containers/{Esc(id)}/archive?path={Uri.EscapeDataString(containerPath)}", null, ct, streaming: true, timeout: TimeSpan.FromMinutes(30));
        await using var stream = await response.Content.ReadAsStreamAsync(ct);
        Directory.CreateDirectory(destinationFolder);
        await TarFile.ExtractToDirectoryAsync(stream, destinationFolder, overwriteFiles: true, ct);
    }

    /// <summary>Copies files from this PC into a folder in a container.</summary>
    public async Task UploadAsync(string id, string containerFolder, IEnumerable<string> localFiles, CancellationToken ct)
    {
        var tar = new MemoryStream();
        await using (var writer = new TarWriter(tar, TarEntryFormat.Pax, leaveOpen: true))
        {
            foreach (var file in localFiles)
            {
                if (Directory.Exists(file))
                {
                    var root = Path.GetDirectoryName(Path.GetFullPath(file).TrimEnd(Path.DirectorySeparatorChar))!;
                    foreach (var f in Directory.EnumerateFiles(file, "*", SearchOption.AllDirectories))
                        await writer.WriteEntryAsync(f, Path.GetRelativePath(root, f).Replace('\\', '/'), ct);
                }
                else
                {
                    await writer.WriteEntryAsync(file, Path.GetFileName(file), ct);
                }
            }
        }
        tar.Position = 0;
        var content = new StreamContent(tar);
        content.Headers.ContentType = new MediaTypeHeaderValue("application/x-tar");
        using var _ = await SendAsync(HttpMethod.Put, $"containers/{Esc(id)}/archive?path={Uri.EscapeDataString(containerFolder)}", content, ct, timeout: TimeSpan.FromMinutes(30));
    }

    // ---- Images ----

    public async Task<IReadOnlyList<ImageSummary>> ListImagesAsync(CancellationToken ct)
    {
        using var doc = await GetJsonAsync("images/json", ct);
        return doc.RootElement.EnumerateArray().SelectMany(DockerMapper.ToImageSummaries).ToList();
    }

    public async Task<ImageDetails> InspectImageAsync(string reference, CancellationToken ct)
    {
        using var doc = await GetJsonAsync($"images/{Esc(reference)}/json", ct);
        return DockerMapper.ToImageDetails(doc.RootElement);
    }

    public Task RemoveImageAsync(string reference, bool force, CancellationToken ct) => DeleteAsync($"images/{Esc(reference)}?force={Lower(force)}", ct);

    public Task PruneImagesAsync(bool allUnused, CancellationToken ct)
    {
        var filters = Uri.EscapeDataString(allUnused ? """{"dangling":["false"]}""" : """{"dangling":["true"]}""");
        return PostAsync($"images/prune?filters={filters}", null, ct, TimeSpan.FromMinutes(5));
    }

    public async Task PullImageAsync(string reference, IProgress<PullProgress>? progress, CancellationToken ct)
    {
        var r = ImageReference.Parse(reference);
        var path = $"images/create?fromImage={Uri.EscapeDataString(r.Repository)}&tag={Uri.EscapeDataString(r.Tag)}";
        using var response = await SendAsync(HttpMethod.Post, path, null, ct, streaming: true, timeout: TimeSpan.FromHours(2));
        await using var stream = await response.Content.ReadAsStreamAsync(ct);
        using var reader = new StreamReader(stream);
        while (await reader.ReadLineAsync(ct) is { } line)
        {
            if (line.Length == 0) continue;
            using var doc = JsonDocument.Parse(line);
            var e = doc.RootElement;
            if (e.Str("error") is { } error) throw new DockerApiException(500, error);
            var detail = e.Obj("progressDetail");
            progress?.Report(new PullProgress(e.Str("id"), e.Str("status") ?? e.Str("stream") ?? "", detail.Long("current"), detail.Long("total")));
        }
    }

    // ---- Volumes ----

    public async Task<IReadOnlyList<VolumeSummary>> ListVolumesAsync(CancellationToken ct)
    {
        using var doc = await GetJsonAsync("volumes", ct);
        var sizes = await TryGetVolumeSizesAsync(ct);
        return doc.RootElement.Arr("Volumes").Select(v => DockerMapper.ToVolume(v, sizes)).ToList();
    }

    private async Task<IReadOnlyDictionary<string, long>> TryGetVolumeSizesAsync(CancellationToken ct)
    {
        try
        {
            using var doc = await GetJsonAsync("system/df?type=volume", ct, TimeSpan.FromSeconds(20));
            return doc.RootElement.Arr("Volumes")
                .Where(v => v.Str("Name") is not null && v.Obj("UsageData").Long("Size") is >= 0)
                .ToDictionary(v => v.Str("Name")!, v => v.Obj("UsageData").Long("Size")!.Value);
        }
        catch (Exception e) when (e is DockerApiException or HttpRequestException or OperationCanceledException or JsonException)
        {
            if (ct.IsCancellationRequested) throw;
            return new Dictionary<string, long>();
        }
    }

    public Task CreateVolumeAsync(string name, CancellationToken ct) =>
        PostAsync("volumes/create", JsonContent(new JsonObject { ["Name"] = name.Trim(), ["Driver"] = "local" }), ct);

    public Task RemoveVolumeAsync(string name, CancellationToken ct) => DeleteAsync($"volumes/{Esc(name)}", ct);

    public Task PruneVolumesAsync(CancellationToken ct)
    {
        var filters = Uri.EscapeDataString("""{"all":["true"]}""");
        return PostAsync($"volumes/prune?filters={filters}", null, ct, TimeSpan.FromMinutes(5));
    }

    // ---- Networks ----

    public async Task<IReadOnlyList<NetworkSummary>> ListNetworksAsync(CancellationToken ct)
    {
        using var doc = await GetJsonAsync("networks", ct);
        var ids = doc.RootElement.EnumerateArray().Select(n => n.Str("Id") ?? n.Str("Name")!).ToList();
        var details = await Task.WhenAll(ids.Select(async id =>
        {
            using var d = await GetJsonAsync($"networks/{Esc(id)}", ct);
            return DockerMapper.ToNetwork(d.RootElement);
        }));
        return details.OrderBy(n => n.IsBuiltIn ? 0 : 1).ThenBy(n => n.Name, StringComparer.OrdinalIgnoreCase).ToList();
    }

    public Task CreateNetworkAsync(string name, string driver, string? subnet, string? gateway, bool @internal, bool ipv6, CancellationToken ct)
    {
        var body = new JsonObject { ["Name"] = name.Trim(), ["Driver"] = driver, ["Internal"] = @internal, ["EnableIPv6"] = ipv6 };
        if (!string.IsNullOrWhiteSpace(subnet))
        {
            var config = new JsonObject { ["Subnet"] = subnet.Trim() };
            if (!string.IsNullOrWhiteSpace(gateway)) config["Gateway"] = gateway.Trim();
            body["IPAM"] = new JsonObject { ["Config"] = new JsonArray(config) };
        }
        return PostAsync("networks/create", JsonContent(body), ct);
    }

    public Task RemoveNetworkAsync(string id, CancellationToken ct) => DeleteAsync($"networks/{Esc(id)}", ct);
    public Task PruneNetworksAsync(CancellationToken ct) => PostAsync("networks/prune", null, ct);

    // ---- Plumbing ----

    private static string Esc(string s) => Uri.EscapeDataString(s);
    private static string Lower(bool b) => b ? "true" : "false";

    private static StringContent JsonContent(JsonNode body) => new(body.ToJsonString(), Encoding.UTF8, "application/json");

    private static CancellationTokenSource Linked(CancellationToken ct, TimeSpan timeout)
    {
        var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeout);
        return cts;
    }

    private async Task<JsonDocument> GetJsonAsync(string path, CancellationToken ct, TimeSpan? timeout = null)
    {
        using var response = await SendAsync(HttpMethod.Get, path, null, ct, timeout: timeout);
        return await JsonDocument.ParseAsync(await response.Content.ReadAsStreamAsync(ct), cancellationToken: ct);
    }

    private async Task PostAsync(string path, HttpContent? content, CancellationToken ct, TimeSpan? timeout = null)
    {
        using var _ = await SendAsync(HttpMethod.Post, path, content, ct, timeout: timeout);
    }

    private async Task DeleteAsync(string path, CancellationToken ct)
    {
        using var _ = await SendAsync(HttpMethod.Delete, path, null, ct);
    }

    private async Task<HttpResponseMessage> SendAsync(HttpMethod method, string path, HttpContent? content, CancellationToken ct, bool streaming = false, TimeSpan? timeout = null)
    {
        using var request = new HttpRequestMessage(method, path) { Content = content };
        // Streaming calls (logs, events, pulls) run until the caller cancels; only the first response is time-limited.
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(timeout ?? DefaultTimeout);
        HttpResponseMessage response;
        try
        {
            response = await _http.SendAsync(request, streaming ? HttpCompletionOption.ResponseHeadersRead : HttpCompletionOption.ResponseContentRead, cts.Token);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            throw new TimeoutException("The engine took too long to respond.");
        }
        if (response.IsSuccessStatusCode || response.StatusCode == HttpStatusCode.NotModified) return response;

        var body = await response.Content.ReadAsStringAsync(ct);
        response.Dispose();
        var message = body;
        try
        {
            using var doc = JsonDocument.Parse(body);
            message = doc.RootElement.Str("message") ?? doc.RootElement.Str("cause") ?? body;
        }
        catch (JsonException) { }
        throw new DockerApiException((int)response.StatusCode, string.IsNullOrWhiteSpace(message) ? response.ReasonPhrase ?? "Request failed." : message.Trim());
    }
}
