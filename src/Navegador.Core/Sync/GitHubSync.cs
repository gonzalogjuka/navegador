using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Navegador.Core.Sync;

/// <summary>Código para entrar con GitHub sin escribir la contraseña en Astro (device flow).</summary>
public sealed record GitHubDeviceCode(string DeviceCode, string UserCode, string VerificationUri, int ExpiresInSeconds, int IntervalSeconds);

/// <summary>El astro-sync.json de la cuenta: en qué gist está y su contenido (el sobre cifrado).</summary>
public sealed record GitHubRemote(string GistId, string Content);

/// <summary>Error de GitHub con un texto en español para mostrar. <see cref="Unauthorized"/>: el token ya no sirve.</summary>
public sealed class GitHubException(string message, bool unauthorized = false, Exception? inner = null) : Exception(message, inner)
{
    public bool Unauthorized { get; } = unauthorized;
}

/// <summary>
/// La cuenta de la sincronización: una cuenta de GitHub (OAuth device flow, permiso "gist") y un gist secreto con un solo
/// archivo, astro-sync.json, que ya llega cifrado (ver <see cref="SyncCrypto"/>). No guarda estado: quien la usa
/// conserva el token y el id del gist.
/// </summary>
public sealed class GitHubSync(HttpClient http)
{
    /// <summary>OAuth App "Astro" de Gonzalo (device flow habilitado). El client id de una app pública no es secreto.</summary>
    public const string GitHubClientId = "Ov23liHVKWlmZJ6VgM7i";
    public const string FileName = "astro-sync.json";
    public const string GistDescription = "Astro: datos cifrados";
    private const string ApiBase = "https://api.github.com";
    private const int PageSize = 100;
    private const int MaxPages = 30;

    /// <summary>Pide el código que la persona escribe en github.com/login/device.</summary>
    public async Task<GitHubDeviceCode> RequestDeviceCodeAsync(CancellationToken ct)
    {
        using var req = new HttpRequestMessage(HttpMethod.Post, "https://github.com/login/device/code")
        {
            Content = new FormUrlEncodedContent([new("client_id", GitHubClientId), new("scope", "gist")]),
        };
        var o = await SendForJsonAsync(req, token: null, ct);
        if (o["error"] is not null || Str(o, "device_code") is not { } device || Str(o, "user_code") is not { } user)
            throw new GitHubException("GitHub no dio un código para entrar. Probá de nuevo en un rato.");
        return new GitHubDeviceCode(device, user, Str(o, "verification_uri") ?? "https://github.com/login/device",
            Int(o, "expires_in") ?? 900, Int(o, "interval") ?? 5);
    }

