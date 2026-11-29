using System.Text.Json;
using System.Windows;
using Navegador.Core;

namespace Navegador.Api;

/// <summary>
/// Pedidos con respuesta de la API (fase 6.3): {"type":"call","id":N,"method":"…","params":{…}} →
/// {"type":"result","id":N,"result":…} o {"type":"result","id":N,"error":"…"}. Cada método exige un permiso. Las
/// ventanas privadas no existen para la API: no se listan, no se leen y no se controlan.
/// </summary>
internal static class ApiMethods
{
    public const string TabsRead = "tabs.read";
    public const string TabsControl = "tabs.control";
    public const string MeetingControl = "meeting.control";
    /// <summary>Ver favoritos, historial y el estado de la sincronización.</summary>
    public const string DataRead = "data.read";
    /// <summary>Agregar y quitar favoritos y sincronizar ahora.</summary>
    public const string DataWrite = "data.write";
    private const int MaxPageChars = 100_000;
    private const int DefaultHistoryLimit = 50;
    private const int MaxHistoryLimit = 500;

    private static readonly Dictionary<string, string> Required = new()
    {
        ["tabs.list"] = TabsRead,
        ["page.text"] = TabsRead,
        ["tabs.open"] = TabsControl,
        ["tabs.activate"] = TabsControl,
        ["tabs.close"] = TabsControl,
        ["tabs.navigate"] = TabsControl,
        ["tabs.back"] = TabsControl,
        ["tabs.forward"] = TabsControl,
        ["tabs.reload"] = TabsControl,
        ["meeting.set"] = MeetingControl,
        ["bookmarks.list"] = DataRead,
        ["history.search"] = DataRead,
        ["sync.status"] = DataRead,
        ["bookmarks.add"] = DataWrite,
        ["bookmarks.remove"] = DataWrite,
        ["sync.now"] = DataWrite,
    };

    public readonly record struct Reply(object? Result, string? Error);

    public static async Task<Reply> CallAsync(AppServices app, IReadOnlyCollection<string> scopes, string method, JsonElement args)
    {
        if (!Required.TryGetValue(method, out var scope)) return new(null, $"método desconocido: {method}");
        if (!scopes.Contains(scope)) return new(null, $"falta el permiso {scope}");
        try
        {
            var op = Application.Current.Dispatcher.InvokeAsync(() => RunAsync(app, method, args));
            return await await op.Task;
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException or KeyNotFoundException or FormatException)
        {
            return new(null, ex.Message);
        }
    }

    private static IEnumerable<MainWindow> NormalWindows() =>
        Application.Current.Windows.OfType<MainWindow>().Where(w => !w.IsPrivate);

    private static IEnumerable<(MainWindow Window, BrowserTab Tab)> NormalTabs() =>
        NormalWindows().SelectMany(w => w.Tabs.Select(t => (w, t)));

    private static (MainWindow Window, BrowserTab Tab) FindTab(JsonElement args)
    {
        if (args.ValueKind == JsonValueKind.Object && args.TryGetProperty("tab", out var t) && t.ValueKind == JsonValueKind.Number)
        {
            var id = t.GetInt32();
            foreach (var x in NormalTabs()) if (x.Tab.Id == id) return x;
            throw new ArgumentException($"no hay una pestaña {id} (las de ventanas privadas no se ven)");
        }
        // Sin pestaña: la activa de la ventana normal que se usó por última vez.
        var w = NormalWindows().OrderByDescending(m => m.IsActive).FirstOrDefault()
                ?? throw new InvalidOperationException("no hay una ventana normal abierta");
        return (w, w.ActiveTab ?? throw new InvalidOperationException("no hay pestaña activa"));
    }

    /// <summary>Pestaña con el motor andando: la API no despierta pestañas dormidas a escondidas (no gasta RAM).</summary>
    private static (MainWindow Window, BrowserTab Tab) FindLiveTab(JsonElement args)
    {
        var x = FindTab(args);
        if (x.Tab.State != TabState.Live || x.Tab.Core is null)
            throw new InvalidOperationException("la pestaña está dormida: no se despierta desde la API (activala con tabs.activate)");
        return x;
    }

