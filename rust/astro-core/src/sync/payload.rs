//! Texto plano que va cifrado dentro del sobre: JSON UTF-8 compacto en camelCase, en el orden de campos del contrato
//! compartido con C#. Los ajustes viajan como objeto JSON opaco: cada versión decide qué claves entiende.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{SyncError, dates};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payload {
    #[serde(with = "dates")]
    pub updated_utc: DateTime<Utc>,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub bookmarks: Vec<SyncBookmark>,
    #[serde(default)]
    pub removed_bookmarks: Vec<RemovedBookmark>,
    #[serde(default)]
    pub history: Vec<SyncHistoryEntry>,
    #[serde(default)]
    pub settings: Option<Value>,
    #[serde(default, with = "dates::option")]
    pub settings_updated_utc: Option<DateTime<Utc>>,
    /// Última vez que se borró el historial en alguna PC: lo visitado hasta ahí no vuelve a bajar.
    #[serde(default, with = "dates::option")]
    pub history_cleared_utc: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBookmark {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(with = "dates")]
    pub added_utc: DateTime<Utc>,
}

/// Lápida: el favorito se quitó en alguna PC. Sirve para que la mezcla no lo resucite desde otra.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedBookmark {
    pub url: String,
    #[serde(with = "dates")]
    pub removed_utc: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHistoryEntry {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(with = "dates")]
    pub last_visit_utc: DateTime<Utc>,
    #[serde(default)]
    pub visits: u32,
}

impl Payload {
    /// Payload vacío de esta PC.
    pub fn empty(device: impl Into<String>, now: DateTime<Utc>) -> Payload {
        Payload {
            updated_utc: dates::truncate(now),
            device: device.into(),
            bookmarks: Vec::new(),
            removed_bookmarks: Vec::new(),
            history: Vec::new(),
            settings: None,
            settings_updated_utc: None,
            history_cleared_utc: None,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("el payload siempre se puede serializar")
    }

    pub fn from_json(bytes: &[u8]) -> Result<Payload, SyncError> {
        serde_json::from_slice(bytes).map_err(|e| SyncError::BadFormat(e.to_string()))
    }
}
