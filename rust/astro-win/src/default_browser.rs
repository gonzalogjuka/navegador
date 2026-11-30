//! Registro como navegador en HKCU (sin permisos de administrador), para que aparezca en Configuración → Aplicaciones
//! predeterminadas. Windows no deja que un programa se ponga predeterminado solo: el usuario lo elige en esa pantalla.
//! Registra http, https, .htm y .html con el ejecutable actual; volver a registrar actualiza la ruta. Mismas claves y
//! valores que `DefaultBrowser.cs`, así una instalación de la versión C# y una de la versión Rust se pisan entre sí.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR};

/// Identificador en el registro (no se ve): se conserva para que una instalación anterior se actualice sola.
pub const APP_NAME: &str = "Navegador";
/// El nombre que muestra Windows.
pub const DISPLAY_NAME: &str = "Astro";
/// Página de Configuración de este navegador (elegir para qué tipos es el predeterminado).
pub const SETTINGS_URI: &str = "ms-settings:defaultapps?registeredAppUser=Navegador";

const URL_PROG_ID: &str = "NavegadorURL";
const HTML_PROG_ID: &str = "NavegadorHTML";
const DESCRIPTION: &str =
    "Astro, navegador liviano: pestañas que se duermen, presupuesto de RAM y bloqueo de rastreo.";
/// La rama real de HKCU; las pruebas usan otra para no tocar el registro del usuario.
const REAL_BASE: &str = "Software";

/// Registra Astro con `exe_path` y avisa al shell que cambiaron las asociaciones.
pub fn register(exe_path: &Path) -> windows::core::Result<()> {
    register_under(REAL_BASE, exe_path)?;
    notify_shell();
    Ok(())
}

/// Borra el registro (lo que falte no es error) y avisa al shell.
pub fn unregister() -> windows::core::Result<()> {
    unregister_under(REAL_BASE)?;
    notify_shell();
    Ok(())
}

/// Si Astro es el predeterminado para https (lo que eligió el usuario en Configuración). Windows guarda la elección en
/// UserChoice; un valor que no se puede leer cuenta como "no".
pub fn is_default() -> bool { is_default_under(REAL_BASE) }

fn client_key(base: &str) -> String { format!(r"{base}\Clients\StartMenuInternet\{APP_NAME}") }

fn register_under(base: &str, exe_path: &Path) -> windows::core::Result<()> {
    let exe = exe_path.as_os_str();
    let open = concat(&[OsStr::new("\""), exe, OsStr::new("\" \"%1\"")]);
    let icon = concat(&[OsStr::new("\""), exe, OsStr::new("\",0")]);
    let launch = concat(&[OsStr::new("\""), exe, OsStr::new("\"")]);

    for (prog_id, description) in [(URL_PROG_ID, "Astro URL"), (HTML_PROG_ID, "Documento HTML (Astro)")] {
        let k = Key::create(HKEY_CURRENT_USER, &format!(r"{base}\Classes\{prog_id}"))?;
        k.set("", description)?;
        k.set("FriendlyTypeName", description)?;
        Key::create(k.0, "DefaultIcon")?.set("", &icon)?;
        Key::create(k.0, r"shell\open\command")?.set("", &open)?;
    }

    let client_key = client_key(base);
    let client = Key::create(HKEY_CURRENT_USER, &client_key)?;
    client.set("", DISPLAY_NAME)?;
    Key::create(client.0, "DefaultIcon")?.set("", &icon)?;
    Key::create(client.0, r"shell\open\command")?.set("", &launch)?;
    let caps = Key::create(client.0, "Capabilities")?;
    caps.set("ApplicationName", DISPLAY_NAME)?;
    caps.set("ApplicationDescription", DESCRIPTION)?;
    caps.set("ApplicationIcon", &icon)?;
    Key::create(caps.0, "StartMenu")?.set("StartMenuInternet", APP_NAME)?;
    let urls = Key::create(caps.0, "URLAssociations")?;
    urls.set("http", URL_PROG_ID)?;
    urls.set("https", URL_PROG_ID)?;
    let files = Key::create(caps.0, "FileAssociations")?;
    files.set(".htm", HTML_PROG_ID)?;
    files.set(".html", HTML_PROG_ID)?;

    Key::create(HKEY_CURRENT_USER, &format!(r"{base}\RegisteredApplications"))?
        .set(APP_NAME, &format!(r"{client_key}\Capabilities"))
}

fn unregister_under(base: &str) -> windows::core::Result<()> {
    for key in [format!(r"{base}\Classes\{URL_PROG_ID}"), format!(r"{base}\Classes\{HTML_PROG_ID}"), client_key(base)] {
        missing_ok(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) })?;
    }
    missing_ok(unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(format!(r"{base}\RegisteredApplications")),
            &HSTRING::from(APP_NAME),
        )
    })
}

fn is_default_under(base: &str) -> bool {
    let key = format!(r"{base}\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice");
    read_string(&key, "ProgId").is_some_and(|p| p.eq_ignore_ascii_case(URL_PROG_ID))
}

fn notify_shell() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) } }

fn missing_ok(status: WIN32_ERROR) -> windows::core::Result<()> {
    if status == ERROR_FILE_NOT_FOUND { Ok(()) } else { status.ok() }
}

fn concat(parts: &[&OsStr]) -> OsString { parts.iter().copied().collect() }