    /// <summary>
    /// Espera a que la persona autorice el código en GitHub y devuelve el token. Respeta el intervalo que pide GitHub
    /// (y lo alarga con slow_down). <see cref="GitHubException"/> si venció, lo rechazó o GitHub no lo acepta.
    /// </summary>
    public async Task<string> WaitForTokenAsync(GitHubDeviceCode code, CancellationToken ct)
    {
        var interval = Math.Max(code.IntervalSeconds, 1);
        var deadline = DateTime.UtcNow.AddSeconds(code.ExpiresInSeconds);
        while (true)
        {
            await Task.Delay(TimeSpan.FromSeconds(interval), ct);
            if (DateTime.UtcNow > deadline) throw new GitHubException("El código venció. Probá de nuevo.");
            using var req = new HttpRequestMessage(HttpMethod.Post, "https://github.com/login/oauth/access_token")
            {
                Content = new FormUrlEncodedContent([
                    new("client_id", GitHubClientId), new("device_code", code.DeviceCode),
                    new("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ]),
            };
            var o = await SendForJsonAsync(req, token: null, ct);
            if (Str(o, "access_token") is { Length: > 0 } token) return token;
            switch (Str(o, "error"))
            {
                case "authorization_pending":
                    break;
                case "slow_down":
                    interval = Int(o, "interval") ?? interval + 5;
                    break;
                case "expired_token":
                    throw new GitHubException("El código venció. Probá de nuevo.");
                case "access_denied":
                    throw new GitHubException("No diste permiso en GitHub.");
                case var error:
                    throw new GitHubException($"GitHub no aceptó el ingreso ({error ?? "sin detalle"}).");
            }
        }
    }

    /// <summary>Usuario de GitHub del token.</summary>
    public async Task<string> GetLoginAsync(string token, CancellationToken ct)
    {
        using var req = new HttpRequestMessage(HttpMethod.Get, ApiBase + "/user");
        var o = await SendForJsonAsync(req, token, ct);
        return Str(o, "login") ?? throw new GitHubException("GitHub no devolvió el usuario.");
    }

    /// <summary>
    /// Busca y lee astro-sync.json: primero en <paramref name="knownGistId"/> (el de la última vez) y, si ya no está, en
    /// los gists de la cuenta (el más reciente que lo tenga). Null si la cuenta todavía no tiene datos de Astro.
    /// </summary>
    public async Task<GitHubRemote?> FindAsync(string token, string? knownGistId, CancellationToken ct)
    {
        if (knownGistId is not null && await ReadAsync(token, knownGistId, ct) is { } known) return known;
        string? bestId = null;
        var bestUpdated = DateTime.MinValue;
        for (var page = 1; page <= MaxPages; page++)
        {
            using var req = new HttpRequestMessage(HttpMethod.Get, $"{ApiBase}/gists?per_page={PageSize}&page={page}");
            var node = await SendForNodeAsync(req, token, ct);
            if (node is not JsonArray gists) throw new GitHubException("GitHub devolvió una lista de gists inválida.");
            foreach (var g in gists.OfType<JsonObject>())
            {
                if (g["files"] is not JsonObject files || !files.ContainsKey(FileName) || Str(g, "id") is not { } id) continue;
                var updated = DateTime.TryParse(Str(g, "updated_at"), System.Globalization.CultureInfo.InvariantCulture,
                    System.Globalization.DateTimeStyles.AdjustToUniversal, out var u) ? u : DateTime.MinValue;
                if (bestId is null || updated > bestUpdated) (bestId, bestUpdated) = (id, updated);
            }
            if (gists.Count < PageSize) break;
        }
        return bestId is null ? null : await ReadAsync(token, bestId, ct);
    }

    /// <summary>Guarda astro-sync.json: actualiza el gist o, si no hay (o lo borraron), crea uno secreto. Devuelve su id.</summary>
    public async Task<string> WriteAsync(string token, string? gistId, string content, CancellationToken ct)
    {
        var files = new JsonObject { [FileName] = new JsonObject { ["content"] = content } };
        if (gistId is not null)
        {
            using var patch = new HttpRequestMessage(HttpMethod.Patch, $"{ApiBase}/gists/{Uri.EscapeDataString(gistId)}")
            {
                Content = JsonBody(new JsonObject { ["files"] = files }),
            };
            using var res = await SendAsync(patch, token, ct);
            if (res.StatusCode != HttpStatusCode.NotFound)
            {
                await EnsureSuccessAsync(res, ct);
                return gistId;
            }
            files = new JsonObject { [FileName] = new JsonObject { ["content"] = content } };
        }
        using var post = new HttpRequestMessage(HttpMethod.Post, ApiBase + "/gists")
        {
            Content = JsonBody(new JsonObject { ["description"] = GistDescription, ["public"] = false, ["files"] = files }),
        };
        var created = await SendForJsonAsync(post, token, ct);
        return Str(created, "id") ?? throw new GitHubException("GitHub no devolvió el gist creado.");
    }

    /// <summary>Lee astro-sync.json de un gist; null si el gist o el archivo ya no existen.</summary>
    private async Task<GitHubRemote?> ReadAsync(string token, string gistId, CancellationToken ct)
    {
        using var req = new HttpRequestMessage(HttpMethod.Get, $"{ApiBase}/gists/{Uri.EscapeDataString(gistId)}");
        using var res = await SendAsync(req, token, ct);
        if (res.StatusCode == HttpStatusCode.NotFound) return null;
        await EnsureSuccessAsync(res, ct);
        var gist = await ReadJsonAsync(res, ct) as JsonObject;
        if (gist?["files"]?[FileName] is not JsonObject file) return null;
        var content = Str(file, "content");
        if (file["truncated"]?.GetValue<bool>() == true || content is null)
        {
            // La API corta los archivos de más de 1 MB: el contenido entero está en raw_url (gist secreto: no pide token).
            if (Str(file, "raw_url") is not { } raw || !Uri.TryCreate(raw, UriKind.Absolute, out var rawUri)
                || rawUri.Scheme != Uri.UriSchemeHttps || !rawUri.Host.EndsWith("githubusercontent.com", StringComparison.OrdinalIgnoreCase))
                throw new GitHubException("GitHub no devolvió los datos completos de la cuenta.");
            using var rawReq = new HttpRequestMessage(HttpMethod.Get, rawUri);
            using var rawRes = await SendAsync(rawReq, token: null, ct);
            await EnsureSuccessAsync(rawRes, ct);
            content = await rawRes.Content.ReadAsStringAsync(ct);
        }
        return new GitHubRemote(gistId, content);
    }

    private async Task<HttpResponseMessage> SendAsync(HttpRequestMessage req, string? token, CancellationToken ct)
    {
        req.Headers.UserAgent.ParseAdd("Astro");
        if (req.RequestUri?.Host == "api.github.com")
        {
            req.Headers.Accept.ParseAdd("application/vnd.github+json");
            req.Headers.Add("X-GitHub-Api-Version", "2022-11-28");
        }
        else req.Headers.Accept.ParseAdd("application/json");
        if (token is not null) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        try
        {
            return await http.SendAsync(req, HttpCompletionOption.ResponseContentRead, ct);
        }
        catch (HttpRequestException ex)
        {
            throw new GitHubException("No hay conexión con GitHub. Se reintenta solo.", inner: ex);
        }
        catch (TaskCanceledException ex) when (!ct.IsCancellationRequested)
        {
            throw new GitHubException("GitHub no respondió a tiempo. Se reintenta solo.", inner: ex);
        }
    }

    private async Task<JsonNode?> SendForNodeAsync(HttpRequestMessage req, string? token, CancellationToken ct)
    {
        using var res = await SendAsync(req, token, ct);
        await EnsureSuccessAsync(res, ct);
        return await ReadJsonAsync(res, ct);
    }

    private async Task<JsonObject> SendForJsonAsync(HttpRequestMessage req, string? token, CancellationToken ct) =>
        await SendForNodeAsync(req, token, ct) as JsonObject ?? throw new GitHubException("GitHub devolvió una respuesta inválida.");

    private static async Task EnsureSuccessAsync(HttpResponseMessage res, CancellationToken ct)
    {
        if (res.IsSuccessStatusCode) return;
        var status = (int)res.StatusCode;
        if (status == 401) throw new GitHubException("GitHub cerró la sesión de Astro. Volvé a entrar con tu cuenta.", unauthorized: true);
        if (status is 403 or 429)
        {
            var body = await res.Content.ReadAsStringAsync(ct);
            if (res.Headers.TryGetValues("x-ratelimit-remaining", out var left) && left.FirstOrDefault() == "0"
                || body.Contains("rate limit", StringComparison.OrdinalIgnoreCase))
                throw new GitHubException("GitHub está frenando los pedidos por un rato. Se reintenta solo.");
            throw new GitHubException("GitHub no dio permiso para los gists. Volvé a entrar con tu cuenta.", unauthorized: true);
        }
        if (status >= 500) throw new GitHubException("GitHub no responde ahora. Se reintenta solo.");
        throw new GitHubException($"GitHub rechazó el pedido (error {status}).");
    }

    private static async Task<JsonNode?> ReadJsonAsync(HttpResponseMessage res, CancellationToken ct)
    {
        var text = await res.Content.ReadAsStringAsync(ct);
        try { return JsonNode.Parse(text); }
        catch (JsonException ex) { throw new GitHubException("GitHub devolvió una respuesta inválida.", inner: ex); }
    }

    private static StringContent JsonBody(JsonObject o) => new(o.ToJsonString(), Encoding.UTF8, "application/json");

    private static string? Str(JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : null;

    private static int? Int(JsonObject o, string key) =>
        o[key] is JsonValue v && v.TryGetValue<int>(out var i) ? i : null;
}
