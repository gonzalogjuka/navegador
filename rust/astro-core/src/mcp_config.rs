//! Entrada de Astro en el archivo de configuración MCP de una IA (Claude Desktop, Claude Code, Cursor, omp): todas usan
//! un objeto raíz con `mcpServers`. Sólo se toca la entrada pedida: el resto del JSON queda igual.
//!
//! Incluye también lo que en C# hace `Navegador.Mcp.McpRegistration`: las rutas de cada IA, la detección y el registro
//! con copia `.bak` y reemplazo atómico.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::net_json;

/// Objeto JSON con el orden de las claves conservado (como `JsonObject` de C#).
pub type JsonObject = Map<String, Value>;

/// El archivo no es JSON válido, la raíz no es un objeto o `mcpServers` no es un objeto (`InvalidDataException` de C#).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidData(pub String);

impl fmt::Display for InvalidData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidData {}

/// Objeto raíz del archivo; uno vacío si no hay texto. Acepta comentarios (`//`, `/* */`) y comas finales, como
/// `JsonCommentHandling.Skip` + `AllowTrailingCommas` de C#. Si no es JSON válido el archivo no se toca.
pub fn parse(text: &str) -> Result<JsonObject, InvalidData> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(JsonObject::new());
    }
    let invalid = |m: String| InvalidData(format!("no es JSON válido ({m})"));
    let clean = strip_trailing_commas(&strip_comments(text).map_err(|m| invalid(m.to_owned()))?);
    match serde_json::from_str::<Value>(&clean) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err(InvalidData("la raíz no es un objeto JSON".to_owned())),
        Err(e) => Err(invalid(e.to_string())),
    }
}

/// El texto como lo escribe C#: indentado, sin escapar acentos ni símbolos y con el salto de línea del sistema al final.
pub fn serialize(root: &JsonObject) -> String {
    let mut s = net_json::to_string(&Value::Object(root.clone()), true, net_json::Escaping::Relaxed);
    s.push_str(net_json::NEWLINE);
    s
}

/// Si `mcpServers[name]` lanza exactamente ese programa (rutas sin distinguir mayúsculas).
pub fn has_server(root: &JsonObject, name: &str, command: &str) -> bool {
    root.get("mcpServers")
        .and_then(Value::as_object)
        .and_then(|s| s.get(name))
        .and_then(Value::as_object)
        .and_then(|e| e.get("command"))
        .and_then(Value::as_str)
        .is_some_and(|current| same_path(current, command))
}

/// Agrega o reemplaza `mcpServers[name] = {"command": …, "args": []}`. `stdio_type` agrega `"type": "stdio"` (omp lo
/// exige) y saca el nombre de `disabledServers` si estaba apagado ahí. Error si `mcpServers` existe y no es un objeto.
pub fn set_server(root: &mut JsonObject, name: &str, command: &str, stdio_type: bool) -> Result<(), InvalidData> {
    let servers = match root.get("mcpServers") {
        Some(Value::Object(_)) => root.get_mut("mcpServers").and_then(Value::as_object_mut),
        // "mcpServers": null cuenta como que no está, igual que en C#.
        Some(Value::Null) | None => {
            root.insert("mcpServers".to_owned(), Value::Object(JsonObject::new()));
            root.get_mut("mcpServers").and_then(Value::as_object_mut)
        }
        Some(_) => None,
    }
    .ok_or_else(|| InvalidData("\"mcpServers\" no es un objeto".to_owned()))?;
    let mut entry = JsonObject::new();
    if stdio_type {
        entry.insert("type".to_owned(), Value::from("stdio"));
    }
    entry.insert("command".to_owned(), Value::from(command));
    entry.insert("args".to_owned(), Value::Array(Vec::new()));
    servers.insert(name.to_owned(), Value::Object(entry));
    if stdio_type && let Some(Value::Array(disabled)) = root.get_mut("disabledServers") {
        disabled.retain(|d| d.as_str() != Some(name));
    }
    Ok(())
}

