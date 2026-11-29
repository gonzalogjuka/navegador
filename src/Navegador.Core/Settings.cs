using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Navegador.Core;

/// <summary>Ajustes del usuario en settings.json. Valores ausentes o inválidos toman el valor por defecto.</summary>
public sealed class Settings
{
    public int RamBudgetMb { get; set; } = 1024;
    public int SuspendAfterSeconds { get; set; } = 60;
    public int DiscardAfterMinutes { get; set; } = 15;
    public int FocusLostSeconds { get; set; } = 10;
    /// <summary>
    /// El tope de RAM descarta al final (sólo si no queda otra, de a una) las BudgetKeepRecentTabs pestañas de fondo
    /// usadas más recientemente si las usaste en los últimos BudgetKeepRecentMinutes: la pestaña a la que volvés es la
    /// que más cuesta recargar.
    /// </summary>
    public int BudgetKeepRecentTabs { get; set; } = 2;
    public int BudgetKeepRecentMinutes { get; set; } = 3;
    public bool BlockingEnabled { get; set; } = true;
    public string SearchUrl { get; set; } = "https://www.google.com/search?q=";
    /// <summary>Sitios (host de la pestaña) donde no se bloquea nada.</summary>
    public List<string> AllowSites { get; set; } = [];
    /// <summary>Argumentos de Chromium para WebView2. Se aplican al reiniciar.</summary>
    public string BrowserArguments { get; set; } = "--process-per-site";
    /// <summary>Reintenta http:// como https:// y vuelve a http sólo si el sitio no tiene HTTPS.</summary>
    public bool HttpsFirst { get; set; } = true;
    /// <summary>Rechaza los pedidos de notificaciones de los sitios sin preguntar.</summary>
    public bool BlockNotifications { get; set; } = true;
    /// <summary>API local para apps de la PC (traductor, LLMs): WebSocket en localhost, cada app con permiso.</summary>
    public bool ApiEnabled { get; set; } = true;
    public int ApiPort { get; set; } = 47800;
    /// <summary>
    /// Motor de repuesto: una vista ya creada y sin página para que Ctrl+T y las pestañas que despiertan salgan al
    /// instante (~45 ms contra ~300). Cuesta la memoria de una vista vacía; apagado, cada pestaña crea la suya.
    /// </summary>
    public bool PrewarmTab { get; set; } = true;
    /// <summary>
    /// Extensión "Traductor de reuniones" (micrófono virtual + traductor). Apagada, ninguna pestaña entra en modo reunión:
    /// ni sola en los sitios de reuniones, ni desde el panel de extensiones, ni por la API local.
    /// </summary>
    public bool TraductorReuniones { get; set; } = true;
    /// <summary>Modo reunión automático en Meet, Teams web, Zoom web, Whereby y Jitsi (fase 7.2).</summary>
    public bool AutoMeeting { get; set; } = true;
    /// <summary>
    /// Traductor incorporado (español → inglés) en el modo reunión. Apagado, la reunión lleva tu voz original, salvo que
    /// conectes una app de traducción por la API local.
    /// </summary>
    public bool VozEnabled { get; set; } = true;
    /// <summary>
    /// Voz inglesa neuronal (suena a una persona; ~190 MB más de memoria durante la reunión y 60 MB de descarga la
    /// primera vez). Apagada, o si no se puede cargar, se usa la voz de Windows (robótica, casi sin memoria).
    /// </summary>
    public bool VozNatural { get; set; } = true;
    /// <summary>
    /// El traductor anota los nombres propios y siglas que usás (sólo los términos, nunca frases; en voz-aprendido.json)
    /// para escribirlos y decirlos bien la próxima vez. Las ventanas privadas nunca se aprenden.
    /// </summary>
    public bool VozAprende { get; set; } = true;
    /// <summary>
    /// Intérprete: un modelo de lenguaje chico, local y sólo con el procesador, dice en inglés lo que querés decir (por el
    /// sentido y con el contexto de la charla) en vez de la traducción directa de Whisper. Cuesta ~1,1 GB de memoria
    /// durante la reunión, ~0,7 s más por frase y 940 MB de descarga la primera vez. Es la única función de Astro que
    /// usa un modelo de lenguaje (decisión de Gonzalo, 26/11); apagado, todo sigue como antes.
    /// </summary>
    public bool VozInterprete { get; set; } = true;
    /// <summary>
    /// El traductor también escucha lo que dicen los demás en la reunión (en la PC, no sale de ahí): es el contexto del
    /// intérprete, de ahí aprende los términos de la charla y salen las expresiones que se anotan.
    /// </summary>
    public bool VozEscucha { get; set; } = true;
    /// <summary>
    /// Al terminar cada reunión se anotan en voz-reuniones\ las expresiones en inglés que usaron los demás y cómo se
    /// dijeron tus modismos (sólo expresiones sueltas, nunca la conversación; nunca en ventanas privadas).
    /// </summary>
    public bool VozExpresiones { get; set; } = true;
    /// <summary>Sincronización con la cuenta (sync.json): qué se lleva esta PC. Lo apagado acá no se sube ni se baja,
    /// pero lo que haya en la cuenta queda.</summary>
    public bool SyncBookmarks { get; set; } = true;
    public bool SyncHistory { get; set; } = true;
    public bool SyncSettings { get; set; } = true;
    /// <summary>
    /// Cuándo cambió por última vez algún ajuste de los que se sincronizan (lo estampa <see cref="Save(string)"/>).
    /// Null en una PC nueva: ahí ganan los ajustes de la cuenta.
    /// </summary>
    public DateTime? UpdatedUtc { get; set; }

    /// <summary>Se guardó un cambio hecho en esta PC (no los que trae la sincronización).</summary>
    public event Action? Saved;

