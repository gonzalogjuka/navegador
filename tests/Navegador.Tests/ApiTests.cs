using Navegador.Core;

namespace Navegador.Tests;

public class IntegrationStoreTests
{
    [Fact]
    public void Granted_token_is_found_and_only_a_hash_is_stored()
    {
        var store = new IntegrationStore();
        var token = store.Grant("Traductor", ["meeting.audio"], DateTime.UtcNow);
        var grant = store.Find(token);
        Assert.NotNull(grant);
        Assert.Equal("Traductor", grant!.App);
        Assert.Contains("meeting.audio", grant.Scopes);
        Assert.DoesNotContain(store.Grants, g => g.TokenSha256.Contains(token));
    }

    [Theory]
    [InlineData("")]
    [InlineData("no-existe")]
    public void Unknown_token_is_rejected(string token)
    {
        var store = new IntegrationStore();
        store.Grant("Traductor", ["meeting.audio"], DateTime.UtcNow);
        Assert.Null(store.Find(token));
    }

    [Fact]
    public void Survives_save_and_load_and_revoke_all_forgets_everything()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nav-int-{Guid.NewGuid():N}.json");
        try
        {
            var store = new IntegrationStore();
            var token = store.Grant("Traductor", ["meeting.audio"], DateTime.UtcNow);
            store.Save(path);
            var loaded = IntegrationStore.Load(path);
            Assert.NotNull(loaded.Find(token));
            loaded.RevokeAll();
            Assert.Null(loaded.Find(token));
        }
        finally { File.Delete(path); }
    }

    [Fact]
    public void Corrupt_file_loads_empty()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nav-int-{Guid.NewGuid():N}.json");
        File.WriteAllText(path, "{no es json");
        try { Assert.Empty(IntegrationStore.Load(path).Grants); }
        finally { File.Delete(path); }
    }

    [Fact]
    public void Add_scopes_widens_the_same_grant_and_keeps_the_token()
    {
        var store = new IntegrationStore();
        var token = store.Grant("Astro MCP", ["tabs.read", "tabs.control"], DateTime.UtcNow);
        Assert.True(store.AddScopes(token, ["data.read", "tabs.read", "data.write"]));
        var grant = Assert.Single(store.Grants);
        Assert.Same(grant, store.Find(token));
        Assert.Equal(new[] { "tabs.read", "tabs.control", "data.read", "data.write" }, grant.Scopes);
    }

    [Fact]
    public void Add_scopes_with_unknown_token_changes_nothing()
    {
        var store = new IntegrationStore();
        store.Grant("Astro MCP", ["tabs.read"], DateTime.UtcNow);
        Assert.False(store.AddScopes("no-existe", ["data.write"]));
        Assert.False(store.AddScopes(null, ["data.write"]));
        Assert.Equal(new[] { "tabs.read" }, store.Grants[0].Scopes);
    }

    [Fact]
    public void Denied_scopes_are_remembered_until_granted_and_survive_save_and_load()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nav-int-{Guid.NewGuid():N}.json");
        try
        {
            var store = new IntegrationStore();
            var token = store.Grant("Astro MCP", ["tabs.read"], DateTime.UtcNow);
            Assert.True(store.DenyScopes(token, ["data.write", "tabs.read"])); // lo que ya tiene no cuenta como rechazo
            store.Save(path);
            var loaded = IntegrationStore.Load(path);
            var grant = loaded.Find(token)!;
            Assert.Equal(new[] { "data.write" }, grant.Denied);
            Assert.Equal(new[] { "tabs.read" }, grant.Scopes);
            loaded.AddScopes(token, ["data.write"]);
            Assert.Empty(grant.Denied);
            Assert.Contains("data.write", grant.Scopes);
        }
        finally { File.Delete(path); }
    }

    [Fact]
    public void Files_from_before_denied_existed_load_with_an_empty_list()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nav-int-{Guid.NewGuid():N}.json");
        File.WriteAllText(path, """{"Grants":[{"App":"Eco","TokenSha256":"AB","Scopes":["meeting.audio"],"CreatedUtc":"2026-01-01T00:00:00Z"}]}""");
        try { Assert.Empty(Assert.Single(IntegrationStore.Load(path).Grants).Denied); }
        finally { File.Delete(path); }
    }
}

public class McpConfigTests
{
    private const string Exe = @"C:\Program Files\Astro\mcp\navegador-mcp.exe";

    [Fact]
    public void Adds_astro_and_keeps_everything_else()
    {
        var root = McpConfig.Parse("""
            {
              // comentario: se acepta al leer
              "theme": "oscuro, con ñ",
              "mcpServers": { "otro": { "command": "otro.exe", "args": ["-x"], "env": { "K": "v" } } },
            }
            """);
        McpConfig.SetServer(root, "astro", Exe, stdioType: false);
        var again = McpConfig.Parse(McpConfig.Serialize(root));
        Assert.Equal("oscuro, con ñ", again["theme"]!.GetValue<string>());
        Assert.Equal("otro.exe", again["mcpServers"]!["otro"]!["command"]!.GetValue<string>());
        Assert.Equal("v", again["mcpServers"]!["otro"]!["env"]!["K"]!.GetValue<string>());
        Assert.Equal(Exe, again["mcpServers"]!["astro"]!["command"]!.GetValue<string>());
        Assert.Empty(again["mcpServers"]!["astro"]!["args"]!.AsArray());
        Assert.Null(again["mcpServers"]!["astro"]!["type"]);
        Assert.True(McpConfig.HasServer(again, "astro", Exe.ToUpperInvariant()));
        Assert.False(McpConfig.HasServer(again, "astro", @"C:\otra\navegador-mcp.exe"));
        Assert.Contains("ñ", McpConfig.Serialize(root)); // sin \u00F1
    }

