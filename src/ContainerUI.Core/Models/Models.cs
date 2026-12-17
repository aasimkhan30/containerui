using System.Text.Json;

namespace ContainerUI.Core.Models;

public enum EngineKind { DockerDesktop, Podman, DockerWsl }

public enum EngineState { Unknown, Connecting, Running, Stopped, Starting, Restarting, Error }

public enum ContainerState { Created, Running, Paused, Restarting, Removing, Exited, Dead, Unknown }

public sealed record PortMapping(string? HostIp, int PrivatePort, int? PublicPort, string Protocol)
{
    public string Label => PublicPort is int p ? $"{p} → {PrivatePort}" + (Protocol == "tcp" ? "" : $"/{Protocol}") : $"{PrivatePort}/{Protocol}";
}

public sealed record ContainerSummary(
    string Id,
    string Name,
    string Image,
    string ImageId,
    ContainerState State,
    string Status,
    DateTimeOffset Created,
    IReadOnlyList<PortMapping> Ports,
    IReadOnlyDictionary<string, string> Labels,
    IReadOnlyList<string> VolumeNames)
{
    public string ShortId => Id.Length > 12 ? Id[..12] : Id;
    public string? ComposeProject => Labels.GetValueOrDefault(ComposeLabels.Project);
    public string? ComposeService => Labels.GetValueOrDefault(ComposeLabels.Service);
    public string? ComposeWorkingDir => Labels.GetValueOrDefault(ComposeLabels.WorkingDir);
    public string? ComposeConfigFiles => Labels.GetValueOrDefault(ComposeLabels.ConfigFiles);
    public bool IsRunning => State == ContainerState.Running;
}

public static class ComposeLabels
{
    public const string Project = "com.docker.compose.project";
    public const string Service = "com.docker.compose.service";
    public const string WorkingDir = "com.docker.compose.project.working_dir";
    public const string ConfigFiles = "com.docker.compose.project.config_files";
    public const string DependsOn = "com.docker.compose.depends_on";
}

public sealed record MountInfo(string Type, string? Name, string Source, string Destination, bool ReadWrite);

public sealed record NetworkAttachment(string Network, string? IpAddress, string? MacAddress);

public sealed record ContainerDetails(
    string Id,
    string Name,
    string Image,
    string ImageId,
    ContainerState State,
    int? ExitCode,
    bool Tty,
    string? Command,
    string? Entrypoint,
    string? WorkingDir,
    DateTimeOffset Created,
    DateTimeOffset? StartedAt,
    string? RestartPolicy,
    string? Health,
    string? Hostname,
    IReadOnlyList<KeyValuePair<string, string>> Environment,
    IReadOnlyList<MountInfo> Mounts,
    IReadOnlyList<NetworkAttachment> Networks,
    IReadOnlyList<PortMapping> Ports,
    IReadOnlyDictionary<string, string> Labels,
    string RawJson)
{
    public string ShortId => Id.Length > 12 ? Id[..12] : Id;
    public string? ComposeProject => Labels.GetValueOrDefault(ComposeLabels.Project);
    public string? ComposeService => Labels.GetValueOrDefault(ComposeLabels.Service);
}

public sealed record ImageSummary(
    string Id,
    string Repository,
    string Tag,
    long Size,
    DateTimeOffset Created,
    int Containers)
{
    public string ShortId => (Id.StartsWith("sha256:", StringComparison.Ordinal) ? Id[7..] : Id) is var s && s.Length > 12 ? s[..12] : Id;
    public bool IsDangling => Repository == "<none>";
    public string Reference => IsDangling ? ShortId : $"{Repository}:{Tag}";
}

public sealed record ImageDetails(
    string Id,
    string? Entrypoint,
    string? Command,
    IReadOnlyList<string> ExposedPorts,
    string Platform,
    IReadOnlyList<string> Environment);

