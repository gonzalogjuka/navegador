using System.Text.Json.Nodes;

namespace Navegador.Core.Sync;

/// <summary>Qué sincroniza esta PC (Settings.SyncBookmarks/SyncHistory/SyncSettings).</summary>
public sealed record SyncKinds(bool Bookmarks, bool History, bool Settings)
{
    public static SyncKinds From(Settings s) => new(s.SyncBookmarks, s.SyncHistory, s.SyncSettings);
}

/// <summary>Foto de los datos de esta PC para mezclar (se toma en el hilo de la UI).</summary>
public sealed record SyncLocal(
    IReadOnlyList<Bookmark> Bookmarks,
    IReadOnlyList<RemovedBookmark> RemovedBookmarks,
    IReadOnlyList<HistoryEntry> History,
    DateTime? HistoryClearedUtc,
    JsonObject? Settings,
    DateTime? SettingsUpdatedUtc)
{
    public static SyncLocal From(BrowserData data, Settings settings) => new(
        data.Bookmarks.ToList(), data.RemovedBookmarks.ToList(),
        data.History.Select(h => new HistoryEntry { Url = h.Url, Title = h.Title, LastVisitUtc = h.LastVisitUtc, Visits = h.Visits }).ToList(),
        data.HistoryClearedUtc, settings.ToSyncJson(), settings.UpdatedUtc);
}

/// <summary>Resultado de <see cref="SyncMerge.Merge"/>: lo que queda en la cuenta y lo que cambia en esta PC.</summary>
public sealed class SyncMergeResult
{
    /// <summary>Lo que tiene que quedar en la cuenta.</summary>
    public required SyncPayload Upload { get; init; }
    /// <summary>La cuenta no existía o su contenido es distinto de <see cref="Upload"/>.</summary>
    public required bool UploadNeeded { get; init; }

    /// <summary>Favoritos y lápidas mezclados; null si esta PC no sincroniza favoritos.</summary>
    public List<Bookmark>? Bookmarks { get; init; }
    public List<RemovedBookmark>? RemovedBookmarks { get; init; }
    public bool BookmarksChanged { get; init; }

    /// <summary>Historial mezclado (más reciente primero); null si esta PC no sincroniza el historial.</summary>
    public List<HistoryEntry>? History { get; init; }
    public DateTime? HistoryClearedUtc { get; init; }
    public bool HistoryChanged { get; init; }

    /// <summary>Ajustes de la cuenta que ganaron (más nuevos que los de esta PC); null si quedan los locales.</summary>
    public JsonObject? Settings { get; init; }
    public DateTime? SettingsUpdatedUtc { get; init; }

    public bool LocalChanged => BookmarksChanged || HistoryChanged || Settings is not null;

    /// <summary>Lleva el resultado a los datos de esta PC (en el hilo de la UI). No guarda en disco.</summary>
    public void ApplyTo(BrowserData data, Settings settings)
    {
        if (BookmarksChanged && Bookmarks is not null && RemovedBookmarks is not null)
        {
            data.Bookmarks.Clear();
            data.Bookmarks.AddRange(Bookmarks);
            data.RemovedBookmarks.Clear();
            data.RemovedBookmarks.AddRange(RemovedBookmarks);
        }
        if (HistoryChanged && History is not null)
        {
            data.History.Clear();
            data.History.AddRange(History);
            data.HistoryClearedUtc = HistoryClearedUtc;
        }
        if (Settings is not null) settings.ApplySyncJson(Settings, SettingsUpdatedUtc);
    }
}

