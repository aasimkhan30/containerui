using System.Buffers.Binary;
using System.Runtime.CompilerServices;
using System.Text;
using ContainerUI.Core.Models;

namespace ContainerUI.Core.Docker;

/// <summary>
/// Decodes the engine's log and exec output. Without a TTY, output is multiplexed in frames:
/// [stream type: 1 byte][3 zero bytes][payload size: 4 bytes big-endian][payload].
/// With a TTY it is a plain byte stream.
/// </summary>
public static class StreamDecoder
{
    public static async IAsyncEnumerable<(LogStream Stream, string Line)> ReadLinesAsync(
        Stream source, bool tty, [EnumeratorCancellation] CancellationToken ct = default)
    {
        var decoders = new[] { Encoding.UTF8.GetDecoder(), Encoding.UTF8.GetDecoder() };
        var pending = new[] { new StringBuilder(), new StringBuilder() };
        var buffer = new byte[64 * 1024];
        var chars = new char[Encoding.UTF8.GetMaxCharCount(buffer.Length)];
        var header = new byte[8];
        var lines = new List<(LogStream, string)>();

        while (true)
        {
            LogStream stream;
            int remaining;
            if (tty)
            {
                stream = LogStream.Stdout;
                remaining = -1;
            }
            else
            {
                if (!await ReadExactAsync(source, header, ct)) break;
                stream = header[0] == 2 ? LogStream.Stderr : LogStream.Stdout;
                remaining = (int)BinaryPrimitives.ReadUInt32BigEndian(header.AsSpan(4));
                if (remaining == 0) continue;
            }

            var endOfStream = false;
            while (remaining != 0)
            {
                var want = remaining < 0 ? buffer.Length : Math.Min(buffer.Length, remaining);
                var n = await source.ReadAsync(buffer.AsMemory(0, want), ct);
                if (n == 0) { endOfStream = true; break; }
                if (remaining > 0) remaining -= n;
                var idx = (int)stream;
                var count = decoders[idx].GetChars(buffer, 0, n, chars, 0);
                Split(pending[idx], chars.AsSpan(0, count), stream, lines);
                foreach (var l in lines) yield return l;
                lines.Clear();
                if (remaining < 0) break;
            }
            if (endOfStream) break;
        }

        for (var i = 0; i < 2; i++)
            if (pending[i].Length > 0) yield return ((LogStream)i, pending[i].ToString().TrimEnd('\r'));
    }

    private static void Split(StringBuilder pending, ReadOnlySpan<char> text, LogStream stream, List<(LogStream, string)> output)
    {
        while (true)
        {
            var nl = text.IndexOf('\n');
            if (nl < 0) { pending.Append(text); return; }
            pending.Append(text[..nl]);
            output.Add((stream, pending.ToString().TrimEnd('\r')));
            pending.Clear();
            text = text[(nl + 1)..];
        }
    }

    private static async Task<bool> ReadExactAsync(Stream s, byte[] buffer, CancellationToken ct)
    {
        var read = 0;
        while (read < buffer.Length)
        {
            var n = await s.ReadAsync(buffer.AsMemory(read), ct);
            if (n == 0) return false;
            read += n;
        }
        return true;
    }

    /// <summary>Splits "2026-12-17T09:02:12.031234567Z message" into its timestamp and text.</summary>
    public static LogLine ParseTimestamped(LogStream stream, string line)
    {
        var space = line.IndexOf(' ');
        if (space > 0 && DateTimeOffset.TryParse(line.AsSpan(0, space), out var ts))
            return new LogLine(ts, stream, line[(space + 1)..]);
        return new LogLine(null, stream, line);
    }
}
