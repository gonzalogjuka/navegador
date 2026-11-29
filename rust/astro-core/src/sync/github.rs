//! Cuenta de GitHub: inicio de sesión con Device Flow (scope `gist`) y el Gist secreto con `astro-sync.json`.
//! El trait deja probar la sincronización sin red ([`MemoryGitHub`]); la versión HTTP real está en [`http`] con el
//! feature `net`.

use std::cell::RefCell;

use serde::Deserialize;

use super::SyncError;

/// Client ID de la OAuth App de GitHub (el mismo que `GitHubSync.GitHubClientId` de C#).
pub const GITHUB_CLIENT_ID: &str = "Ov23liHVKWlmZJ6VgM7i";
pub const GIST_FILE: &str = "astro-sync.json";
pub const GIST_DESCRIPTION: &str = "Astro: datos cifrados";
pub const SCOPE: &str = "gist";

/// Código que el usuario escribe en github.com/login/device.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Respuesta de cada consulta mientras el usuario autoriza.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPoll {
    /// Todavía no autorizó: volver a preguntar después de `interval` segundos.
    Pending,
    /// GitHub pide esperar 5 s más entre consultas.
    SlowDown,
    Token(String),
    Denied,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteGist {
    pub id: String,
    /// Contenido de `astro-sync.json` (el sobre cifrado).
    pub content: String,
}

pub trait GitHub {
    fn request_device_code(&self) -> Result<DeviceCode, SyncError>;
    fn poll_token(&self, device_code: &str) -> Result<TokenPoll, SyncError>;
    /// Usuario de la cuenta del token.
    fn login(&self, token: &str) -> Result<String, SyncError>;
    /// Busca entre los gists del usuario el que tiene `astro-sync.json`.
    fn find_gist(&self, token: &str) -> Result<Option<RemoteGist>, SyncError>;
    /// Crea el gist secreto; devuelve su id.
    fn create_gist(&self, token: &str, content: &str) -> Result<String, SyncError>;
    fn update_gist(&self, token: &str, id: &str, content: &str) -> Result<(), SyncError>;
}

/// GitHub de mentira, en memoria, para las pruebas: un usuario, un token y como mucho un gist.
#[derive(Debug, Default)]
pub struct MemoryGitHub {
    pub token: String,
    pub user: String,
    pub gist: RefCell<Option<RemoteGist>>,
    /// Consultas que todavía responden "pendiente" antes de entregar el token.
    pub pending_polls: RefCell<u32>,
    pub writes: RefCell<u32>,
}

impl MemoryGitHub {
    pub fn new(token: &str, user: &str) -> MemoryGitHub {
        MemoryGitHub { token: token.into(), user: user.into(), ..Default::default() }
    }

    fn check(&self, token: &str) -> Result<(), SyncError> {
        if token == self.token { Ok(()) } else { Err(SyncError::Unauthorized) }
    }
}

impl GitHub for MemoryGitHub {
    fn request_device_code(&self) -> Result<DeviceCode, SyncError> {
        Ok(DeviceCode {
            device_code: "device-123".into(),
            user_code: "ABCD-1234".into(),
            verification_uri: "https://github.com/login/device".into(),
            expires_in: 900,
            interval: 5,
        })
    }

    fn poll_token(&self, device_code: &str) -> Result<TokenPoll, SyncError> {
        if device_code != "device-123" {
            return Ok(TokenPoll::Expired);
        }
        let mut left = self.pending_polls.borrow_mut();
        if *left > 0 {
            *left -= 1;
            return Ok(TokenPoll::Pending);
        }
        Ok(TokenPoll::Token(self.token.clone()))
    }

    fn login(&self, token: &str) -> Result<String, SyncError> {
        self.check(token)?;
        Ok(self.user.clone())
    }

    fn find_gist(&self, token: &str) -> Result<Option<RemoteGist>, SyncError> {
        self.check(token)?;
        Ok(self.gist.borrow().clone())
    }

    fn create_gist(&self, token: &str, content: &str) -> Result<String, SyncError> {
        self.check(token)?;
        *self.writes.borrow_mut() += 1;
        *self.gist.borrow_mut() = Some(RemoteGist { id: "gist-1".into(), content: content.into() });
        Ok("gist-1".into())
    }

    fn update_gist(&self, token: &str, id: &str, content: &str) -> Result<(), SyncError> {
        self.check(token)?;
        let mut g = self.gist.borrow_mut();
        match g.as_mut() {
            Some(g) if g.id == id => {
                g.content = content.into();
                *self.writes.borrow_mut() += 1;
                Ok(())
            }
            _ => Err(SyncError::Network("el gist no existe".into())),
        }
    }
}

/// Cliente HTTP real (ureq con el TLS de Windows, sin compilar C).
#[cfg(feature = "net")]
pub mod http {
    use serde::Deserialize;
    use serde_json::json;

    use super::{DeviceCode, GIST_DESCRIPTION, GIST_FILE, GITHUB_CLIENT_ID, GitHub, RemoteGist, SCOPE, TokenPoll};
    use crate::sync::SyncError;

    pub struct HttpGitHub {
        agent: ureq::Agent,
        client_id: String,
    }

    impl Default for HttpGitHub {
        fn default() -> Self {
            HttpGitHub::new(GITHUB_CLIENT_ID)
        }
    }

