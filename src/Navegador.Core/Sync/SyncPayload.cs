using System.Globalization;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace Navegador.Core.Sync;

/// <summary>
/// Lo que va cifrado en la cuenta (JSON UTF-8 camelCase, en este orden; el port a Rust lo lee y escribe igual):
/// favoritos con sus lápidas, historial, ajustes sincronizables (objeto con los nombres de settings.json) y fechas
/// ISO 8601 UTC con "Z". <see cref="HistoryClearedUtc"/> es el último "Borrar datos de navegación" de cualquier PC.
/// </summary>
public sealed class SyncPayload
{
    public DateTime UpdatedUtc { get; set; }
    public string Device { get; set; } = "";
    public List<Bookmark> Bookmarks { get; set; } = [];
    public List<RemovedBookmark> RemovedBookmarks { get; set; } = [];
    public List<HistoryEntry> History { get; set; } = [];
    public JsonObject? Settings { get; set; }
    public DateTime? SettingsUpdatedUtc { get; set; }
    public DateTime? HistoryClearedUtc { get; set; }

    /// <summary>Sin indentar, nulos explícitos y sin escapar '+' ni letras con tilde (igual que el port a Rust).</summary>
    public static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
        DefaultIgnoreCondition = JsonIgnoreCondition.Never,
        Converters = { new UtcDateConverter() },
    };

    public byte[] ToUtf8() => JsonSerializer.SerializeToUtf8Bytes(this, Json);

    /// <summary>Lee el texto descifrado. Descarta entradas sin dirección o que no sean http/https y normaliza las URLs.</summary>
    public static SyncPayload FromUtf8(byte[] utf8)
    {
        SyncPayload p;
        try { p = JsonSerializer.Deserialize<SyncPayload>(utf8, Json) ?? throw new FormatException("Los datos de la cuenta están vacíos."); }
        catch (JsonException ex) { throw new FormatException("Los datos de la cuenta están dañados.", ex); }
        p.Device ??= "";
        p.Bookmarks = (p.Bookmarks ?? []).Where(b => b?.Url is not null).Select(b => b with { Url = BrowserData.Normalize(b.Url), Title = b.Title ?? "" })
            .Where(b => BrowserData.IsRecordable(b.Url)).ToList();
        p.RemovedBookmarks = (p.RemovedBookmarks ?? []).Where(r => r?.Url is not null).Select(r => r with { Url = BrowserData.Normalize(r.Url) })
            .ToList();
        p.History = (p.History ?? []).Where(h => h?.Url is not null).Select(h => new HistoryEntry
        {
            Url = BrowserData.Normalize(h.Url), Title = h.Title ?? "", LastVisitUtc = h.LastVisitUtc, Visits = Math.Max(0, h.Visits),
        }).Where(h => BrowserData.IsRecordable(h.Url)).ToList();
        if (p.Settings is null) p.SettingsUpdatedUtc = null;
        return p;
    }

    /// <summary>
    /// Mismo contenido, sin mirar quién ni cuándo lo subió ni el orden de las listas (cada PC conserva su orden de
    /// favoritos: si no, dos PCs con distinto orden se pisarían en cada sincronización).
    /// </summary>
    public static bool SameContent(SyncPayload a, SyncPayload b) =>
        a.Bookmarks.ToHashSet().SetEquals(b.Bookmarks)
        && a.RemovedBookmarks.ToHashSet().SetEquals(b.RemovedBookmarks)
        && a.History.Select(Key).ToHashSet().SetEquals(b.History.Select(Key))
        && JsonNode.DeepEquals(a.Settings, b.Settings)
        && a.SettingsUpdatedUtc == b.SettingsUpdatedUtc
        && a.HistoryClearedUtc == b.HistoryClearedUtc;

    private static (string, string, DateTime, int) Key(HistoryEntry h) => (h.Url, h.Title, h.LastVisitUtc, h.Visits);

    /// <summary>
    /// Fechas: "2026-11-29T12:00:00Z", con fracción de hasta 7 dígitos sólo si hace falta ("…:00.5Z"). Lee cualquier
    /// ISO 8601; sin zona se toma como UTC. Las fechas sin tipo (favoritos viejos) se escriben como UTC tal cual.
    /// </summary>
    public sealed class UtcDateConverter : JsonConverter<DateTime>
    {
        public const string Format = "yyyy-MM-dd'T'HH:mm:ss.FFFFFFF'Z'";

        public static string ToText(DateTime value) =>
            (value.Kind == DateTimeKind.Local ? value.ToUniversalTime() : value).ToString(Format, CultureInfo.InvariantCulture);

        public override DateTime Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
        {
            var s = reader.GetString();
            if (s is null || !DateTime.TryParse(s, CultureInfo.InvariantCulture,
                    DateTimeStyles.AdjustToUniversal | DateTimeStyles.AssumeUniversal, out var d))
                throw new JsonException("Fecha inválida.");
            return d;
        }

        public override void Write(Utf8JsonWriter writer, DateTime value, JsonSerializerOptions options) =>
            writer.WriteStringValue(ToText(value));
    }
}
