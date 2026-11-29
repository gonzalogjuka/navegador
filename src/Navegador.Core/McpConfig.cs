using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Navegador.Core;

/// <summary>
/// Entrada de Astro en el archivo de configuración MCP de una IA (Claude Desktop, Claude Code, Cursor, omp): todas usan un
/// objeto raíz con <c>mcpServers</c>. Sólo se toca la entrada pedida: el resto del JSON queda igual. La lectura y escritura
/// del archivo las hace Navegador.Mcp.McpRegistration.
/// </summary>
public static class McpConfig
{
    private static readonly JsonDocumentOptions ReadOptions = new() { CommentHandling = JsonCommentHandling.Skip, AllowTrailingCommas = true };
    // Sin escapar acentos ni símbolos: el archivo de la IA queda como lo escribiría ella.
    private static readonly JsonSerializerOptions WriteOptions = new() { WriteIndented = true, Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    /// <summary>Objeto raíz del archivo; uno vacío si no hay texto.</summary>
    /// <exception cref="InvalidDataException">No es JSON válido o la raíz no es un objeto: el archivo no se toca.</exception>
    public static JsonObject Parse(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return new JsonObject();
        JsonNode? node;
        try { node = JsonNode.Parse(text, documentOptions: ReadOptions); }
        catch (JsonException ex) { throw new InvalidDataException($"no es JSON válido ({ex.Message})", ex); }
        return node as JsonObject ?? throw new InvalidDataException("la raíz no es un objeto JSON");
    }

    public static string Serialize(JsonObject root) => root.ToJsonString(WriteOptions) + Environment.NewLine;

    /// <summary>Si mcpServers[name] lanza exactamente ese programa (rutas sin distinguir mayúsculas).</summary>
    public static bool HasServer(JsonObject root, string name, string command) =>
        root["mcpServers"] is JsonObject servers && servers[name] is JsonObject entry
        && entry["command"] is JsonValue v && v.TryGetValue<string>(out var current) && SamePath(current, command);

    /// <summary>
    /// Agrega o reemplaza mcpServers[name] = {"command": …, "args": []}. <paramref name="stdioType"/> agrega
    /// "type": "stdio" (omp lo exige) y saca el nombre de "disabledServers" si estaba apagado ahí.
    /// </summary>
    /// <exception cref="InvalidDataException">"mcpServers" existe pero no es un objeto.</exception>
    public static void SetServer(JsonObject root, string name, string command, bool stdioType)
    {
        if (root["mcpServers"] is not JsonObject servers)
        {
            if (root["mcpServers"] is not null) throw new InvalidDataException("\"mcpServers\" no es un objeto");
            root["mcpServers"] = servers = new JsonObject();
        }
        var entry = new JsonObject();
        if (stdioType) entry["type"] = "stdio";
        entry["command"] = command;
        entry["args"] = new JsonArray();
        servers[name] = entry;
        if (stdioType && root["disabledServers"] is JsonArray disabled)
        {
            foreach (var d in disabled.Where(d => d is JsonValue dv && dv.TryGetValue<string>(out var s) && s == name).ToList())
                disabled.Remove(d);
        }
    }

    /// <summary>Quita mcpServers[name]. Devuelve si estaba.</summary>
    public static bool RemoveServer(JsonObject root, string name) =>
        root["mcpServers"] is JsonObject servers && servers.Remove(name);

    private static bool SamePath(string a, string b)
    {
        try { return string.Equals(Path.GetFullPath(a), Path.GetFullPath(b), StringComparison.OrdinalIgnoreCase); }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException) { return false; }
    }
}