/// <summary>
/// Mezcla de la sincronización: función pura, idéntica en el port a Rust (rust/astro-core/src/sync). Reglas:
/// <list type="bullet">
/// <item>Favoritos por URL normalizada: queda si su addedUtc máximo es mayor que el removedUtc máximo de su lápida
/// (empate: queda borrado). Título del agregado más nuevo (empate: el local). Orden: los locales en su orden y después
/// los nuevos de la cuenta por addedUtc. Lápidas: removedUtc máximo por URL; se descartan las de más de 90 días y la de
/// un favorito que volvió a ganar.</item>
/// <item>Historial por URL: lastVisitUtc y visits máximos, título del más reciente (empate: el local; vacío no pisa).
/// historyClearedUtc es el máximo de los dos y saca todo lo visitado hasta ese momento. Más reciente primero (a igual
/// fecha, los locales primero), recortado a <see cref="BrowserData.MaxHistory"/>.</item>
/// <item>Ajustes: gana el settingsUpdatedUtc más nuevo (null pierde; empate: los locales). Si ganan los locales, se
/// suben encima del objeto de la cuenta (las claves que esta versión no conoce quedan).</item>
/// <item>Un tipo apagado en esta PC no se sube ni se baja: queda lo que haya en la cuenta.</item>
/// </list>
/// </summary>
public static class SyncMerge
{
    public static SyncMergeResult Merge(SyncLocal local, SyncPayload? remote, SyncKinds kinds, DateTime nowUtc, string device)
    {
        var upload = new SyncPayload { UpdatedUtc = nowUtc, Device = device };
        List<Bookmark>? bookmarks = null;
        List<RemovedBookmark>? removed = null;
        var bookmarksChanged = false;
        if (kinds.Bookmarks)
        {
            (bookmarks, removed) = MergeBookmarks(local, remote, nowUtc);
            bookmarksChanged = !bookmarks.SequenceEqual(local.Bookmarks) || !removed.ToHashSet().SetEquals(local.RemovedBookmarks);
            upload.Bookmarks = bookmarks;
            upload.RemovedBookmarks = removed;
        }
        else
        {
            upload.Bookmarks = remote?.Bookmarks ?? [];
            upload.RemovedBookmarks = remote?.RemovedBookmarks ?? [];
        }

        List<HistoryEntry>? history = null;
        DateTime? cleared = null;
        var historyChanged = false;
        if (kinds.History)
        {
            (history, cleared) = MergeHistory(local, remote);
            historyChanged = cleared != local.HistoryClearedUtc || !SameHistory(history, local.History);
            upload.History = history;
            upload.HistoryClearedUtc = cleared;
        }
        else
        {
            upload.History = remote?.History ?? [];
            upload.HistoryClearedUtc = remote?.HistoryClearedUtc;
        }

        JsonObject? settings = null;
        DateTime? settingsUpdated = null;
        if (kinds.Settings)
        {
            var remoteDate = remote?.Settings is null ? null : remote.SettingsUpdatedUtc;
            if (remote?.Settings is { } rs && (remoteDate ?? DateTime.MinValue) > (local.SettingsUpdatedUtc ?? DateTime.MinValue))
            {
                settings = (JsonObject)rs.DeepClone();
                settingsUpdated = remoteDate;
                upload.Settings = (JsonObject)rs.DeepClone();
                upload.SettingsUpdatedUtc = remoteDate;
            }
            else
            {
                var merged = remote?.Settings is { } baseObj ? (JsonObject)baseObj.DeepClone() : new JsonObject();
                if (local.Settings is not null)
                    foreach (var (k, v) in local.Settings) merged[k] = v?.DeepClone();
                upload.Settings = merged;
                upload.SettingsUpdatedUtc = local.SettingsUpdatedUtc;
            }
        }
        else
        {
            upload.Settings = remote?.Settings is { } rs ? (JsonObject)rs.DeepClone() : null;
            upload.SettingsUpdatedUtc = remote?.Settings is null ? null : remote.SettingsUpdatedUtc;
        }

        return new SyncMergeResult
        {
            Upload = upload,
            UploadNeeded = remote is null || !SyncPayload.SameContent(upload, remote),
            Bookmarks = bookmarks,
            RemovedBookmarks = removed,
            BookmarksChanged = bookmarksChanged,
            History = history,
            HistoryClearedUtc = cleared,
            HistoryChanged = historyChanged,
            Settings = settings,
            SettingsUpdatedUtc = settingsUpdated,
        };
    }