    private static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    /// <summary>Ajustes propios de cada PC: no viajan con la cuenta.</summary>
    public static readonly IReadOnlySet<string> MachineOnly = new HashSet<string>
    {
        nameof(RamBudgetMb), nameof(ApiEnabled), nameof(ApiPort), nameof(BrowserArguments), nameof(UpdatedUtc),
        nameof(SyncBookmarks), nameof(SyncHistory), nameof(SyncSettings),
    };

    private static readonly PropertyInfo[] Values = typeof(Settings)
        .GetProperties(BindingFlags.Public | BindingFlags.Instance).Where(p => p.CanRead && p.CanWrite).ToArray();
    private static readonly PropertyInfo[] Synced = Values.Where(p => !MachineOnly.Contains(p.Name)).ToArray();

    /// <summary>Los ajustes sincronizables tal como se guardaron o cargaron por última vez (para saber si cambiaron).</summary>
    private string? _savedSyncJson;

    public bool IsAllowed(string? host) =>
        !string.IsNullOrEmpty(host) && AllowSites.Contains(host, StringComparer.OrdinalIgnoreCase);

    /// <summary>Alterna el permiso del sitio. Devuelve true si quedó permitido.</summary>
    public bool ToggleAllowed(string host)
    {
        if (AllowSites.RemoveAll(h => h.Equals(host, StringComparison.OrdinalIgnoreCase)) > 0) return false;
        AllowSites.Add(host.ToLowerInvariant());
        return true;
    }

    /// <summary>Vuelve todos los ajustes a los de fábrica (no toca <see cref="UpdatedUtc"/>: lo estampa el próximo Save).</summary>
    public void ResetToDefaults()
    {
        var d = new Settings();
        foreach (var p in Values)
            if (p.Name != nameof(UpdatedUtc)) p.SetValue(this, p.GetValue(d));
    }

    /// <summary>Los ajustes que viajan con la cuenta (todos menos <see cref="MachineOnly"/>), con los nombres de settings.json.</summary>
    public JsonObject ToSyncJson()
    {
        var o = new JsonObject();
        foreach (var p in Synced) o[p.Name] = JsonSerializer.SerializeToNode(p.GetValue(this), p.PropertyType);
        return o;
    }

    /// <summary>
    /// Aplica ajustes que vinieron de la cuenta con su fecha. Las claves de esta PC, las desconocidas (de otra versión)
    /// y los valores inválidos se ignoran; lo que falta queda como está.
    /// </summary>
    public void ApplySyncJson(JsonObject settings, DateTime? updatedUtc)
    {
        foreach (var p in Synced)
        {
            if (settings[p.Name] is not { } node) continue;
            try
            {
                if (node.Deserialize(p.PropertyType) is { } value) p.SetValue(this, value);
            }
            catch (Exception ex) when (ex is JsonException or InvalidOperationException or NotSupportedException) { }
        }
        Sanitize();
        UpdatedUtc = updatedUtc;
        _savedSyncJson = ToSyncJson().ToJsonString();
    }

    /// <summary>
    /// Guarda un cambio hecho en esta PC: si cambió algún ajuste sincronizable, estampa <see cref="UpdatedUtc"/>; avisa
    /// <see cref="Saved"/> (la sincronización se entera).
    /// </summary>
    public void Save(string path)
    {
        var synced = ToSyncJson().ToJsonString();
        if (synced != _savedSyncJson) UpdatedUtc = DateTime.UtcNow;
        _savedSyncJson = synced;
        Write(path);
        Saved?.Invoke();
    }

    /// <summary>Guarda lo que dejó la sincronización: no estampa la fecha ni avisa <see cref="Saved"/>.</summary>
    public void SaveFromSync(string path) => Write(path);

    private void Write(string path)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, JsonSerializer.Serialize(this, Json));
    }

    public static Settings LoadOrCreate(string path)
    {
        Settings s;
        try
        {
            s = File.Exists(path) ? JsonSerializer.Deserialize<Settings>(File.ReadAllText(path)) ?? new() : new();
        }
        catch (JsonException)
        {
            s = new();
        }
        s.Sanitize();
        s._savedSyncJson = s.ToSyncJson().ToJsonString();
        if (!File.Exists(path)) s.Write(path); // PC nueva: sin fecha, así ganan los ajustes de la cuenta
        else if (s.UpdatedUtc is null && s._savedSyncJson != new Settings().ToSyncJson().ToJsonString())
        {
            // settings.json de antes de la 0.10 (sin fecha) con cambios: cuentan desde la última vez que se escribió.
            try { s.UpdatedUtc = File.GetLastWriteTimeUtc(path); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
        }
        return s;
    }

    private void Sanitize()
    {
        var d = new Settings();
        if (RamBudgetMb < 128) RamBudgetMb = d.RamBudgetMb;
        if (SuspendAfterSeconds < 1) SuspendAfterSeconds = d.SuspendAfterSeconds;
        if (DiscardAfterMinutes < 1) DiscardAfterMinutes = d.DiscardAfterMinutes;
        if (FocusLostSeconds < 0) FocusLostSeconds = d.FocusLostSeconds;
        if (BudgetKeepRecentMinutes < 0) BudgetKeepRecentMinutes = d.BudgetKeepRecentMinutes;
        if (BudgetKeepRecentTabs < 0) BudgetKeepRecentTabs = d.BudgetKeepRecentTabs;
        if (string.IsNullOrWhiteSpace(SearchUrl)) SearchUrl = d.SearchUrl;
        if (ApiPort is < 1024 or > 65535) ApiPort = d.ApiPort;
        BrowserArguments ??= "";
        AllowSites ??= [];
    }
}