/// Quita `mcpServers[name]`. Devuelve si estaba. El resto de las entradas queda en el mismo orden.
pub fn remove_server(root: &mut JsonObject, name: &str) -> bool {
    root.get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .is_some_and(|s| s.shift_remove(name).is_some())
}

/// `Path.GetFullPath` de las dos rutas, comparadas sin distinguir mayúsculas. Una ruta inválida no es igual a nada.
fn same_path(a: &str, b: &str) -> bool {
    match (std::path::absolute(a), std::path::absolute(b)) {
        (Ok(a), Ok(b)) => a.to_string_lossy().to_uppercase() == b.to_string_lossy().to_uppercase(),
        _ => false,
    }
}

/// Saca los comentarios fuera de las cadenas (los cambia por un espacio).
fn strip_comments(text: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            in_string = c != '"';
            i += 1;
            continue;
        }
        match (c, chars.get(i + 1)) {
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' && chars[i] != '\r' {
                    i += 1;
                }
                out.push(' ');
            }
            ('/', Some('*')) => {
                i += 2;
                loop {
                    if i + 1 >= chars.len() {
                        return Err("comentario sin cerrar");
                    }
                    if chars[i] == '*' && chars[i + 1] == '/' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                out.push(' ');
            }
            _ => {
                in_string = c == '"';
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// Saca la coma que queda antes de `}` o `]` (una sola, después de un valor: `[,]` o `[1,,]` siguen siendo errores).
fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut last = None; // último carácter significativo escrito fuera de blancos
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if in_string {
            out.push(c);
            if c == '\\' && i < chars.len() {
                out.push(chars[i]);
                i += 1;
            } else if c == '"' {
                in_string = false;
                last = Some('"');
            }
            continue;
        }
        if c == ',' {
            let next = chars[i..].iter().find(|n| !matches!(n, ' ' | '\t' | '\n' | '\r'));
            let after_value = !matches!(last, None | Some('{' | '[' | ','));
            if matches!(next, Some('}' | ']')) && after_value {
                continue;
            }
        }
        in_string = c == '"';
        if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            last = Some(c);
        }
        out.push(c);
    }
    out
}

/// Nombre de la entrada en `mcpServers`.
pub const SERVER_NAME: &str = "astro";

/// Una IA de esta PC que puede usar el servidor MCP de Astro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpClient {
    /// claude-desktop, claude-code, cursor u omp.
    pub id: &'static str,
    pub name: &'static str,
    /// Archivo de configuración donde va la entrada "astro" (puede no existir todavía).
    pub config_path: PathBuf,
    /// La IA parece instalada (existe su carpeta o su archivo).
    pub detected: bool,
    /// Su configuración ya tiene "astro" apuntando a este navegador-mcp.exe.
    pub registered: bool,
}

/// Carpetas de la persona de donde salen las rutas de cada IA: `%APPDATA%` y `%USERPROFILE%` en Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientDirs {
    /// `Environment.SpecialFolder.ApplicationData`.
    pub roaming: PathBuf,
    /// `Environment.SpecialFolder.UserProfile`.
    pub home: PathBuf,
}

