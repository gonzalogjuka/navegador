//! Lógica de Astro sin ventana (el equivalente de `Navegador.Core` de la versión C#).

pub mod block_list;
pub mod browser_data;
pub mod event_log;
pub mod hibernation;
pub mod https_upgrade;
pub mod integration_store;
pub mod internal_pages;
pub mod mcp_config;
pub mod meeting_mix;
pub mod meeting_sites;
pub mod net_json;
pub mod page_costs;
pub mod paths;
pub mod session_store;
pub mod settings;
pub mod snapshot_files;
pub mod sync;
pub mod url_input;
pub mod voz_protocol;

pub fn version() -> &'static str { env!("CARGO_PKG_VERSION") }
