//! Core de Zumby: estado, modelo unificado, supervisor de módulos, zumbidos…
//!
//! Es una **librería independiente de la interfaz** (CLAUDE.md §3): la usa `zumby-app`
//! y, si algún día se cambia de interfaz, se reutiliza tal cual.

pub mod almacen;
pub mod clave;
pub mod modulo;
pub mod nucleo;
pub mod supervisor;
pub mod zumbido;

pub use zumby_protocol as protocolo;