    [Fact]
    public void Empty_file_gets_mcp_servers()
    {
        var root = McpConfig.Parse("");
        McpConfig.SetServer(root, "astro", Exe, stdioType: false);
        Assert.True(McpConfig.HasServer(root, "astro", Exe));
    }

    [Fact]
    public void Omp_entry_has_stdio_type_and_is_taken_out_of_disabled_servers()
    {
        var root = McpConfig.Parse("""{"mcpServers":{},"disabledServers":["astro","design:slack"]}""");
        McpConfig.SetServer(root, "astro", Exe, stdioType: true);
        Assert.Equal("stdio", root["mcpServers"]!["astro"]!["type"]!.GetValue<string>());
        Assert.Equal(new[] { "design:slack" }, root["disabledServers"]!.AsArray().Select(n => n!.GetValue<string>()));
    }

    [Fact]
    public void Remove_takes_out_only_astro()
    {
        var root = McpConfig.Parse("""{"mcpServers":{"astro":{"command":"a.exe"},"otro":{"command":"b.exe"}}}""");
        Assert.True(McpConfig.RemoveServer(root, "astro"));
        Assert.False(McpConfig.RemoveServer(root, "astro"));
        Assert.NotNull(root["mcpServers"]!["otro"]);
    }

    [Theory]
    [InlineData("{no es json")]
    [InlineData("[1, 2]")]
    public void Broken_files_are_rejected_instead_of_overwritten(string text) =>
        Assert.Throws<InvalidDataException>(() => McpConfig.Parse(text));

    [Fact]
    public void Mcp_servers_that_is_not_an_object_is_rejected()
    {
        var root = McpConfig.Parse("""{"mcpServers":[]}""");
        Assert.Throws<InvalidDataException>(() => McpConfig.SetServer(root, "astro", Exe, stdioType: false));
    }
}

public class AudioFrameTests
{
    [Fact]
    public void Round_trips_kind_tab_rate_and_pcm()
    {
        byte[] pcm = [1, 2, 3, 4];
        var frame = AudioFrame.Encode(AudioFrame.Play, 42, 24000, pcm);
        Assert.True(AudioFrame.TryDecode(frame, out var kind, out var tab, out var rate, out var data));
        Assert.Equal(AudioFrame.Play, kind);
        Assert.Equal(42, tab);
        Assert.Equal(24000, rate);
        Assert.Equal(pcm, data);
    }

    [Theory]
    [InlineData(new byte[] { 2, 0, 0, 0 })]                          // corto
    [InlineData(new byte[] { 9, 1, 0, 0, 0, 0x80, 0x3E, 0, 0, 0, 0 })] // tipo desconocido
    [InlineData(new byte[] { 2, 1, 0, 0, 0, 0x10, 0, 0, 0, 0, 0 })]    // 16 Hz: fuera de rango
    [InlineData(new byte[] { 2, 1, 0, 0, 0, 0x80, 0x3E, 0, 0, 0 })]    // 16 kHz pero cantidad impar de bytes
    public void Rejects_malformed_frames(byte[] frame) =>
        Assert.False(AudioFrame.TryDecode(frame, out _, out _, out _, out _));
}

public class WebSocketHandshakeTests
{
    private const string Key = "dGhlIHNhbXBsZSBub25jZQ==";

    private static string Request(string host = "localhost:47800", string? origin = null, string path = "/v1") =>
        $"GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
        $"Sec-WebSocket-Key: {Key}\r\nSec-WebSocket-Version: 13\r\n" + (origin is null ? "" : $"Origin: {origin}\r\n") + "\r\n";

    [Theory]
    [InlineData("localhost:47800")]
    [InlineData("127.0.0.1:47800")]
    [InlineData("[::1]:47800")]
    public void Accepts_local_apps(string host)
    {
        var r = WebSocketHandshake.Check(Request(host));
        Assert.True(r.Ok, r.Reason);
        Assert.Contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=", r.Response); // ejemplo del RFC 6455
    }

    [Fact]
    public void Rejects_web_pages_which_always_send_origin() =>
        Assert.False(WebSocketHandshake.Check(Request(origin: "https://evil.example")).Ok);

    [Fact]
    public void Rejects_other_hosts_against_dns_rebinding() =>
        Assert.False(WebSocketHandshake.Check(Request(host: "evil.example:47800")).Ok);

    [Fact]
    public void Rejects_unknown_paths_and_plain_http()
    {
        Assert.False(WebSocketHandshake.Check(Request(path: "/otra")).Ok);
        Assert.False(WebSocketHandshake.Check("GET /v1 HTTP/1.1\r\nHost: localhost\r\n\r\n").Ok);
    }
}
