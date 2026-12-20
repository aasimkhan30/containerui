using System.Text.Json;
using ContainerUI.Core.Models;

namespace ContainerUI.Core.Docker;

internal static class DockerMapper
{
    public static ContainerState ParseState(string? s) => s?.ToLowerInvariant() switch
    {
        "created" or "configured" or "initialized" => ContainerState.Created,
        "running" => ContainerState.Running,
        "paused" => ContainerState.Paused,
        "restarting" => ContainerState.Restarting,
        "removing" => ContainerState.Removing,
        "exited" or "stopped" => ContainerState.Exited,
        "dead" => ContainerState.Dead,
        _ => ContainerState.Unknown,
    };

    public static ContainerSummary ToContainerSummary(JsonElement e)
    {
        var name = e.Arr("Names").Select(n => n.GetString()).FirstOrDefault(n => n is not null)?.TrimStart('/') ?? e.Str("Id")![..12];
        var ports = e.Arr("Ports")
            .Select(p => new PortMapping(p.Str("IP"), (int)(p.Long("PrivatePort") ?? 0), (int?)p.Long("PublicPort"), p.Str("Type") ?? "tcp"))
            // Docker reports each published port once per address family; show it once.
            .DistinctBy(p => (p.PrivatePort, p.PublicPort, p.Protocol))
            .OrderBy(p => p.PublicPort ?? int.MaxValue).ThenBy(p => p.PrivatePort)
            .ToList();
        return new ContainerSummary(
            e.Str("Id") ?? "",
            name,
            e.Str("Image") ?? "",
            e.Str("ImageID") ?? "",
            ParseState(e.Str("State")),
            e.Str("Status") ?? "",
            e.Time("Created") ?? DateTimeOffset.MinValue,
            ports,
            e.StrMap("Labels"),
            e.Arr("Mounts").Where(m => m.Str("Type") == "volume" && m.Str("Name") is not null).Select(m => m.Str("Name")!).ToList());
    }

    public static ContainerDetails ToContainerDetails(JsonElement e)
    {
        var config = e.Obj("Config");
        var state = e.Obj("State");
        var host = e.Obj("HostConfig");
        var env = config.Arr("Env").Select(x => x.GetString() ?? "").Select(s =>
        {
            var i = s.IndexOf('=');
            return i < 0 ? new KeyValuePair<string, string>(s, "") : new KeyValuePair<string, string>(s[..i], s[(i + 1)..]);
        }).ToList();
        var mounts = e.Arr("Mounts").Select(m => new MountInfo(
            m.Str("Type") ?? "bind", m.Str("Name"), m.Str("Source") ?? "", m.Str("Destination") ?? "", !m.TryGetProperty("RW", out var rw) || rw.ValueKind == JsonValueKind.True)).ToList();
        var networks = new List<NetworkAttachment>();
        var nets = e.Obj("NetworkSettings").Obj("Networks");
        if (nets.ValueKind == JsonValueKind.Object)
            foreach (var n in nets.EnumerateObject())
                networks.Add(new NetworkAttachment(n.Name, Empty(n.Value.Str("IPAddress")), Empty(n.Value.Str("MacAddress"))));
        var ports = new List<PortMapping>();
        var portMap = e.Obj("NetworkSettings").Obj("Ports");
        if (portMap.ValueKind == JsonValueKind.Object)
            foreach (var p in portMap.EnumerateObject())
            {
                var (num, proto) = SplitPort(p.Name);
                if (p.Value.ValueKind == JsonValueKind.Array && p.Value.GetArrayLength() > 0)
                    foreach (var b in p.Value.EnumerateArray())
                        ports.Add(new PortMapping(b.Str("HostIp"), num, int.TryParse(b.Str("HostPort"), out var hp) ? hp : null, proto));
                else
                    ports.Add(new PortMapping(null, num, null, proto));
            }
        var health = state.Obj("Health").Str("Status");
        var exitCode = state.Long("ExitCode");
        return new ContainerDetails(
            e.Str("Id") ?? "",
            (e.Str("Name") ?? "").TrimStart('/'),
            config.Str("Image") ?? "",
            e.Str("Image") ?? "",
            ParseState(state.Str("Status")),
            exitCode is null ? null : (int)exitCode,
            config.Bool("Tty"),
            config.StrOrJoin("Cmd"),
            config.StrOrJoin("Entrypoint"),
            Empty(config.Str("WorkingDir")),
            e.Time("Created") ?? DateTimeOffset.MinValue,
            state.Time("StartedAt"),
            Empty(host.Obj("RestartPolicy").Str("Name")),
            health,
            config.Str("Hostname"),
            env,
            mounts,
            networks,
            ports.DistinctBy(p => (p.PrivatePort, p.PublicPort, p.Protocol)).ToList(),
            config.StrMap("Labels"),
            JsonSerializer.Serialize(e, new JsonSerializerOptions { WriteIndented = true }));
    }

