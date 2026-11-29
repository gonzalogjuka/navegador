//! Lógica de Astro sin ventana (el equivalente de `Navegador.Core` de la versión C#).

pub mod sync;

pub fn version() -> &'static str { env!("CARGO_PKG_VERSION") }
