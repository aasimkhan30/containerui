namespace ContainerUI.Core.Util;

/// <summary>Splits "registry/repo:tag" or "repo@sha256:..." into the parts the pull API wants.</summary>
public readonly record struct ImageReference(string Repository, string Tag)
{
    public static ImageReference Parse(string reference)
    {
        var r = reference.Trim();
        var at = r.IndexOf('@');
        if (at >= 0) return new ImageReference(r[..at], r[(at + 1)..]);
        var slash = r.LastIndexOf('/');
        var colon = r.LastIndexOf(':');
        if (colon > slash) return new ImageReference(r[..colon], r[(colon + 1)..]);
        return new ImageReference(r, "latest");
    }

    public override string ToString() => Tag.StartsWith("sha256:", StringComparison.Ordinal) ? $"{Repository}@{Tag}" : $"{Repository}:{Tag}";
}
