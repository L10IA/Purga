//! Motor de tokens de Purga (antes Tokenmeter): mide el uso de tokens de tus cuentas de IA leyendo los
//! registros locales de cada herramienta. Sin claves API y sin red.
//!
//! Fuentes:
//! - Claude Code -> `~/.claude/projects/**/*.jsonl` (uso exacto por mensaje)
//! - Codex -> `~/.codex/sessions|archived_sessions/**` (uso acumulado por sesión, cuenta y límites 5 h / semana)
//! - Antigravity -> `~/.gemini/antigravity*/conversations/*.db` (uso por respuesta del modelo, SQLite)
//!
//! Cuentas: Codex guarda la cuenta en cada sesión. Claude Code y Antigravity no, así que el motor anota
//! qué cuenta tiene la sesión iniciada en cada momento y asigna cada mensaje por su hora.
//!
//! Uso típico (el motor en un hilo de fondo, la vista al hilo de la interfaz):
//! ```ignore
//! let mut cfg = tokens::Config::cargar(&ruta_ini);
//! let mut motor = tokens::Motor::nuevo(&cfg, true, true);
//! let progreso = motor.progreso();            // se puede leer desde la interfaz mientras escanea
//! if motor.escanear(&mut cfg) { let _ = cfg.guardar(); }
//! let vista: tokens::Vista = motor.vista();    // Clone + Send
//! ```

mod cache;
mod config;
mod demo;
mod hora;
pub mod json;
mod motor;
mod pb;
pub mod plan_claude;
mod sesion;
pub mod sqlite;
mod vista;

pub use config::{Config, CuentaCfg};
pub use demo::vista_demo;
pub use hora::FechaHora;
pub use motor::{Motor, Progreso};
pub use sesion::{buscar_exe, correo_seguro, iniciar_sesion, ruta_exe};
pub use vista::{Limite, Tipo, Tot, Vista, VistaCuenta, VistaGrupo};

#[cfg(test)]
mod comprobaciones {
    fn es_send<T: Send>() {}
    fn es_clone<T: Clone>() {}

    #[test]
    fn tipos_para_hilos() {
        es_send::<crate::Motor>();
        es_send::<crate::Vista>();
        es_clone::<crate::Vista>();
        es_send::<crate::Progreso>();
        es_send::<crate::Config>();
    }
}
