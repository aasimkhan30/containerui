using System.Diagnostics;
using System.IO.Pipes;

namespace ContainerUI.Core.Docker;

/// <summary>Opens a raw byte stream to an engine's API socket. Each HTTP connection gets its own stream.</summary>
public delegate ValueTask<Stream> ConnectStream(CancellationToken ct);

public static class Transports
{
    /// <summary>"npipe:////./pipe/docker_engine" → a named-pipe connection to "docker_engine".</summary>
    public static ConnectStream NamedPipe(string endpoint)
    {
        var name = PipeName(endpoint);
        return async ct =>
        {
            var pipe = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
            try
            {
                await pipe.ConnectAsync(3000, ct);
                return pipe;
            }
            catch
            {
                await pipe.DisposeAsync();
                throw;
            }
        };
    }

    public static string PipeName(string endpoint)
    {
        var e = endpoint.Trim();
        var i = e.LastIndexOf("/pipe/", StringComparison.OrdinalIgnoreCase);
        if (i >= 0) return e[(i + 6)..];
        i = e.LastIndexOf(@"\pipe\", StringComparison.OrdinalIgnoreCase);
        return i >= 0 ? e[(i + 6)..] : e;
    }

    /// <summary>
    /// Bridges to a Unix socket inside a WSL distro by running socat there and talking over its stdin/stdout.
    /// Runs as root so the socket's permissions do not matter.
    /// </summary>
    public static ConnectStream WslSocat(string distro, string socketPath) => ct =>
    {
        var psi = new ProcessStartInfo("wsl.exe")
        {
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        foreach (var a in new[] { "-d", distro, "-u", "root", "--", "socat", "-", "UNIX-CONNECT:" + socketPath })
            psi.ArgumentList.Add(a);
        var process = Process.Start(psi) ?? throw new IOException("Could not start wsl.exe.");
        process.StandardError.BaseStream.CopyToAsync(Stream.Null, ct);
        return ValueTask.FromResult<Stream>(new ProcessDuplexStream(process));
    };
}

/// <summary>A read/write stream over a child process's stdout and stdin.</summary>
internal sealed class ProcessDuplexStream(Process process) : Stream
{
    private readonly Stream _out = process.StandardOutput.BaseStream;
    private readonly Stream _in = process.StandardInput.BaseStream;

    public override bool CanRead => true;
    public override bool CanWrite => true;
    public override bool CanSeek => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

    public override int Read(byte[] buffer, int offset, int count) => _out.Read(buffer, offset, count);
    public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken ct = default) => _out.ReadAsync(buffer, ct);
    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken ct) => _out.ReadAsync(buffer, offset, count, ct);

    public override void Write(byte[] buffer, int offset, int count) { _in.Write(buffer, offset, count); _in.Flush(); }
    public override async ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken ct = default)
    {
        await _in.WriteAsync(buffer, ct);
        await _in.FlushAsync(ct);
    }
    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken ct) => WriteAsync(buffer.AsMemory(offset, count), ct).AsTask();

    public override void Flush() => _in.Flush();
    public override Task FlushAsync(CancellationToken ct) => _in.FlushAsync(ct);
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            try { if (!process.HasExited) process.Kill(); } catch { }
            process.Dispose();
        }
        base.Dispose(disposing);
    }
}
