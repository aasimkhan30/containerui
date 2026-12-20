using ContainerUI.Core.Util;

namespace ContainerUI.Core.Tests;

public class CommandLineTests
{
    [Theory]
    [InlineData("npm run start", new[] { "npm", "run", "start" })]
    [InlineData("nginx -g \"daemon off;\"", new[] { "nginx", "-g", "daemon off;" })]
    [InlineData("sh -c 'echo hi there'", new[] { "sh", "-c", "echo hi there" })]
    [InlineData("  a\\ b  c ", new[] { "a b", "c" })]
    [InlineData("", new string[0])]
    public void Split_handles_quotes_and_escapes(string input, string[] expected) =>
        Assert.Equal(expected, CommandLine.Split(input));

    [Fact]
    public void Join_quotes_only_when_needed() =>
        Assert.Equal("nginx -g 'daemon off;' 'it'\\''s'", CommandLine.Join(["nginx", "-g", "daemon off;", "it's"]));
}

public class ImageReferenceTests
{
    [Theory]
    [InlineData("postgres", "postgres", "latest")]
    [InlineData("postgres:16", "postgres", "16")]
    [InlineData("localhost:5000/app", "localhost:5000/app", "latest")]
    [InlineData("ghcr.io/org/app:1.0", "ghcr.io/org/app", "1.0")]
    [InlineData("redis@sha256:abc", "redis", "sha256:abc")]
    public void Parse_splits_repository_and_tag(string input, string repo, string tag)
    {
        var r = ImageReference.Parse(input);
        Assert.Equal(repo, r.Repository);
        Assert.Equal(tag, r.Tag);
    }
}

public class PathTranslatorTests
{
    [Theory]
    [InlineData(@"C:\src\shop\web", "/mnt/c/src/shop/web")]
    [InlineData(@"D:\", "/mnt/d")]
    [InlineData("/already/linux", "/already/linux")]
    public void WindowsToWsl(string input, string expected) => Assert.Equal(expected, PathTranslator.WindowsToWsl(input));

    [Theory]
    [InlineData("/run/desktop/mnt/host/c/src/shop", null, @"C:\src\shop")]
    [InlineData("/mnt/d/data", null, @"D:\data")]
    [InlineData(@"C:\src\shop", null, @"C:\src\shop")]
    [InlineData("/var/lib/docker/volumes/x/_data", null, null)]
    [InlineData("/home/me/app", "Ubuntu", @"\\wsl.localhost\Ubuntu\home\me\app")]
    public void ToWindows(string input, string? distro, string? expected) => Assert.Equal(expected, PathTranslator.ToWindows(input, distro));
}

public class ShellCommandTests
{
    [Fact]
    public void Builds_try_in_order_script() =>
        Assert.Equal("command -v bash >/dev/null 2>&1 && exec bash || exec sh", ShellCommand.BuildTryShellsScript(["bash", "sh"]));

    [Fact]
    public void Chains_three_shells() =>
        Assert.Equal("command -v bash >/dev/null 2>&1 && exec bash || command -v zsh >/dev/null 2>&1 && exec zsh || exec sh",
            ShellCommand.BuildTryShellsScript(["bash", "zsh", "sh"]));

    [Fact]
    public void Ignores_unsafe_entries_and_falls_back_to_defaults()
    {
        Assert.Equal(["zsh", "sh"], ShellCommand.ParseShellList("zsh, sh; rm -rf /;"));
        Assert.Equal(["bash", "sh"], ShellCommand.ParseShellList("$(evil)"));
    }
}

public class SecretMaskerTests
{
    [Fact]
    public void Masks_secret_names_and_url_passwords()
    {
        Assert.Equal(SecretMasker.Mask, SecretMasker.MaskValue("POSTGRES_PASSWORD", "dev"));
        Assert.Equal("postgres://shop:" + SecretMasker.Mask + "@db:5432/shop", SecretMasker.MaskValue("DATABASE_URL", "postgres://shop:p4ss@db:5432/shop"));
        Assert.Equal("development", SecretMasker.MaskValue("NODE_ENV", "development"));
    }
}

public class EnvFileTests
{
    [Fact]
    public void Parses_common_forms()
    {
        var text = "# comment\nNODE_ENV=production\r\nexport API_URL=\"http://api:8080\"\nNAME='a b'\nPORT=3000 # web\n\nBROKEN\nEMPTY=\n";
        Assert.Equal(
            [new("NODE_ENV", "production"), new("API_URL", "http://api:8080"), new("NAME", "a b"), new("PORT", "3000"), new("EMPTY", "")],
            EnvFile.Parse(text));
    }
}