impl ClientDirs {
    /// Las carpetas reales de la persona (en otros sistemas, `$XDG_CONFIG_HOME` o `~/.config` y `$HOME`, como .NET).
    pub fn from_env() -> Option<Self> {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        if cfg!(windows) {
            Some(Self { roaming: var("APPDATA")?, home: var("USERPROFILE")? })
        } else {
            let home = var("HOME")?;
            Some(Self { roaming: var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")), home })
        }
    }
}

/// `mcp\navegador-mcp.exe` junto al ejecutable de Astro, o `None` si no está.
pub fn server_exe_path(base_dir: &Path) -> Option<PathBuf> {
    let path = base_dir.join("mcp").join("navegador-mcp.exe");
    path.is_file().then_some(path)
}

/// Error al registrar o quitar Astro de una IA.
#[derive(Debug)]
pub enum McpError {
    /// La IA es desconocida (`InvalidOperationException` de C#).
    UnknownClient(String),
    /// El archivo de la IA no es JSON válido: no se toca.
    InvalidData(InvalidData),
    /// No se pudo leer o escribir el archivo (incluye falta de permiso).
    Io(io::Error),
}

impl fmt::Display for McpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownClient(id) => write!(f, "IA desconocida: {id}"),
            Self::InvalidData(e) => e.fmt(f),
            Self::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for McpError {}

impl From<io::Error> for McpError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

struct Known {
    id: &'static str,
    name: &'static str,
    config_path: PathBuf,
    /// omp exige "type": "stdio" en la entrada; los demás aceptan command/args solos.
    stdio_type: bool,
    installed: bool,
}

fn known_clients(dirs: &ClientDirs) -> Vec<Known> {
    let claude_desktop = dirs.roaming.join("Claude");
    let claude_code = dirs.home.join(".claude.json");
    let cursor = dirs.home.join(".cursor");
    let omp = dirs.home.join(".omp").join("agent");
    vec![
        Known {
            id: "claude-desktop",
            name: "Claude Desktop",
            config_path: claude_desktop.join("claude_desktop_config.json"),
            stdio_type: false,
            installed: claude_desktop.is_dir(),
        },
        Known {
            id: "claude-code",
            name: "Claude Code",
            installed: claude_code.is_file() || dirs.home.join(".claude").is_dir(),
            config_path: claude_code,
            stdio_type: false,
        },
        Known {
            id: "cursor",
            name: "Cursor",
            config_path: cursor.join("mcp.json"),
            stdio_type: false,
            installed: cursor.is_dir(),
        },
        Known { id: "omp", name: "omp", config_path: omp.join("mcp.json"), stdio_type: true, installed: omp.is_dir() },
    ]
}

/// Las IAs conocidas, si parecen instaladas y si ya tienen a Astro apuntando a `server_exe`.
pub fn detect(dirs: &ClientDirs, server_exe: Option<&Path>) -> Vec<McpClient> {
    known_clients(dirs)
        .into_iter()
        .map(|k| McpClient {
            registered: server_exe.is_some_and(|exe| is_registered(&k.config_path, exe)),
            id: k.id,
            name: k.name,
            config_path: k.config_path,
            detected: k.installed,
        })
        .collect()
}

/// Agrega o actualiza `mcpServers["astro"]` conservando el resto del archivo.
pub fn register(dirs: &ClientDirs, client_id: &str, server_exe: &Path) -> Result<(), McpError> {
    let known = find(dirs, client_id)?;
    let mut root = read(&known.config_path)?;
    set_server(&mut root, SERVER_NAME, &server_exe.to_string_lossy(), known.stdio_type).map_err(|e| {
        McpError::InvalidData(InvalidData(format!("{}: {}; no se toca.", known.config_path.display(), e.0)))
    })?;
    write(&known.config_path, &root)
}

/// Quita `mcpServers["astro"]`; si no estaba (o no hay archivo), no escribe nada.
pub fn unregister(dirs: &ClientDirs, client_id: &str) -> Result<(), McpError> {
    let known = find(dirs, client_id)?;
    if !known.config_path.is_file() {
        return Ok(());
    }
    let mut root = read(&known.config_path)?;
    if remove_server(&mut root, SERVER_NAME) {
        write(&known.config_path, &root)?;
    }
    Ok(())
}

fn find(dirs: &ClientDirs, id: &str) -> Result<Known, McpError> {
    known_clients(dirs).into_iter().find(|k| k.id == id).ok_or_else(|| McpError::UnknownClient(id.to_owned()))
}

fn is_registered(config_path: &Path, exe: &Path) -> bool {
    config_path.is_file() && read(config_path).is_ok_and(|root| has_server(&root, SERVER_NAME, &exe.to_string_lossy()))
}

fn read(path: &Path) -> Result<JsonObject, McpError> {
    if !path.is_file() {
        return Ok(JsonObject::new());
    }
    let bytes = fs::read(path)?;
    parse(&String::from_utf8_lossy(&bytes))
        .map_err(|e| McpError::InvalidData(InvalidData(format!("{}: {}; no se toca.", path.display(), e.0))))
}

/// Copia `.bak` de lo que había y reemplazo atómico: nunca queda un archivo a medio escribir.
fn write(path: &Path, root: &JsonObject) -> Result<(), McpError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if path.is_file() {
        fs::copy(path, with_suffix(path, ".bak"))?;
    }
    let tmp = with_suffix(path, ".astro-tmp");
    fs::write(&tmp, serialize(root))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Program Files\Astro\mcp\navegador-mcp.exe";

    fn get<'a>(v: &'a JsonObject, path: &[&str]) -> Option<&'a Value> {
        let (first, rest) = path.split_first()?;
        rest.iter().try_fold(v.get(*first)?, |cur, k| cur.get(k))
    }

    #[test]
    fn adds_astro_and_keeps_everything_else() {
        let mut root = parse(
            r#"
            {
              // comentario: se acepta al leer
              "theme": "oscuro, con ñ",
              "mcpServers": { "otro": { "command": "otro.exe", "args": ["-x"], "env": { "K": "v" } } },
            }
            "#,
        )
        .unwrap();
        set_server(&mut root, "astro", EXE, false).unwrap();
        let again = parse(&serialize(&root)).unwrap();
        assert_eq!(get(&again, &["theme"]).unwrap(), "oscuro, con ñ");
        assert_eq!(get(&again, &["mcpServers", "otro", "command"]).unwrap(), "otro.exe");
        assert_eq!(get(&again, &["mcpServers", "otro", "env", "K"]).unwrap(), "v");
        assert_eq!(get(&again, &["mcpServers", "astro", "command"]).unwrap(), EXE);
        assert!(get(&again, &["mcpServers", "astro", "args"]).unwrap().as_array().unwrap().is_empty());
        assert!(get(&again, &["mcpServers", "astro", "type"]).is_none());
        assert!(has_server(&again, "astro", &EXE.to_uppercase()));
        assert!(!has_server(&again, "astro", r"C:\otra\navegador-mcp.exe"));
        assert!(serialize(&root).contains('ñ')); // sin \u00F1
    }

    #[test]
    fn empty_file_gets_mcp_servers() {
        let mut root = parse("").unwrap();
        set_server(&mut root, "astro", EXE, false).unwrap();
        assert!(has_server(&root, "astro", EXE));
    }

    #[test]
    fn omp_entry_has_stdio_type_and_is_taken_out_of_disabled_servers() {
        let mut root = parse(r#"{"mcpServers":{},"disabledServers":["astro","design:slack"]}"#).unwrap();
        set_server(&mut root, "astro", EXE, true).unwrap();
        assert_eq!(get(&root, &["mcpServers", "astro", "type"]).unwrap(), "stdio");
        assert_eq!(root["disabledServers"], serde_json::json!(["design:slack"]));
    }

    #[test]
    fn remove_takes_out_only_astro() {
        let mut root = parse(r#"{"mcpServers":{"astro":{"command":"a.exe"},"otro":{"command":"b.exe"}}}"#).unwrap();
        assert!(remove_server(&mut root, "astro"));
        assert!(!remove_server(&mut root, "astro"));
        assert!(get(&root, &["mcpServers", "otro"]).is_some());
    }

    #[test]
    fn broken_files_are_rejected_instead_of_overwritten() {
        for text in ["{no es json", "[1, 2]", "{\"a\": [,]}", "{\"a\": [1,,]}", "{/* sin cerrar"] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn mcp_servers_that_is_not_an_object_is_rejected() {
        let mut root = parse(r#"{"mcpServers":[]}"#).unwrap();
        assert!(set_server(&mut root, "astro", EXE, false).is_err());
    }

    #[test]
    fn comments_and_commas_inside_strings_are_kept() {
        let root = parse(r#"{"a": "http://x/*y*/", "b": "1,]", /* c */ "c": [1, 2,],}"#).unwrap();
        assert_eq!(root["a"], "http://x/*y*/");
        assert_eq!(root["b"], "1,]");
        assert_eq!(root["c"], serde_json::json!([1, 2]));
    }

    #[test]
    fn round_trips_what_csharp_writes() {
        let nl = net_json::NEWLINE;
        let csharp = [
            "{",
            "  \"theme\": \"oscuro, con ñ <&> 'x'\",",
            "  \"n\": 3,",
            "  \"f\": 0.5,",
            "  \"mcpServers\": {",
            "    \"otro\": {",
            "      \"command\": \"C:\\\\otro.exe\",",
            "      \"args\": [",
            "        \"-x\",",
            "        \"di \\\"hola\\\"\\n\"",
            "      ],",
            "      \"env\": {}",
            "    },",
            "    \"astro\": {",
            "      \"type\": \"stdio\",",
            "      \"command\": \"C:\\\\Program Files\\\\Astro\\\\mcp\\\\navegador-mcp.exe\",",
            "      \"args\": []",
            "    }",
            "  },",
            "  \"disabledServers\": [",
            "    \"design:slack\"",
            "  ]",
            "}",
            "",
        ]
        .join(nl);
        let root = parse(&csharp).unwrap();
        assert_eq!(serialize(&root), csharp);
        // Reemplazar la entrada la deja en el mismo lugar; quitarla no cambia el orden del resto.
        let mut again = root.clone();
        set_server(&mut again, "otro", "b.exe", false).unwrap();
        assert_eq!(again["mcpServers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["otro", "astro"]);
        assert!(remove_server(&mut again, "otro"));
        assert_eq!(again.keys().collect::<Vec<_>>(), ["theme", "n", "f", "mcpServers", "disabledServers"]);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("astro-mcp-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn registers_in_each_client_file_with_a_backup_and_unregisters() {
        let base = temp_dir("reg");
        let dirs = ClientDirs { roaming: base.join("roaming"), home: base.join("home") };
        fs::create_dir_all(dirs.home.join(".omp").join("agent")).unwrap();
        let omp_path = dirs.home.join(".omp").join("agent").join("mcp.json");
        fs::write(&omp_path, r#"{"mcpServers":{},"disabledServers":["astro"]}"#).unwrap();
        let exe = Path::new(EXE);

        let clients = detect(&dirs, Some(exe));
        let ids: Vec<_> = clients.iter().map(|c| (c.id, c.detected, c.registered)).collect();
        assert_eq!(
            ids,
            [("claude-desktop", false, false), ("claude-code", false, false), ("cursor", false, false), ("omp", true, false)]
        );
        assert_eq!(clients[0].config_path, dirs.roaming.join("Claude").join("claude_desktop_config.json"));
        assert_eq!(clients[1].config_path, dirs.home.join(".claude.json"));
        assert_eq!(clients[2].config_path, dirs.home.join(".cursor").join("mcp.json"));

        register(&dirs, "omp", exe).unwrap();
        register(&dirs, "cursor", exe).unwrap();
        assert_eq!(
            fs::read_to_string(with_suffix(&omp_path, ".bak")).unwrap(),
            r#"{"mcpServers":{},"disabledServers":["astro"]}"#
        );
        let omp = parse(&fs::read_to_string(&omp_path).unwrap()).unwrap();
        assert_eq!(get(&omp, &["mcpServers", "astro", "type"]).unwrap(), "stdio");
        assert_eq!(omp["disabledServers"], serde_json::json!([]));
        let registered: Vec<_> = detect(&dirs, Some(exe)).iter().map(|c| c.registered).collect();
        assert_eq!(registered, [false, false, true, true]);
        assert!(!with_suffix(&dirs.home.join(".cursor").join("mcp.json"), ".bak").exists());

        unregister(&dirs, "omp").unwrap();
        unregister(&dirs, "claude-desktop").unwrap(); // sin archivo: no escribe nada
        assert!(!dirs.roaming.join("Claude").exists());
        assert!(!has_server(&parse(&fs::read_to_string(&omp_path).unwrap()).unwrap(), SERVER_NAME, EXE));
        assert!(matches!(register(&dirs, "otra", exe), Err(McpError::UnknownClient(_))));

        fs::write(&omp_path, "{roto").unwrap();
        assert!(matches!(register(&dirs, "omp", exe), Err(McpError::InvalidData(_))));
        assert_eq!(fs::read_to_string(&omp_path).unwrap(), "{roto");
        fs::remove_dir_all(&base).unwrap();
    }
}
