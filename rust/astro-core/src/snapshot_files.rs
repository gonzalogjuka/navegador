//! Snapshots de pestañas (el `SnapshotFiles` de C#): una imagen JPEG por pestaña en la carpeta snapshots. Los
//! nombres son aleatorios (no revelan la URL) y sólo se aceptan los generados acá, para que un session.json editado
//! no pueda apuntar a otro archivo.

use std::collections::HashSet;

pub const EXTENSION: &str = ".jpg";

/// Nombre nuevo: un GUID v4 en formato "N" (32 hex en minúsculas) + `.jpg`, como `Guid.NewGuid().ToString("N")`.
pub fn new_name() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // Sin generador del sistema: mezcla la hora (muy improbable; los nombres sólo tienen que no repetirse).
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        b = n.to_le_bytes();
    }
    let mut s: String = b.iter().map(|x| format!("{x:02x}")).collect();
    // Versión 4 y variante RFC 4122, en las mismas posiciones del texto que un Guid de .NET.
    s.replace_range(12..13, "4");
    let v = ['8', '9', 'a', 'b'][(b[8] & 3) as usize];
    s.replace_range(16..17, &v.to_string());
    s + EXTENSION
}

pub fn is_valid_name(name: Option<&str>) -> bool {
    match name {
        Some(n) => {
            n.len() == 36
                && n.ends_with(EXTENSION)
                && n.as_bytes()[..32].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
        }
        None => false,
    }
}

/// Archivos de la carpeta que ninguna pestaña referencia (quedaron de pestañas cerradas o corridas viejas).
/// Se comparan sin mayúsculas.
pub fn orphans<'a>(
    existing_file_names: impl IntoIterator<Item = &'a str>,
    referenced: impl IntoIterator<Item = Option<&'a str>>,
) -> Vec<&'a str> {
    let keep: HashSet<String> = referenced.into_iter().flatten().map(str::to_uppercase).collect();
    existing_file_names.into_iter().filter(|f| !keep.contains(&f.to_uppercase())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_generated_names_are_accepted() {
        assert!(is_valid_name(Some(&new_name())));
        assert!(!is_valid_name(None));
        assert!(!is_valid_name(Some(r"..\..\settings.json")));
        assert!(!is_valid_name(Some(r"C:\Windows\win.ini")));
        assert!(!is_valid_name(Some("0123456789abcdef0123456789abcdef.png")));
        assert!(!is_valid_name(Some("0123456789ABCDEF0123456789ABCDEF.jpg")));
    }

    #[test]
    fn orphans_are_files_no_tab_references() {
        let (a, b, c) = (new_name(), new_name(), new_name());
        let mut got = orphans([a.as_str(), b.as_str(), c.as_str()], [Some(a.as_str()), None]);
        got.sort();
        let mut want = vec![b.as_str(), c.as_str()];
        want.sort();
        assert_eq!(want, got);
    }

    #[test]
    fn new_name_looks_like_a_dotnet_guid() {
        let n = new_name();
        assert_eq!(&n[12..13], "4");
        assert!("89ab".contains(&n[16..17]));
        assert_ne!(n, new_name());
    }
}
