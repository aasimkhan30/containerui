using System.Text.RegularExpressions;

namespace ContainerUI.Core.Util;

public static partial class SecretMasker
{
    public const string Mask = "••••••••";

    [GeneratedRegex("PASSWORD|PASSWD|SECRET|TOKEN|API_?KEY|PRIVATE_?KEY|CREDENTIAL|ACCESS_?KEY", RegexOptions.IgnoreCase)]
    private static partial Regex SecretName();

    [GeneratedRegex(@"(?<pre>[a-z][a-z0-9+.-]*://[^:/@\s]+:)(?<pw>[^@\s]+)(?=@)", RegexOptions.IgnoreCase)]
    private static partial Regex UrlPassword();

    public static bool IsSecretName(string name) => SecretName().IsMatch(name);

    /// <summary>Masks values whose name looks secret, and passwords embedded in URLs.</summary>
    public static string MaskValue(string name, string value)
    {
        if (IsSecretName(name)) return Mask;
        return UrlPassword().Replace(value, m => m.Groups["pre"].Value + Mask);
    }
}
