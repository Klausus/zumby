//! Las cuentas configuradas, en `<datos>/cuentas.json`. Se gestionan en Ajustes › Módulos y
//! cuentas (pausar, cerrar sesión, añadir).
//!
//! El servicio de cada cuenta se ve en el prefijo del id: `fake-1` (módulo de pruebas), `tg-1`…

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::Color;
use zumby_core::nucleo::DescripcionCuenta;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuentaGuardada {
    pub id: String,
    pub servicio: Servicio,
    /// La pausó el usuario: su módulo no arranca hasta reanudarla.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pausada: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Servicio {
    Pruebas,
    Telegram,
}

impl Servicio {
    /// Clave en las preferencias (servicios desactivados).
    pub fn clave(self) -> &'static str {
        match self {
            Self::Pruebas => "pruebas",
            Self::Telegram => "telegram",
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Self::Pruebas => "Pruebas",
            Self::Telegram => "Telegram",
        }
    }

    fn prefijo(self) -> &'static str {
        match self {
            Self::Pruebas => "fake",
            Self::Telegram => "tg",
        }
    }

    fn binario(self) -> &'static str {
        match self {
            Self::Pruebas => "zumby-mod-fake",
            Self::Telegram => "zumby-mod-telegram",
        }
    }
}

fn ruta(carpeta: &Path) -> PathBuf {
    carpeta.join("cuentas.json")
}

/// Las cuentas guardadas. Si no hay fichero: al desarrollar, la de pruebas; si no, ninguna.
pub fn cargar(carpeta: &Path, desarrollo: bool) -> Vec<CuentaGuardada> {
    match std::fs::read_to_string(ruta(carpeta)) {
        Ok(texto) => serde_json::from_str(&texto).unwrap_or_else(|e| {
            eprintln!("[zumby] cuentas.json no es válido ({e}); se ignora");
            Vec::new()
        }),
        Err(_) if desarrollo => {
            vec![CuentaGuardada { id: "fake-1".into(), servicio: Servicio::Pruebas, pausada: false }]
        }
        Err(_) => Vec::new(),
    }
}

pub fn guardar(carpeta: &Path, cuentas: &[CuentaGuardada]) {
    let texto = serde_json::to_string_pretty(cuentas).unwrap_or_default();
    if let Err(e) = std::fs::create_dir_all(carpeta).and_then(|()| std::fs::write(ruta(carpeta), texto)) {
        eprintln!("[zumby] no se pudo guardar cuentas.json: {e}");
    }
}

/// Un id libre para una cuenta nueva del servicio (`tg-1`, `tg-2`…). `ocupado` descarta otros
/// (p. ej. los de una carpeta que se está borrando tras cerrar sesión).
pub fn id_libre(cuentas: &[CuentaGuardada], servicio: Servicio, ocupado: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|n| format!("{}-{n}", servicio.prefijo()))
        .find(|id| cuentas.iter().all(|c| &c.id != id) && !ocupado(id))
        .expect("siempre hay un número libre")
}

/// Cómo arrancar la cuenta. `desactivado`: su servicio está desactivado en Ajustes (empieza en
/// pausa, igual que si la hubiera pausado el usuario).
pub fn descripcion(
    c: &CuentaGuardada,
    carpeta_binarios: &Path,
    mensajes_cada: u64,
    desactivado: bool,
) -> DescripcionCuenta {
    let args = match c.servicio {
        Servicio::Pruebas => vec!["--mensajes-cada".into(), mensajes_cada.to_string()],
        Servicio::Telegram => Vec::new(),
    };
    let binario = carpeta_binarios.join(format!("{}{}", c.servicio.binario(), std::env::consts::EXE_SUFFIX));
    DescripcionCuenta { id: c.id.clone(), binario, args, pausada: c.pausada || desactivado }
}

/// Nombre del servicio de la cuenta ("Telegram").
pub fn servicio(cuenta: &str) -> &'static str {
    match cuenta.split('-').next() {
        Some("fake") => "Pruebas",
        Some("tg") => "Telegram",
        _ => "Cuenta",
    }
}

/// Nombre de la cuenta para mostrar: el servicio y, desde la segunda cuenta de un servicio, su
/// número ("Telegram", "Telegram 2"). TODO: el nombre que elija el usuario al vincularla
/// (VincularCuenta.dc.html: "Personal", "Trabajo"…).
pub fn nombre(cuenta: &str) -> String {
    match cuenta.rsplit_once('-').and_then(|(_, n)| n.parse::<u32>().ok()) {
        Some(n) if n > 1 => format!("{} {n}", servicio(cuenta)),
        _ => servicio(cuenta).to_string(),
    }
}

/// Etiqueta de la cuenta (texto y color, §5). Saldrá de los ajustes (WA·P, WA·T…).
pub fn etiqueta(cuenta: &str) -> (&'static str, Color) {
    match cuenta.split('-').next() {
        Some("fake") => ("FAKE", Color::from_rgb_u8(0x7a, 0x87, 0x97)),
        Some("tg") => ("TG", Color::from_rgb_u8(0x1a, 0x6f, 0xb5)),
        _ => ("", Color::from_rgb_u8(0, 0, 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_libres_y_etiquetas() {
        let mut cuentas = vec![CuentaGuardada { id: "fake-1".into(), servicio: Servicio::Pruebas, pausada: false }];
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |_| false), "tg-1");
        cuentas.push(CuentaGuardada { id: "tg-1".into(), servicio: Servicio::Telegram, pausada: true });
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |_| false), "tg-2");
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |id| id == "tg-2"), "tg-3");
        assert_eq!(etiqueta("tg-2").0, "TG");
        assert_eq!(nombre("fake-1"), "Pruebas");
        assert_eq!(nombre("tg-2"), "Telegram 2");
        assert_eq!(servicio("tg-2"), "Telegram");
        let json = serde_json::to_string(&cuentas).unwrap();
        assert!(json.contains(r#""servicio":"telegram","pausada":true"#));
        assert!(!json.contains(r#""servicio":"pruebas","pausada""#));
        let leidas: Vec<CuentaGuardada> = serde_json::from_str(r#"[{"id":"tg-1","servicio":"telegram"}]"#).unwrap();
        assert!(!leidas[0].pausada);
    }
}