    /// <summary>Dirección http/https del parámetro "url", o null (nada de file:, javascript:, data: ni páginas propias).</summary>
    private static string? WebUrl(JsonElement args)
    {
        var url = args.GetProperty("url").GetString() ?? "";
        return Uri.TryCreate(url, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" ? u.AbsoluteUri : null;
    }

    private static string? OptionalString(JsonElement args, string name) =>
        args.ValueKind == JsonValueKind.Object && args.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String
            ? v.GetString()
            : null;

    private static async Task<Reply> RunAsync(AppServices app, string method, JsonElement args)
    {
        switch (method)
        {
            case "tabs.list":
                return new(NormalTabs().Select(x => new
                {
                    id = x.Tab.Id, title = x.Tab.Title, url = x.Tab.Url, active = x.Tab.IsActive,
                    state = x.Tab.State.ToString(), meeting = x.Tab.InMeeting,
                }).ToList(), null);

            case "page.text":
            {
                var (w, tab) = FindTab(args);
                if (tab.InternalPage is not null) return new(null, "es una página propia del navegador, no un sitio");
                if (tab.State != TabState.Live || tab.Core is null)
                    return new(null, "la pestaña está dormida: no se despierta desde la API (activala con tabs.activate)");
                var text = await w.ReadPageTextAsync(tab);
                if (text is null) return new(null, "la página no contestó");
                var truncated = text.Length > MaxPageChars;
                return new(new { tab = tab.Id, title = tab.Title, url = tab.Url, text = truncated ? text[..MaxPageChars] : text, truncated }, null);
            }

            case "tabs.open":
            {
                if (WebUrl(args) is not { } url) return new(null, "sólo direcciones http:// o https://");
                var (w, _) = FindTab(default);
                var tab = await w.OpenForApiAsync(url);
                return new(new { tab = tab.Id }, null);
            }

            case "tabs.activate":
            {
                var (w, tab) = FindTab(args);
                await w.ActivateForApiAsync(tab);
                return new(new { tab = tab.Id }, null);
            }

            case "tabs.close":
            {
                if (args.ValueKind != JsonValueKind.Object || !args.TryGetProperty("tab", out var closeId) || closeId.ValueKind != JsonValueKind.Number)
                    return new(null, "falta tab: el id de la pestaña a cerrar (de tabs.list)");
                var (w, tab) = FindTab(args);
                // Cerrar la última pestaña cierra la ventana: eso lo decide la persona, no una app.
                if (w.Tabs.Count == 1) return new(null, "es la única pestaña de la ventana: cerrarla cerraría la ventana");
                await w.CloseForApiAsync(tab);
                return new(new { tab = tab.Id, closed = true }, null);
            }

            case "tabs.navigate":
            {
                if (WebUrl(args) is not { } url) return new(null, "sólo direcciones http:// o https://");
                var (w, tab) = FindLiveTab(args);
                w.NavigateForApi(tab, url);
                return new(new { tab = tab.Id, url }, null);
            }

            case "tabs.back":
            case "tabs.forward":
            {
                var (w, tab) = FindLiveTab(args);
                var back = method == "tabs.back";
                if (!w.GoForApi(tab, back)) return new(null, back ? "no hay página anterior en esa pestaña" : "no hay página siguiente en esa pestaña");
                return new(new { tab = tab.Id }, null);
            }

            case "tabs.reload":
            {
                var (w, tab) = FindLiveTab(args);
                w.ReloadForApi(tab);
                return new(new { tab = tab.Id }, null);
            }

            case "meeting.set":
            {
                var (w, tab) = FindTab(args);
                var on = args.GetProperty("on").GetBoolean();
                if (on && tab.InternalPage is not null) return new(null, "el modo reunión es para sitios, no para páginas propias");
                await w.SetMeetingForApiAsync(tab, on);
                return new(new { tab = tab.Id, meeting = tab.InMeeting, reloaded = true }, null);
            }

            case "bookmarks.list":
                return new(app.Data.Bookmarks.Select(b => new { url = b.Url, title = b.Title }).ToList(), null);

            case "bookmarks.add":
            {
                if (WebUrl(args) is not { } url) return new(null, "sólo direcciones http:// o https://");
                var normalized = BrowserData.Normalize(url);
                var existing = app.Data.Bookmarks.FirstOrDefault(b => b.Url == normalized);
                var title = OptionalString(args, "title")?.Trim();
                if (string.IsNullOrEmpty(title))
                {
                    // Ya estaba y no se pidió otro título: queda como está.
                    if (existing is not null) return new(new { url = normalized, title = existing.Title, added = false, renamed = false }, null);
                    // Sin título: el del historial si la página ya se visitó; si no, la dirección.
                    title = app.Data.History.FirstOrDefault(h => h.Url == normalized)?.Title is { Length: > 0 } known ? known : normalized;
                }
                var changed = app.Data.AddBookmark(url, title, DateTime.UtcNow);
                if (changed) DataChanged(app, existing is null ? "bookmark_added" : "bookmark_renamed");
                return new(new { url = normalized, title, added = changed && existing is null, renamed = changed && existing is not null }, null);
            }

            case "bookmarks.remove":
            {
                var url = args.GetProperty("url").GetString() ?? "";
                var removed = app.Data.RemoveBookmark(url, DateTime.UtcNow);
                if (removed) DataChanged(app, "bookmark_removed");
                return new(new { url = BrowserData.Normalize(url), removed }, null);
            }

            case "history.search":
            {
                var query = OptionalString(args, "query")?.Trim() ?? "";
                var limit = DefaultHistoryLimit;
                if (args.ValueKind == JsonValueKind.Object && args.TryGetProperty("limit", out var l) && l.ValueKind == JsonValueKind.Number)
                    limit = Math.Clamp(l.GetInt32(), 1, MaxHistoryLimit);
                var found = app.Data.History
                    .Where(h => query.Length == 0
                                || h.Url.Contains(query, StringComparison.OrdinalIgnoreCase)
                                || h.Title.Contains(query, StringComparison.OrdinalIgnoreCase))
                    .OrderByDescending(h => h.LastVisitUtc)
                    .Take(limit)
                    .Select(h => new { url = h.Url, title = h.Title, lastVisitUtc = h.LastVisitUtc, visits = h.Visits })
                    .ToList();
                return new(found, null);
            }

            case "sync.status":
                return new(SyncStatus(app), null);

            case "sync.now":
            {
                var sync = app.Sync;
                if (!sync.SignedIn) return new(null, "Astro no tiene una cuenta conectada: se conecta en Ajustes → Cuenta");
                if (!sync.HasKey) return new(null, "falta la frase de cifrado en esta PC: se ingresa en Ajustes → Cuenta");
                await sync.SyncNowAsync();
                app.Log.Event("api_sync_now", ("ok", sync.LastError is null));
                return sync.LastError is { } error ? new(null, error) : new(SyncStatus(app), null);
            }
        }
        return new(null, $"método desconocido: {method}");
    }

    private static object SyncStatus(AppServices app)
    {
        var s = app.Sync;
        return new { signedIn = s.SignedIn, login = s.Login, hasKey = s.HasKey, lastSyncUtc = s.LastSyncUtc, lastError = s.LastError, busy = s.Busy };
    }

    /// <summary>Los favoritos cambiaron desde la API: se guardan (SaveData avisa a la sincronización) y se redibujan las ventanas.</summary>
    private static void DataChanged(AppServices app, string logEvent)
    {
        app.SaveData();
        app.Log.Event(logEvent, ("source", "api"));
        foreach (var w in NormalWindows()) w.RefreshDataForApi();
    }
}
