//! Sincronización de favoritos, historial y ajustes entre PCs por un Gist secreto de GitHub, cifrado en la PC con
//! una frase del usuario. Formato y reglas de mezcla compartidos con la versión C# (`src/Navegador.Core/Sync`):
//! las dos leen y escriben el mismo `astro-sync.json`.

pub mod crypto;
pub mod dates;
pub mod github;
pub mod merge;
pub mod payload;

#[cfg(test)]
mod tests;

use chrono::{DateTime, Utc};

pub use crypto::{Envelope, SyncKey};
pub use github::{DeviceCode, GitHub, MemoryGitHub, RemoteGist, TokenPoll};
pub use merge::{SyncKinds, merge};
pub use payload::{Payload, RemovedBookmark, SyncBookmark, SyncHistoryEntry};

/// Errores con el texto en español que se le muestra al usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    WrongPassphrase,
    BadFormat(String),
    /// El archivo lo escribió una versión más nueva de Astro.
    NewerFormat(u32),
    Unauthorized,
    Network(String),
    Crypto,
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::WrongPassphrase => f.write_str("La frase no coincide con la que usaste en tu otra PC."),
            SyncError::BadFormat(d) => write!(f, "Los datos de la cuenta están dañados ({d})."),
            SyncError::NewerFormat(v) => write!(f, "Los datos son de una versión más nueva de Astro (formato {v}): actualizá Astro."),
            SyncError::Unauthorized => f.write_str("GitHub rechazó el acceso: volvé a conectar la cuenta."),
            SyncError::Network(d) => write!(f, "No se pudo hablar con GitHub ({d})."),
            SyncError::Crypto => f.write_str("No se pudo cifrar en esta PC."),
        }
    }
}

impl std::error::Error for SyncError {}

/// Ingresar la frase en esta PC: si la cuenta ya tiene datos, la clave sale del salt de ese archivo y se comprueba
/// abriéndolo (frase incorrecta = [`SyncError::WrongPassphrase`]); si no, se crea una clave con salt nuevo.
pub fn unlock(gh: &dyn GitHub, token: &str, passphrase: &str) -> Result<SyncKey, SyncError> {
    match gh.find_gist(token)? {
        Some(g) => {
            let env = Envelope::from_json(&g.content)?;
            let key = SyncKey::for_envelope(passphrase, &env)?;
            key.open(&env)?;
            Ok(key)
        }
        None => SyncKey::create(passphrase),
    }
}

/// Una vuelta de sincronización: baja y descifra lo de la cuenta, mezcla con lo local, cifra con nonce nuevo y sube.
/// Devuelve lo mezclado; la PC aplica de ahí los tipos que tiene prendidos.
pub fn sync_once(
    gh: &dyn GitHub,
    token: &str,
    key: &SyncKey,
    local: &Payload,
    kinds: SyncKinds,
    now: DateTime<Utc>,
) -> Result<Payload, SyncError> {
    let existing = gh.find_gist(token)?;
    let remote = match &existing {
        Some(g) => Some(Payload::from_json(&key.open(&Envelope::from_json(&g.content)?)?)?),
        None => None,
    };
    let merged = merge(local, remote.as_ref(), kinds, now);
    // Nada nuevo para la cuenta: no se sube (el orden de las listas, la fecha y el nombre de la PC no cuentan).
    if remote.as_ref().is_some_and(|r| merge::same_content(&merged, r)) {
        return Ok(merged);
    }
    let content = key.seal(merged.to_json().as_bytes())?.to_json();
    match existing {
        Some(g) => gh.update_gist(token, &g.id, &content)?,
        None => {
            gh.create_gist(token, &content)?;
        }
    }
    Ok(merged)
}
