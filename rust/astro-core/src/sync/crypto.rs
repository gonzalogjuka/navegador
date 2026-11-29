//! Cifrado del archivo `astro-sync.json`: AES-256-GCM con clave PBKDF2-HMAC-SHA256 (600.000 vueltas) de la frase
//! del usuario. Todo se cifra en la PC: GitHub sólo guarda el sobre. Mismo formato que
//! `src/Navegador.Core/Sync` de la versión C#.

use aes_gcm::aead::{Aead, KeyInit, Payload as AeadPayload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};

use super::SyncError;

pub const FORMAT: &str = "astro-sync";
pub const VERSION: u32 = 1;
pub const KDF_ALG: &str = "PBKDF2-SHA256";
pub const KDF_ITERATIONS: u32 = 600_000;
pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 12;
pub const KEY_LEN: usize = 32;
/// Datos asociados: atan el texto cifrado a esta versión del formato.
pub const AAD: &[u8] = b"astro-sync/1";

/// Sobre tal como queda en el Gist. El orden de los campos es el del contrato: serializar da los mismos bytes que C#.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub format: String,
    pub v: u32,
    pub kdf: Kdf,
    pub nonce: String,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kdf {
    pub alg: String,
    pub iter: u32,
    pub salt: String,
}

/// Clave ya derivada de la frase, con el salt que le corresponde (el salt lo crea el primer dispositivo y no cambia).
#[derive(Clone)]
pub struct SyncKey {
    key: [u8; KEY_LEN],
    salt: [u8; SALT_LEN],
    iterations: u32,
}

impl std::fmt::Debug for SyncKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncKey").field("salt", &B64.encode(self.salt)).finish_non_exhaustive()
    }
}

impl SyncKey {
    /// Deriva la clave de la frase (UTF-8) con el salt y las vueltas dados.
    pub fn derive(passphrase: &str, salt: [u8; SALT_LEN], iterations: u32) -> SyncKey {
        let mut key = [0u8; KEY_LEN];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(passphrase.as_bytes(), &salt, iterations, &mut key);
        SyncKey { key, salt, iterations }
    }

    /// Primer dispositivo: salt aleatorio nuevo.
    pub fn create(passphrase: &str) -> Result<SyncKey, SyncError> {
        Ok(SyncKey::derive(passphrase, random()?, KDF_ITERATIONS))
    }

    /// Otro dispositivo: usa el salt y las vueltas del sobre que ya está en la cuenta.
    pub fn for_envelope(passphrase: &str, env: &Envelope) -> Result<SyncKey, SyncError> {
        env.validate()?;
        let salt: [u8; SALT_LEN] = decode_fixed(&env.kdf.salt)?;
        Ok(SyncKey::derive(passphrase, salt, env.kdf.iter))
    }

    pub fn salt(&self) -> [u8; SALT_LEN] {
        self.salt
    }

    /// Bytes de la clave, para guardarla protegida en la PC (DPAPI) y no pedir la frase cada vez.
    pub fn key_bytes(&self) -> &[u8; KEY_LEN] {
        &self.key
    }

    /// Reconstruye la clave guardada en la PC.
    pub fn from_parts(key: [u8; KEY_LEN], salt: [u8; SALT_LEN], iterations: u32) -> SyncKey {
        SyncKey { key, salt, iterations }
    }

    /// Cifra con un nonce aleatorio nuevo (lo normal: nunca se repite un nonce con la misma clave).
    pub fn seal(&self, plaintext: &[u8]) -> Result<Envelope, SyncError> {
        self.seal_with_nonce(plaintext, random()?)
    }

    /// Cifra con el nonce dado. Sólo para el vector fijo de las pruebas.
    pub fn seal_with_nonce(&self, plaintext: &[u8], nonce: [u8; NONCE_LEN]) -> Result<Envelope, SyncError> {
        let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(self.key));
        let data = cipher
            .encrypt(&Nonce::from(nonce), AeadPayload { msg: plaintext, aad: AAD })
            .map_err(|_| SyncError::Crypto)?;
        Ok(Envelope {
            format: FORMAT.into(),
            v: VERSION,
            kdf: Kdf { alg: KDF_ALG.into(), iter: self.iterations, salt: B64.encode(self.salt) },
            nonce: B64.encode(nonce),
            data: B64.encode(data),
        })
    }

    /// Descifra. Si el salt del sobre no es el de esta clave o el tag no coincide, la frase no es la de la cuenta.
    pub fn open(&self, env: &Envelope) -> Result<Vec<u8>, SyncError> {
        env.validate()?;
        let salt: [u8; SALT_LEN] = decode_fixed(&env.kdf.salt)?;
        if salt != self.salt || env.kdf.iter != self.iterations {
            return Err(SyncError::WrongPassphrase);
        }
        let nonce: [u8; NONCE_LEN] = decode_fixed(&env.nonce)?;
        let data = B64.decode(&env.data).map_err(|_| SyncError::BadFormat("data no es Base64".into()))?;
        let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(self.key));
        cipher
            .decrypt(&Nonce::from(nonce), AeadPayload { msg: &data, aad: AAD })
            .map_err(|_| SyncError::WrongPassphrase)
    }
}

impl Envelope {
    /// JSON compacto, igual al que escribe C#.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("el sobre siempre se puede serializar")
    }

    pub fn from_json(s: &str) -> Result<Envelope, SyncError> {
        let env: Envelope = serde_json::from_str(s).map_err(|e| SyncError::BadFormat(e.to_string()))?;
        env.validate()?;
        Ok(env)
    }

    fn validate(&self) -> Result<(), SyncError> {
        if self.format != FORMAT {
            return Err(SyncError::BadFormat(format!("formato desconocido: {}", self.format)));
        }
        if self.v != VERSION {
            return Err(SyncError::NewerFormat(self.v));
        }
        if self.kdf.alg != KDF_ALG || self.kdf.iter == 0 {
            return Err(SyncError::BadFormat(format!("derivación desconocida: {}", self.kdf.alg)));
        }
        Ok(())
    }
}

fn decode_fixed<const N: usize>(b64: &str) -> Result<[u8; N], SyncError> {
    B64.decode(b64)
        .ok()
        .and_then(|v| <[u8; N]>::try_from(v.as_slice()).ok())
        .ok_or_else(|| SyncError::BadFormat(format!("se esperaban {N} bytes en Base64")))
}

fn random<const N: usize>() -> Result<[u8; N], SyncError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| SyncError::Crypto)?;
    Ok(b)
}