public sealed record VolumeSummary(
    string Name,
    string Driver,
    string Mountpoint,
    DateTimeOffset? Created,
    IReadOnlyDictionary<string, string> Labels,
    long? Size);

public sealed record NetworkContainer(string Id, string Name, string? IPv4, string? MacAddress);

public sealed record NetworkSummary(
    string Id,
    string Name,
    string Driver,
    string Scope,
    string? Subnet,
    string? Gateway,
    bool Internal,
    bool EnableIPv6,
    IReadOnlyDictionary<string, string> Labels,
    IReadOnlyList<NetworkContainer> Containers)
{
    public bool IsBuiltIn => Name is "bridge" or "host" or "none" or "podman";
}

public sealed record FileEntry(string Name, bool IsDirectory, long Size, DateTimeOffset? Modified, string Mode);

public enum LogStream { Stdout, Stderr }

public sealed record LogLine(DateTimeOffset? Timestamp, LogStream Stream, string Text);

public sealed record EngineVersionInfo(string Version, string ApiVersion, string Os);

public sealed record EngineEvent(string Type, string Action, string ActorId, IReadOnlyDictionary<string, string> Attributes)
{
    public string? Name => Attributes.GetValueOrDefault("name");
}

public sealed record PullProgress(string? Id, string Status, long? Current, long? Total);

public sealed record PortBinding(string HostPort, string ContainerPort, string Protocol = "tcp");

public enum VolumeKind { Named, HostFolder }

public sealed record VolumeBinding(VolumeKind Kind, string Source, string Target, bool ReadOnly);

public sealed record RunContainerRequest(
    string Image,
    string? Name,
    IReadOnlyList<PortBinding> Ports,
    IReadOnlyList<VolumeBinding> Volumes,
    IReadOnlyList<KeyValuePair<string, string>> Environment,
    string? Network,
    string RestartPolicy,
    string? Command,
    bool AutoRemove,
    bool Interactive);

public sealed class DockerApiException(int statusCode, string message) : Exception(message)
{
    public int StatusCode { get; } = statusCode;
    public bool IsNotFound => StatusCode == 404;
}

internal static class JsonExtensions
{
    public static string? Str(this JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

    public static long? Long(this JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Number && v.TryGetInt64(out var l) ? l : null;

    public static bool Bool(this JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.True;

    public static JsonElement Obj(this JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) ? v : default;

    public static IEnumerable<JsonElement> Arr(this JsonElement e, string name) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Array ? v.EnumerateArray() : [];

    public static IReadOnlyDictionary<string, string> StrMap(this JsonElement e, string name)
    {
        var map = new Dictionary<string, string>(StringComparer.Ordinal);
        var o = e.Obj(name);
        if (o.ValueKind != JsonValueKind.Object) return map;
        foreach (var p in o.EnumerateObject())
            if (p.Value.ValueKind == JsonValueKind.String) map[p.Name] = p.Value.GetString()!;
        return map;
    }

    public static string? StrOrJoin(this JsonElement e, string name)
    {
        if (e.ValueKind != JsonValueKind.Object || !e.TryGetProperty(name, out var v)) return null;
        return v.ValueKind switch
        {
            JsonValueKind.String => v.GetString(),
            JsonValueKind.Array => v.GetArrayLength() == 0 ? null : Util.CommandLine.Join(v.EnumerateArray().Select(x => x.GetString() ?? "")),
            _ => null,
        };
    }

    public static DateTimeOffset? Time(this JsonElement e, string name)
    {
        if (e.ValueKind != JsonValueKind.Object || !e.TryGetProperty(name, out var v)) return null;
        if (v.ValueKind == JsonValueKind.Number && v.TryGetInt64(out var unix)) return DateTimeOffset.FromUnixTimeSeconds(unix);
        if (v.ValueKind == JsonValueKind.String && DateTimeOffset.TryParse(v.GetString(), out var t) && t.Year > 1) return t;
        return null;
    }
}
