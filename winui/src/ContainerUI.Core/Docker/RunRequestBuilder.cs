using System.Text.Json.Nodes;
using ContainerUI.Core.Models;
using ContainerUI.Core.Util;

namespace ContainerUI.Core.Docker;

public static class RunRequestBuilder
{
    /// <summary>The body for POST /containers/create.</summary>
    public static JsonObject BuildCreateBody(RunContainerRequest r, Func<string, string> translateHostPath)
    {
        var exposed = new JsonObject();
        var bindings = new JsonObject();
        foreach (var p in r.Ports.Where(p => !string.IsNullOrWhiteSpace(p.ContainerPort)))
        {
            var key = $"{p.ContainerPort.Trim()}/{(p.Protocol == "udp" ? "udp" : "tcp")}";
            exposed[key] = new JsonObject();
            var list = bindings[key] as JsonArray ?? [];
            list.Add(new JsonObject { ["HostPort"] = p.HostPort.Trim() });
            bindings[key] = list;
        }

        var binds = new JsonArray();
        foreach (var v in r.Volumes.Where(v => !string.IsNullOrWhiteSpace(v.Source) && !string.IsNullOrWhiteSpace(v.Target)))
        {
            var source = v.Kind == VolumeKind.HostFolder ? translateHostPath(v.Source.Trim()) : v.Source.Trim();
            binds.Add($"{source}:{v.Target.Trim()}" + (v.ReadOnly ? ":ro" : ""));
        }

        var host = new JsonObject
        {
            ["PortBindings"] = bindings,
            ["Binds"] = binds,
            ["AutoRemove"] = r.AutoRemove,
        };
        if (!r.AutoRemove && r.RestartPolicy is { Length: > 0 } policy && policy != "no")
            host["RestartPolicy"] = new JsonObject { ["Name"] = policy };
        if (!string.IsNullOrWhiteSpace(r.Network)) host["NetworkMode"] = r.Network;

        var body = new JsonObject
        {
            ["Image"] = r.Image.Trim(),
            ["Env"] = new JsonArray(r.Environment.Where(e => e.Key.Length > 0).Select(e => (JsonNode)$"{e.Key}={e.Value}").ToArray()),
            ["ExposedPorts"] = exposed,
            ["Tty"] = r.Interactive,
            ["OpenStdin"] = r.Interactive,
            ["AttachStdin"] = false,
            ["HostConfig"] = host,
        };
        var cmd = CommandLine.Split(r.Command);
        if (cmd.Count > 0) body["Cmd"] = new JsonArray(cmd.Select(c => (JsonNode)c).ToArray());
        return body;
    }

    /// <summary>The equivalent "docker run" command, shown as a preview.</summary>
    public static string BuildPreview(RunContainerRequest r, string cli = "docker")
    {
        var parts = new List<string> { $"{cli} run {(r.Interactive ? "-it" : "-d")}" };
        if (!string.IsNullOrWhiteSpace(r.Name)) parts.Add("--name " + CommandLine.Quote(r.Name.Trim()));
        foreach (var p in r.Ports.Where(p => !string.IsNullOrWhiteSpace(p.ContainerPort)))
            parts.Add($"-p {(string.IsNullOrWhiteSpace(p.HostPort) ? "" : p.HostPort.Trim() + ":")}{p.ContainerPort.Trim()}{(p.Protocol == "udp" ? "/udp" : "")}");
        foreach (var v in r.Volumes.Where(v => !string.IsNullOrWhiteSpace(v.Source) || !string.IsNullOrWhiteSpace(v.Target)))
            parts.Add("-v " + CommandLine.Quote($"{v.Source.Trim()}:{v.Target.Trim()}{(v.ReadOnly ? ":ro" : "")}"));
        foreach (var e in r.Environment.Where(e => e.Key.Length > 0))
            parts.Add("-e " + CommandLine.Quote($"{e.Key}={e.Value}"));
        if (!string.IsNullOrWhiteSpace(r.Network)) parts.Add("--network " + CommandLine.Quote(r.Network));
        if (r.AutoRemove) parts.Add("--rm");
        else if (r.RestartPolicy is { Length: > 0 } policy && policy != "no") parts.Add("--restart " + policy);
        parts.Add(string.IsNullOrWhiteSpace(r.Image) ? "<image>" : r.Image.Trim());
        var cmd = CommandLine.Split(r.Command);
        if (cmd.Count > 0) parts.Add(CommandLine.Join(cmd));
        return string.Join(" \\\n  ", parts);
    }
}