    private static (List<Bookmark>, List<RemovedBookmark>) MergeBookmarks(SyncLocal local, SyncPayload? remote, DateTime nowUtc)
    {
        var cutoff = nowUtc - BrowserData.TombstoneLifetime;
        var tombs = new Dictionary<string, DateTime>();
        foreach (var r in local.RemovedBookmarks.Concat(remote?.RemovedBookmarks ?? []))
        {
            if (r.RemovedUtc < cutoff) continue;
            var url = BrowserData.Normalize(r.Url);
            if (!tombs.TryGetValue(url, out var t) || r.RemovedUtc > t) tombs[url] = r.RemovedUtc;
        }

        var added = new Dictionary<string, Bookmark>();
        var localOrder = new List<string>();
        var remoteOrder = new List<string>();
        void Add(Bookmark b, List<string> order)
        {
            var url = BrowserData.Normalize(b.Url);
            if (!BrowserData.IsRecordable(url)) return;
            if (!added.TryGetValue(url, out var have))
            {
                added[url] = b with { Url = url };
                order.Add(url);
            }
            else if (b.AddedUtc > have.AddedUtc) added[url] = b with { Url = url };
        }
        foreach (var b in local.Bookmarks) Add(b, localOrder);
        foreach (var b in remote?.Bookmarks ?? []) Add(b, remoteOrder);

        var bookmarks = new List<Bookmark>();
        foreach (var url in localOrder.Concat(remoteOrder.OrderBy(u => added[u].AddedUtc)))
        {
            var b = added[url];
            if (tombs.TryGetValue(url, out var removedUtc) && b.AddedUtc <= removedUtc) continue;
            bookmarks.Add(b);
            tombs.Remove(url);
        }
        var removed = tombs.Select(t => new RemovedBookmark(t.Key, t.Value))
            .OrderBy(r => r.RemovedUtc).ThenBy(r => r.Url, StringComparer.Ordinal).ToList();
        return (bookmarks, removed);
    }

    private static (List<HistoryEntry>, DateTime?) MergeHistory(SyncLocal local, SyncPayload? remote)
    {
        DateTime? cleared = local.HistoryClearedUtc;
        if (remote?.HistoryClearedUtc is { } rc && (cleared is null || rc > cleared)) cleared = rc;

        var byUrl = new Dictionary<string, HistoryEntry>();
        var order = new List<HistoryEntry>();
        void Add(HistoryEntry h)
        {
            if (cleared is { } c && h.LastVisitUtc <= c) return;
            var url = BrowserData.Normalize(h.Url);
            if (!BrowserData.IsRecordable(url)) return;
            if (!byUrl.TryGetValue(url, out var e))
            {
                e = new HistoryEntry { Url = url, Title = h.Title, LastVisitUtc = h.LastVisitUtc, Visits = h.Visits };
                byUrl[url] = e;
                order.Add(e);
                return;
            }
            if (h.LastVisitUtc > e.LastVisitUtc)
            {
                if (!string.IsNullOrEmpty(h.Title)) e.Title = h.Title;
                e.LastVisitUtc = h.LastVisitUtc;
            }
            else if (string.IsNullOrEmpty(e.Title)) e.Title = h.Title;
            e.Visits = Math.Max(e.Visits, h.Visits);
        }
        foreach (var h in local.History) Add(h);
        foreach (var h in remote?.History ?? []) Add(h);

        var history = order.OrderByDescending(h => h.LastVisitUtc).Take(BrowserData.MaxHistory).ToList();
        return (history, cleared);
    }

    private static bool SameHistory(List<HistoryEntry> merged, IReadOnlyList<HistoryEntry> local)
    {
        if (merged.Count != local.Count) return false;
        var byUrl = new Dictionary<string, HistoryEntry>();
        foreach (var h in local) byUrl[h.Url] = h;
        return merged.All(m => byUrl.TryGetValue(m.Url, out var l)
                               && l.Title == m.Title && l.LastVisitUtc == m.LastVisitUtc && l.Visits == m.Visits);
    }
}
