using System.IO;
using System.Text.Json.Nodes;
using Navegador.Core;

namespace Navegador.Mcp;

/// <summary>Una IA de esta PC que puede usar el servidor MCP de Astro.</summary>
/// <param name="Id">claude-desktop, claude-code, cursor u omp.</param>
/// <param name="ConfigPath">Archivo de configuración donde va la entrada "astro" (puede no existir todavía).</param>
/// <param name="Detected">La IA parece instalada (existe su carpeta o su archivo).</param>
/// <param name="Registered">Su configuración ya tiene "astro" apuntando a este navegador-mcp.exe.</param>
public sealed record McpClient(string Id, string Name, string ConfigPath, bool Detected, bool Registered);

/// <summary>
/// Conecta el servidor MCP de Astro (mcp\navegador-mcp.exe, junto a Navegador.exe) con las IAs de la PC: agrega o quita
/// la entrada <c>mcpServers.astro</c> en el archivo de configuración de cada una (ver <see cref="McpConfig"/>). Antes de
/// escribir se deja una copia <c>.bak</c> y la escritura es atómica (archivo temporal y reemplazo): un corte a mitad de
/// camino nunca deja rota la configuración de la IA. La IA toma el cambio al reiniciarse.
/// </summary>
public static class McpRegistration
{
    /// <summary>Nombre de la entrada en mcpServers.</summary>
    public const string ServerName = "astro";

    /// <summary>mcp\navegador-mcp.exe junto a Navegador.exe, o null si no está (p. ej. una compilación sin él).</summary>
    public static string? ServerExePath
    {
        get
        {
            var path = Path.Combine(AppContext.BaseDirectory, "mcp", "navegador-mcp.exe");
            return File.Exists(path) ? path : null;
        }
    }

    /// <param name="StdioType">omp exige "type": "stdio" en la entrada; los demás aceptan command/args solos.</param>
    private sealed record Known(string Id, string Name, string ConfigPath, bool StdioType, Func<bool> IsInstalled);

    private static IEnumerable<Known> KnownClients()
    {
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var claudeDesktop = Path.Combine(roaming, "Claude");
        var claudeCode = Path.Combine(home, ".claude.json");
        var cursor = Path.Combine(home, ".cursor");
        var omp = Path.Combine(home, ".omp", "agent");
        return
        [
            new("claude-desktop", "Claude Desktop", Path.Combine(claudeDesktop, "claude_desktop_config.json"), false,
                () => Directory.Exists(claudeDesktop)),
            new("claude-code", "Claude Code", claudeCode, false,
                () => File.Exists(claudeCode) || Directory.Exists(Path.Combine(home, ".claude"))),
            new("cursor", "Cursor", Path.Combine(cursor, "mcp.json"), false, () => Directory.Exists(cursor)),
            new("omp", "omp", Path.Combine(omp, "mcp.json"), true, () => Directory.Exists(omp)),
        ];
    }

    public static IReadOnlyList<McpClient> Detect()
    {
        var exe = ServerExePath;
        return KnownClients()
            .Select(k => new McpClient(k.Id, k.Name, k.ConfigPath, k.IsInstalled(), exe is not null && IsRegistered(k.ConfigPath, exe)))
            .ToList();
    }

    /// <summary>Agrega o actualiza mcpServers["astro"] conservando el resto del archivo.</summary>
    /// <exception cref="InvalidOperationException">No está navegador-mcp.exe o la IA es desconocida.</exception>
    /// <exception cref="InvalidDataException">El archivo de la IA no es JSON válido: no se toca.</exception>
    /// <exception cref="IOException">No se pudo leer o escribir el archivo.</exception>
    /// <exception cref="UnauthorizedAccessException">Sin permiso sobre el archivo.</exception>
    public static void Register(McpClient c)
    {
        var exe = ServerExePath ?? throw new InvalidOperationException("Falta mcp\\navegador-mcp.exe junto a Astro: reinstalá Astro.");
        var known = Find(c);
        var root = Read(known.ConfigPath);
        try { McpConfig.SetServer(root, ServerName, exe, known.StdioType); }
        catch (InvalidDataException ex) { throw new InvalidDataException($"{known.ConfigPath}: {ex.Message}; no se toca.", ex); }
        Write(known.ConfigPath, root);
    }

    /// <summary>Quita mcpServers["astro"]; si no estaba, no escribe nada.</summary>
    /// <exception cref="InvalidDataException">El archivo de la IA no es JSON válido: no se toca.</exception>
    /// <exception cref="IOException">No se pudo leer o escribir el archivo.</exception>
    /// <exception cref="UnauthorizedAccessException">Sin permiso sobre el archivo.</exception>
    public static void Unregister(McpClient c)
    {
        var known = Find(c);
        if (!File.Exists(known.ConfigPath)) return;
        var root = Read(known.ConfigPath);
        if (McpConfig.RemoveServer(root, ServerName)) Write(known.ConfigPath, root);
    }

    private static Known Find(McpClient c) =>
        KnownClients().FirstOrDefault(k => k.Id == c.Id) ?? throw new InvalidOperationException($"IA desconocida: {c.Id}");

    private static bool IsRegistered(string configPath, string exe)
    {
        try { return File.Exists(configPath) && McpConfig.HasServer(Read(configPath), ServerName, exe); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidDataException) { return false; }
    }

    private static JsonObject Read(string path)
    {
        if (!File.Exists(path)) return new JsonObject();
        try { return McpConfig.Parse(File.ReadAllText(path)); }
        catch (InvalidDataException ex) { throw new InvalidDataException($"{path}: {ex.Message}; no se toca.", ex); }
    }

    /// <summary>Copia .bak de lo que había y reemplazo atómico: nunca queda un archivo a medio escribir.</summary>
    private static void Write(string path, JsonObject root)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        if (File.Exists(path)) File.Copy(path, path + ".bak", overwrite: true);
        var tmp = path + ".astro-tmp";
        File.WriteAllText(tmp, McpConfig.Serialize(root));
        File.Move(tmp, path, overwrite: true);
    }
}