/// Lee un valor REG_SZ de HKCU; `None` si la clave o el valor no existen o no se pueden leer.
fn read_string(subkey: &str, value: &str) -> Option<String> {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(value);
    loop {
        let mut size = 0u32;
        unsafe { RegGetValueW(HKEY_CURRENT_USER, &subkey, &value, RRF_RT_REG_SZ, None, None, Some(&mut size)) }
            .ok()
            .ok()?;
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &subkey,
                &value,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        // Si alguien agrandó el valor entre las dos lecturas, se vuelve a medir.
        if status == ERROR_MORE_DATA {
            continue;
        }
        status.ok().ok()?;
        buf.truncate(size as usize / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        return OsString::from_wide(&buf).into_string().ok();
    }
}

/// Clave abierta del registro; se cierra al soltarla.
struct Key(HKEY);

impl Key {
    fn create(parent: HKEY, subkey: &str) -> windows::core::Result<Key> {
        let mut key = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                parent,
                &HSTRING::from(subkey),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            )
        }
        .ok()?;
        Ok(Key(key))
    }

    /// Escribe un REG_SZ; `name` vacío es el valor predeterminado de la clave.
    fn set(&self, name: &str, value: impl AsRef<OsStr>) -> windows::core::Result<()> {
        let data: Vec<u8> = value.as_ref().encode_wide().chain([0]).flat_map(u16::to_le_bytes).collect();
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(&data)) }.ok()
    }
}

impl Drop for Key {
    fn drop(&mut self) { unsafe { _ = RegCloseKey(self.0) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};

    /// Rama de prueba `Software\AstroTest-<azar>` que se borra entera al terminar (aunque la prueba falle).
    struct TestBase(String);

    impl TestBase {
        fn new() -> TestBase { TestBase(format!(r"Software\AstroTest-{:016x}", RandomState::new().hash_one(0u8))) }
    }

    impl Drop for TestBase {
        fn drop(&mut self) { unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) } }
    }

    #[test]
    fn register_writes_the_same_keys_as_the_csharp_version() {
        let base = TestBase::new();
        let b = base.0.as_str();
        let exe = Path::new(r"C:\Program Files\Astro\Astro.exe");
        register_under(b, exe).unwrap();

        let get = |key: &str, value: &str| read_string(&format!(r"{b}\{key}"), value);
        let icon = r#""C:\Program Files\Astro\Astro.exe",0"#;
        let open = r#""C:\Program Files\Astro\Astro.exe" "%1""#;
        for (prog_id, description) in [("NavegadorURL", "Astro URL"), ("NavegadorHTML", "Documento HTML (Astro)")] {
            let k = format!(r"Classes\{prog_id}");
            assert_eq!(get(&k, "").as_deref(), Some(description));
            assert_eq!(get(&k, "FriendlyTypeName").as_deref(), Some(description));
            assert_eq!(get(&format!(r"{k}\DefaultIcon"), "").as_deref(), Some(icon));
            assert_eq!(get(&format!(r"{k}\shell\open\command"), "").as_deref(), Some(open));
        }

        let client = r"Clients\StartMenuInternet\Navegador";
        assert_eq!(get(client, "").as_deref(), Some("Astro"));
        assert_eq!(get(&format!(r"{client}\DefaultIcon"), "").as_deref(), Some(icon));
        assert_eq!(
            get(&format!(r"{client}\shell\open\command"), "").as_deref(),
            Some(r#""C:\Program Files\Astro\Astro.exe""#)
        );
        let caps = format!(r"{client}\Capabilities");
        assert_eq!(get(&caps, "ApplicationName").as_deref(), Some("Astro"));
        assert_eq!(get(&caps, "ApplicationDescription").as_deref(), Some(DESCRIPTION));
        assert_eq!(get(&caps, "ApplicationIcon").as_deref(), Some(icon));
        assert_eq!(get(&format!(r"{caps}\StartMenu"), "StartMenuInternet").as_deref(), Some("Navegador"));
        for scheme in ["http", "https"] {
            assert_eq!(get(&format!(r"{caps}\URLAssociations"), scheme).as_deref(), Some("NavegadorURL"));
        }
        for ext in [".htm", ".html"] {
            assert_eq!(get(&format!(r"{caps}\FileAssociations"), ext).as_deref(), Some("NavegadorHTML"));
        }
        assert_eq!(
            get("RegisteredApplications", "Navegador"),
            Some(format!(r"{b}\Clients\StartMenuInternet\Navegador\Capabilities"))
        );

        // Volver a registrar actualiza la ruta.
        register_under(b, Path::new(r"D:\Otro\Astro.exe")).unwrap();
        assert_eq!(get(r"Classes\NavegadorURL\shell\open\command", "").as_deref(), Some(r#""D:\Otro\Astro.exe" "%1""#));

        unregister_under(b).unwrap();
        assert_eq!(get(r"Classes\NavegadorURL", ""), None);
        assert_eq!(get(r"Classes\NavegadorHTML", ""), None);
        assert_eq!(get(client, ""), None);
        assert_eq!(get("RegisteredApplications", "Navegador"), None);
        // Desregistrar dos veces no es error.
        unregister_under(b).unwrap();
    }

    #[test]
    fn is_default_reads_user_choice_without_caring_about_case() {
        let base = TestBase::new();
        let b = base.0.as_str();
        assert!(!is_default_under(b));
        let choice = format!(r"{b}\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice");
        let key = Key::create(HKEY_CURRENT_USER, &choice).unwrap();
        key.set("ProgId", "navegadorurl").unwrap();
        assert!(is_default_under(b));
        key.set("ProgId", "MSEdgeHTM").unwrap();
        assert!(!is_default_under(b));
    }

    #[test]
    fn settings_uri_names_the_registered_app() {
        assert_eq!(SETTINGS_URI, format!("ms-settings:defaultapps?registeredAppUser={APP_NAME}"));
    }
}