    public static IEnumerable<ImageSummary> ToImageSummaries(JsonElement e)
    {
        var id = e.Str("Id") ?? "";
        var size = e.Long("Size") ?? 0;
        var created = e.Time("Created") ?? DateTimeOffset.MinValue;
        var containers = (int)Math.Max(0, e.Long("Containers") ?? -1);
        var tags = e.Arr("RepoTags").Select(t => t.GetString()).Where(t => t is not null && t != "<none>:<none>").Cast<string>().ToList();
        if (tags.Count == 0)
        {
            yield return new ImageSummary(id, "<none>", "<none>", size, created, containers);
            yield break;
        }
        foreach (var tag in tags)
        {
            var colon = tag.LastIndexOf(':');
            var slash = tag.LastIndexOf('/');
            yield return colon > slash
                ? new ImageSummary(id, tag[..colon], tag[(colon + 1)..], size, created, containers)
                : new ImageSummary(id, tag, "latest", size, created, containers);
        }
    }

    public static ImageDetails ToImageDetails(JsonElement e)
    {
        var config = e.Obj("Config");
        var exposed = config.Obj("ExposedPorts");
        return new ImageDetails(
            e.Str("Id") ?? "",
            config.StrOrJoin("Entrypoint"),
            config.StrOrJoin("Cmd"),
            exposed.ValueKind == JsonValueKind.Object ? exposed.EnumerateObject().Select(p => p.Name).ToList() : [],
            $"{e.Str("Os") ?? "linux"}/{e.Str("Architecture") ?? "?"}",
            config.Arr("Env").Select(x => x.GetString() ?? "").ToList());
    }

    public static VolumeSummary ToVolume(JsonElement e, IReadOnlyDictionary<string, long> sizes)
    {
        var name = e.Str("Name") ?? "";
        return new VolumeSummary(name, e.Str("Driver") ?? "local", e.Str("Mountpoint") ?? "", e.Time("CreatedAt"), e.StrMap("Labels"),
            sizes.TryGetValue(name, out var s) ? s : null);
    }

    public static NetworkSummary ToNetwork(JsonElement e)
    {
        var config = e.Obj("IPAM").Arr("Config").FirstOrDefault();
        var containers = new List<NetworkContainer>();
        var c = e.Obj("Containers");
        if (c.ValueKind == JsonValueKind.Object)
            foreach (var p in c.EnumerateObject())
                containers.Add(new NetworkContainer(p.Name, p.Value.Str("Name") ?? p.Name[..Math.Min(12, p.Name.Length)],
                    Empty(p.Value.Str("IPv4Address")?.Split('/')[0]), Empty(p.Value.Str("MacAddress"))));
        return new NetworkSummary(
            e.Str("Id") ?? "",
            e.Str("Name") ?? "",
            e.Str("Driver") ?? "",
            e.Str("Scope") ?? "local",
            Empty(config.Str("Subnet")),
            Empty(config.Str("Gateway")),
            e.Bool("Internal"),
            e.Bool("EnableIPv6"),
            e.StrMap("Labels"),
            containers.OrderBy(x => x.Name, StringComparer.OrdinalIgnoreCase).ToList());
    }

    private static string? Empty(string? s) => string.IsNullOrEmpty(s) ? null : s;

    private static (int, string) SplitPort(string key)
    {
        var parts = key.Split('/');
        return (int.TryParse(parts[0], out var n) ? n : 0, parts.Length > 1 ? parts[1] : "tcp");
    }
}
