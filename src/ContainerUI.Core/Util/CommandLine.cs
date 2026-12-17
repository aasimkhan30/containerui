using System.Text;

namespace ContainerUI.Core.Util;

/// <summary>POSIX-shell-like splitting and joining, used for the command field and the command preview.</summary>
public static class CommandLine
{
    public static IReadOnlyList<string> Split(string? input)
    {
        var result = new List<string>();
        if (string.IsNullOrWhiteSpace(input)) return result;
        var current = new StringBuilder();
        var inToken = false;
        char? quote = null;
        for (var i = 0; i < input.Length; i++)
        {
            var c = input[i];
            if (quote is char q)
            {
                if (c == q) { quote = null; continue; }
                if (c == '\\' && q == '"' && i + 1 < input.Length && input[i + 1] is '"' or '\\') { current.Append(input[++i]); continue; }
                current.Append(c);
                continue;
            }
            if (c is '"' or '\'') { quote = c; inToken = true; continue; }
            if (c == '\\' && i + 1 < input.Length) { current.Append(input[++i]); inToken = true; continue; }
            if (char.IsWhiteSpace(c))
            {
                if (inToken) { result.Add(current.ToString()); current.Clear(); inToken = false; }
                continue;
            }
            current.Append(c);
            inToken = true;
        }
        if (inToken) result.Add(current.ToString());
        return result;
    }

    public static string Quote(string arg)
    {
        if (arg.Length == 0) return "''";
        if (arg.All(c => char.IsLetterOrDigit(c) || "-_./:=@%+,".Contains(c))) return arg;
        return "'" + arg.Replace("'", "'\\''") + "'";
    }

    public static string Join(IEnumerable<string> args) => string.Join(' ', args.Select(Quote));
}