    impl HttpGitHub {
        pub fn new(client_id: &str) -> HttpGitHub {
            use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
            let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
            let agent = ureq::Agent::config_builder()
                .tls_config(tls)
                .user_agent(concat!("Astro/", env!("CARGO_PKG_VERSION")))
                .http_status_as_error(false)
                .build()
                .into();
            HttpGitHub { agent, client_id: client_id.into() }
        }

        fn api(&self, method: &str, url: &str, token: &str, body: Option<serde_json::Value>) -> Result<serde_json::Value, SyncError> {
            let auth = format!("Bearer {token}");
            let res = match (method, body) {
                ("GET", _) => self
                    .agent
                    .get(url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/vnd.github+json")
                    .call(),
                ("POST", Some(b)) => self
                    .agent
                    .post(url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/vnd.github+json")
                    .send_json(b),
                (_, b) => self
                    .agent
                    .patch(url)
                    .header("Authorization", &auth)
                    .header("Accept", "application/vnd.github+json")
                    .send_json(b.unwrap_or_default()),
            };
            let mut res = res.map_err(net)?;
            match res.status().as_u16() {
                200..=299 => res.body_mut().read_json().map_err(net),
                401 | 403 => Err(SyncError::Unauthorized),
                s => Err(SyncError::Network(format!("GitHub respondió {s}"))),
            }
        }
    }

    fn net(e: ureq::Error) -> SyncError {
        SyncError::Network(e.to_string())
    }

    #[derive(Deserialize)]
    struct TokenReply {
        access_token: Option<String>,
        error: Option<String>,
    }

    impl GitHub for HttpGitHub {
        fn request_device_code(&self) -> Result<DeviceCode, SyncError> {
            let mut res = self
                .agent
                .post("https://github.com/login/device/code")
                .header("Accept", "application/json")
                .send_form([("client_id", self.client_id.as_str()), ("scope", SCOPE)])
                .map_err(net)?;
            if !res.status().is_success() {
                return Err(SyncError::Network(format!("GitHub respondió {}", res.status().as_u16())));
            }
            res.body_mut().read_json().map_err(net)
        }

        fn poll_token(&self, device_code: &str) -> Result<TokenPoll, SyncError> {
            let mut res = self
                .agent
                .post("https://github.com/login/oauth/access_token")
                .header("Accept", "application/json")
                .send_form([
                    ("client_id", self.client_id.as_str()),
                    ("device_code", device_code),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ])
                .map_err(net)?;
            let r: TokenReply = res.body_mut().read_json().map_err(net)?;
            Ok(match (r.access_token, r.error.as_deref()) {
                (Some(t), _) => TokenPoll::Token(t),
                (None, Some("authorization_pending")) => TokenPoll::Pending,
                (None, Some("slow_down")) => TokenPoll::SlowDown,
                (None, Some("access_denied")) => TokenPoll::Denied,
                (None, Some("expired_token")) => TokenPoll::Expired,
                (None, e) => return Err(SyncError::Network(format!("GitHub: {}", e.unwrap_or("respuesta vacía")))),
            })
        }

        fn login(&self, token: &str) -> Result<String, SyncError> {
            let v = self.api("GET", "https://api.github.com/user", token, None)?;
            v["login"].as_str().map(str::to_string).ok_or_else(|| SyncError::Network("GitHub no devolvió el usuario".into()))
        }

        fn find_gist(&self, token: &str) -> Result<Option<RemoteGist>, SyncError> {
            for page in 1..=10 {
                let list = self.api("GET", &format!("https://api.github.com/gists?per_page=100&page={page}"), token, None)?;
                let Some(list) = list.as_array() else { break };
                if let Some(g) = list.iter().find(|g| g["files"].get(GIST_FILE).is_some()) {
                    let id = g["id"].as_str().unwrap_or_default().to_string();
                    // La lista no trae el contenido: se pide el gist entero.
                    let full = self.api("GET", &format!("https://api.github.com/gists/{id}"), token, None)?;
                    let file = &full["files"][GIST_FILE];
                    let content = if file["truncated"].as_bool() == Some(true) {
                        let raw = file["raw_url"].as_str().unwrap_or_default();
                        self.agent
                            .get(raw)
                            .header("Authorization", &format!("Bearer {token}"))
                            .call()
                            .map_err(net)?
                            .body_mut()
                            .read_to_string()
                            .map_err(net)?
                    } else {
                        file["content"].as_str().unwrap_or_default().to_string()
                    };
                    return Ok(Some(RemoteGist { id, content }));
                }
                if list.len() < 100 {
                    break;
                }
            }
            Ok(None)
        }

        fn create_gist(&self, token: &str, content: &str) -> Result<String, SyncError> {
            let body = json!({ "description": GIST_DESCRIPTION, "public": false, "files": { GIST_FILE: { "content": content } } });
            let v = self.api("POST", "https://api.github.com/gists", token, Some(body))?;
            v["id"].as_str().map(str::to_string).ok_or_else(|| SyncError::Network("GitHub no devolvió el gist".into()))
        }

        fn update_gist(&self, token: &str, id: &str, content: &str) -> Result<(), SyncError> {
            let body = json!({ "files": { GIST_FILE: { "content": content } } });
            self.api("PATCH", &format!("https://api.github.com/gists/{id}"), token, Some(body)).map(|_| ())
        }
    }
}
