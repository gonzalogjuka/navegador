using System.Text.Json;

namespace Navegador.Core;

/// <summary>Favorito. <paramref name="AddedUtc"/> es cuándo se agregó; en un data.json anterior a la 0.10 falta y queda
/// en <c>default</c>: cuenta como muy viejo pero válido (la sincronización lo conserva salvo que otra PC lo haya quitado).</summary>
public sealed record Bookmark(string Url, string Title, DateTime AddedUtc = default);

/// <summary>Lápida de un favorito quitado: la sincronización la necesita para que las otras PCs también lo quiten.</summary>
public sealed record RemovedBookmark(string Url, DateTime RemovedUtc);

public sealed class HistoryEntry
{
    public string Url { get; set; } = "";
    public string Title { get; set; } = "";
    public DateTime LastVisitUtc { get; set; }
    public int Visits { get; set; }
}

/// <summary>
/// Favoritos e historial locales (data.json). El historial guarda una entrada por URL (normalizada) y se recorta a
/// <see cref="MaxHistory"/> entradas (las visitadas hace más tiempo se van primero). Sólo http/https.
/// </summary>
public sealed class BrowserData
{
    public const int MaxHistory = 2000;
    /// <summary>Las lápidas de favoritos se olvidan a los 90 días (acá y en la cuenta).</summary>
    public static readonly TimeSpan TombstoneLifetime = TimeSpan.FromDays(90);

    public List<Bookmark> Bookmarks { get; set; } = [];
    /// <summary>Favoritos quitados en los últimos 90 días (url normalizada y cuándo).</summary>
    public List<RemovedBookmark> RemovedBookmarks { get; set; } = [];
    public List<HistoryEntry> History { get; set; } = [];
    /// <summary>Último "Borrar datos de navegación": la sincronización no vuelve a bajar lo visitado antes.</summary>
    public DateTime? HistoryClearedUtc { get; set; }

    private static readonly JsonSerializerOptions Json = new() { WriteIndented = false };

    public static bool IsRecordable(string url) =>
        url.StartsWith("https://", StringComparison.OrdinalIgnoreCase) || url.StartsWith("http://", StringComparison.OrdinalIgnoreCase);

    /// <summary>"https://a.com" y "https://a.com/" son la misma página.</summary>
    public static string Normalize(string url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var u) ? u.AbsoluteUri : url;

    public bool IsBookmarked(string url)
    {
        var n = Normalize(url);
        return Bookmarks.Any(b => b.Url == n);
    }

    /// <summary>Agrega o quita el favorito. Devuelve true si quedó agregado.</summary>
    public bool ToggleBookmark(string url, string title) => ToggleBookmark(url, title, DateTime.UtcNow);

    /// <inheritdoc cref="ToggleBookmark(string, string)"/>
    public bool ToggleBookmark(string url, string title, DateTime nowUtc)
    {
        if (RemoveBookmark(url, nowUtc)) return false;
        return AddBookmark(url, title, nowUtc);
    }

    /// <summary>
    /// Agrega el favorito (o le cambia el título si ya estaba) y borra su lápida. Devuelve true si cambió algo;
    /// false si la dirección no es http/https o ya estaba igual.
    /// </summary>
    public bool AddBookmark(string url, string? title, DateTime nowUtc)
    {
        url = Normalize(url);
        if (!IsRecordable(url)) return false;
        title = string.IsNullOrWhiteSpace(title) ? url : title;
        var i = Bookmarks.FindIndex(b => b.Url == url);
        if (i >= 0)
        {
            if (Bookmarks[i].Title == title) return false;
            Bookmarks[i] = Bookmarks[i] with { Title = title, AddedUtc = nowUtc };
            return true;
        }
        RemovedBookmarks.RemoveAll(r => r.Url == url);
        Bookmarks.Add(new Bookmark(url, title, nowUtc));
        return true;
    }

    /// <summary>Quita el favorito y deja su lápida. Devuelve true si estaba.</summary>
    public bool RemoveBookmark(string url, DateTime nowUtc)
    {
        url = Normalize(url);
        if (Bookmarks.RemoveAll(b => b.Url == url) == 0) return false;
        RemovedBookmarks.RemoveAll(r => r.Url == url || r.RemovedUtc < nowUtc - TombstoneLifetime);
        RemovedBookmarks.Add(new RemovedBookmark(url, nowUtc));
        return true;
    }

    public void AddVisit(string url, string title, DateTime nowUtc)
    {
        if (!IsRecordable(url)) return;
        url = Normalize(url);
        var e = History.FirstOrDefault(h => h.Url == url);
        if (e is null)
        {
            e = new HistoryEntry { Url = url };
            History.Add(e);
        }
        e.Visits++;
        e.LastVisitUtc = nowUtc;
        if (!string.IsNullOrWhiteSpace(title)) e.Title = title;
        if (History.Count > MaxHistory)
        {
            History.Sort((a, b) => b.LastVisitUtc.CompareTo(a.LastVisitUtc));
            History.RemoveRange(MaxHistory, History.Count - MaxHistory);
        }
    }

    public void UpdateTitle(string url, string title)
    {
        if (string.IsNullOrWhiteSpace(title)) return;
        url = Normalize(url);
        var e = History.FirstOrDefault(h => h.Url == url);
        if (e is not null) e.Title = title;
    }

    public IEnumerable<HistoryEntry> Recent(int count) => History.OrderByDescending(h => h.LastVisitUtc).Take(count);

    public void ClearHistory() => ClearHistory(DateTime.UtcNow);

    /// <summary>Borra el historial y anota cuándo, para que la sincronización lo borre también en la cuenta.</summary>
    public void ClearHistory(DateTime nowUtc)
    {
        History.Clear();
        HistoryClearedUtc = nowUtc;
    }

    public static BrowserData Load(string path)
    {
        try
        {
            if (!File.Exists(path)) return new();
            var d = JsonSerializer.Deserialize<BrowserData>(File.ReadAllText(path)) ?? new();
            d.Bookmarks ??= [];
            d.RemovedBookmarks ??= [];
            d.History ??= [];
            d.Bookmarks.RemoveAll(b => b is null || string.IsNullOrEmpty(b.Url));
            d.RemovedBookmarks.RemoveAll(r => r is null || string.IsNullOrEmpty(r.Url));
            d.History.RemoveAll(h => h is null || string.IsNullOrEmpty(h.Url));
            return d;
        }
        catch (JsonException)
        {
            return new();
        }
    }

    public void Save(string path)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var tmp = path + ".tmp";
        File.WriteAllText(tmp, JsonSerializer.Serialize(this, Json));
        File.Move(tmp, path, overwrite: true);
    }
}
