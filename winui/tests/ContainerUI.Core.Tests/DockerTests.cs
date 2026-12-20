using System.Buffers.Binary;
using System.Text;
using ContainerUI.Core.Docker;
using ContainerUI.Core.Models;

namespace ContainerUI.Core.Tests;

public class StreamDecoderTests
{
    private static byte[] Frame(byte stream, string text)
    {
        var payload = Encoding.UTF8.GetBytes(text);
        var frame = new byte[8 + payload.Length];
        frame[0] = stream;
        BinaryPrimitives.WriteUInt32BigEndian(frame.AsSpan(4), (uint)payload.Length);
        payload.CopyTo(frame, 8);
        return frame;
    }

    [Fact]
    public async Task Demultiplexes_frames_and_joins_split_lines()
    {
        var bytes = Frame(1, "hello ").Concat(Frame(2, "oops\n")).Concat(Frame(1, "world\nlast")).ToArray();
        var lines = new List<(LogStream, string)>();
        await foreach (var l in StreamDecoder.ReadLinesAsync(new MemoryStream(bytes), tty: false, TestContext.Current.CancellationToken))
            lines.Add(l);
        Assert.Equal([(LogStream.Stderr, "oops"), (LogStream.Stdout, "hello world"), (LogStream.Stdout, "last")], lines);
    }

    [Fact]
    public async Task Reads_tty_streams_as_plain_text()
    {
        var lines = new List<string>();
        await foreach (var (_, l) in StreamDecoder.ReadLinesAsync(new MemoryStream(Encoding.UTF8.GetBytes("a\r\nb\n")), tty: true, TestContext.Current.CancellationToken))
            lines.Add(l);
        Assert.Equal(["a", "b"], lines);
    }

    [Fact]
    public void Parses_timestamps()
    {
        var line = StreamDecoder.ParseTimestamped(LogStream.Stdout, "2026-12-17T09:02:12.031234567Z Listening on :80");
        Assert.Equal("Listening on :80", line.Text);
        Assert.Equal(new DateTimeOffset(2026, 12, 17, 9, 2, 12, TimeSpan.Zero), line.Timestamp!.Value.AddTicks(-(line.Timestamp.Value.Ticks % TimeSpan.TicksPerSecond)));
        Assert.Null(StreamDecoder.ParseTimestamped(LogStream.Stdout, "no timestamp here").Timestamp);
    }
}

public class FileListingTests
{
    [Fact]
    public void Parses_and_sorts_folders_first()
    {
        var output = "f|2400|1765962000|-rw-r--r--|index.ts\nd|4096|1765962000|drwxr-xr-x|routes\nf|12|0|-rw-r--r--|a|b.txt\n";
        var files = FileListing.Parse(output);
        Assert.Equal(["routes", "a|b.txt", "index.ts"], files.Select(f => f.Name));
        Assert.True(files[0].IsDirectory);
        Assert.Equal(2400, files[2].Size);
        Assert.Null(files[1].Modified);
    }

    [Theory]
    [InlineData("/app/src", "/app")]
    [InlineData("/app", "/")]
    [InlineData("/", "/")]
    public void Parent(string path, string expected) => Assert.Equal(expected, FileListing.Parent(path));
}

public class RunRequestBuilderTests
{
    private static RunContainerRequest Sample(bool rm = false) => new(
        "postgres:16", "pg-dev",
        [new PortBinding("5432", "5432")],
        [new VolumeBinding(VolumeKind.Named, "pg-data", "/var/lib/postgresql/data", false), new VolumeBinding(VolumeKind.HostFolder, @"C:\src\init", "/docker-entrypoint-initdb.d", true)],
        [new("POSTGRES_PASSWORD", "change me")],
        null, "unless-stopped", null, rm, false);

    [Fact]
    public void Preview_matches_docker_run()
    {
        var preview = RunRequestBuilder.BuildPreview(Sample());
        Assert.Equal(
            "docker run -d \\\n  --name pg-dev \\\n  -p 5432:5432 \\\n  -v pg-data:/var/lib/postgresql/data \\\n  -v 'C:\\src\\init:/docker-entrypoint-initdb.d:ro' \\\n  -e 'POSTGRES_PASSWORD=change me' \\\n  --restart unless-stopped \\\n  postgres:16",
            preview);
    }

    [Fact]
    public void Body_translates_host_folders_and_skips_restart_with_autoremove()
    {
        var body = RunRequestBuilder.BuildCreateBody(Sample(rm: true), ContainerUI.Core.Util.PathTranslator.WindowsToWsl);
        var host = body["HostConfig"]!;
        Assert.Equal("/mnt/c/src/init:/docker-entrypoint-initdb.d:ro", host["Binds"]![1]!.GetValue<string>());
        Assert.Equal("5432", host["PortBindings"]!["5432/tcp"]![0]!["HostPort"]!.GetValue<string>());
        Assert.Null(host["RestartPolicy"]);
        Assert.True(host["AutoRemove"]!.GetValue<bool>());
    }
}
