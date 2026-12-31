//! Las cuentas configuradas, en `<datos>/cuentas.json`. Se gestionan en Ajustes › Módulos y
//! cuentas (pausar, cerrar sesión, añadir).
//!
//! El servicio de cada cuenta se ve en el prefijo del id: `fake-1` (módulo de pruebas), `tg-1`,
//! `sg-1`…

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::Color;
use zumby_core::nucleo::DescripcionCuenta;
use zumby_i18n::t;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuentaGuardada {
    pub id: String,
    pub servicio: Servicio,
    /// La pausó el usuario: su módulo no arranca hasta reanudarla.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pausada: bool,
    /// Recién creada y aún sin vincular. Si la app se cierra así, se quita al volver a arrancar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pendiente: bool,
    /// Nombre que le ha puesto el usuario («Personal», «Trabajo»).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nombre: Option<String>,
}

thread_local! {
    /// Nombres puestos por el usuario, por id (lo leen `nombre` y `etiqueta`).
    static NOMBRES: RefCell<HashMap<String, String>> = RefCell::default();
}

/// Apunta los nombres de las cuentas (se llama al cargarlas y al guardarlas).
fn recordar(cuentas: &[CuentaGuardada]) {
    NOMBRES.with(|n| {
        *n.borrow_mut() =
            cuentas.iter().filter_map(|c| Some((c.id.clone(), c.nombre.clone().filter(|n| !n.is_empty())?))).collect();
    });
}

fn nombre_propio(cuenta: &str) -> Option<String> {
    NOMBRES.with(|n| n.borrow().get(cuenta).cloned())
}

/// Un nombre limpio para guardar: sin saltos de línea ni espacios de más, y no muy largo.
pub fn limpiar_nombre(texto: &str) -> Option<String> {
    let limpio: String = texto.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(24).collect();
    let limpio = limpio.trim().to_string();
    (!limpio.is_empty()).then_some(limpio)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Servicio {
    Pruebas,
    Telegram,
    Signal,
}

impl Servicio {
    /// Clave en las preferencias (servicios desactivados).
    pub fn clave(self) -> &'static str {
        match self {
            Self::Pruebas => "pruebas",
            Self::Telegram => "telegram",
            Self::Signal => "signal",
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Self::Pruebas => t!("Pruebas"),
            Self::Telegram => "Telegram",
            Self::Signal => "Signal",
        }
    }

    fn prefijo(self) -> &'static str {
        match self {
            Self::Pruebas => "fake",
            Self::Telegram => "tg",
            Self::Signal => "sg",
        }
    }

    pub fn binario(self) -> &'static str {
        match self {
            Self::Pruebas => "zumby-mod-fake",
            Self::Telegram => "zumby-mod-telegram",
            Self::Signal => "zumby-mod-signal",
        }
    }

    /// El servicio de una clave (`telegram`).
    pub fn de_clave(clave: &str) -> Option<Self> {
        [Self::Pruebas, Self::Telegram, Self::Signal].into_iter().find(|s| s.clave() == clave)
    }

    /// El de una cuenta, por el prefijo de su id.
    pub fn de_cuenta(cuenta: &str) -> Option<Self> {
        let prefijo = cuenta.split('-').next()?;
        [Self::Pruebas, Self::Telegram, Self::Signal].into_iter().find(|s| s.prefijo() == prefijo)
    }

    /// Dónde está su módulo.
    pub fn ruta_binario(self, carpeta: &Path) -> PathBuf {
        carpeta.join(format!("{}{}", self.binario(), std::env::consts::EXE_SUFFIX))
    }

    /// Etiqueta y color (§5).
    pub fn etiqueta(self) -> (&'static str, Color) {
        match self {
            Self::Pruebas => ("FAKE", Color::from_rgb_u8(0x7a, 0x87, 0x97)),
            Self::Telegram => ("TG", Color::from_rgb_u8(0x1a, 0x6f, 0xb5)),
            Self::Signal => ("SG", Color::from_rgb_u8(0x3b, 0x45, 0xfd)),
        }
    }
}

fn ruta(carpeta: &Path) -> PathBuf {
    carpeta.join("cuentas.json")
}

/// Las cuentas guardadas. Si no hay fichero: al desarrollar, la de pruebas; si no, ninguna.
pub fn cargar(carpeta: &Path, desarrollo: bool) -> Vec<CuentaGuardada> {
    let mut cuentas = leer(carpeta, desarrollo);
    // Las que se quedaron a medio vincular no tienen nada que guardar.
    let a_medias: Vec<_> = cuentas.extract_if(.., |c| c.pendiente).collect();
    for c in &a_medias {
        let suya = carpeta.join("cuentas").join(&c.id);
        if Servicio::de_cuenta(&c.id).is_some()
            && suya.is_dir()
            && let Err(e) = std::fs::remove_dir_all(&suya)
        {
            eprintln!("[zumby] no se pudo borrar {}: {e}", suya.display());
        }
    }
    if !a_medias.is_empty() {
        guardar(carpeta, &cuentas);
    }
    recordar(&cuentas);
    cuentas
}

fn leer(carpeta: &Path, desarrollo: bool) -> Vec<CuentaGuardada> {
    match std::fs::read_to_string(ruta(carpeta)) {
        Ok(texto) => serde_json::from_str(&texto).unwrap_or_else(|e| {
            eprintln!("[zumby] cuentas.json no es válido ({e}); se ignora");
            Vec::new()
        }),
        Err(_) if desarrollo => {
            vec![CuentaGuardada {
                id: "fake-1".into(),
                servicio: Servicio::Pruebas,
                pausada: false,
                pendiente: false,
                nombre: None,
            }]
        }
        Err(_) => Vec::new(),
    }
}

pub fn guardar(carpeta: &Path, cuentas: &[CuentaGuardada]) {
    recordar(cuentas);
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
        Servicio::Telegram | Servicio::Signal => Vec::new(),
    };
    DescripcionCuenta {
        id: c.id.clone(),
        binario: c.servicio.ruta_binario(carpeta_binarios),
        args,
        pausada: c.pausada || desactivado,
    }
}

/// Nombre del servicio de la cuenta ("Telegram").
pub fn servicio(cuenta: &str) -> &'static str {
    Servicio::de_cuenta(cuenta).map_or(t!("Cuenta"), Servicio::nombre)
}

/// Nombre de la cuenta para mostrar: el servicio y el nombre que le haya puesto el usuario
/// ("Telegram · Trabajo") o, si no tiene, desde la segunda cuenta de un servicio, su número
/// ("Telegram", "Telegram 2").
pub fn nombre(cuenta: &str) -> String {
    if let Some(propio) = nombre_propio(cuenta) {
        return format!("{} · {propio}", servicio(cuenta));
    }
    match cuenta.rsplit_once('-').and_then(|(_, n)| n.parse::<u32>().ok()) {
        Some(n) if n > 1 => format!("{} {n}", servicio(cuenta)),
        _ => servicio(cuenta).to_string(),
    }
}

/// Etiqueta de la cuenta (texto y color, §5): la del servicio y, si el usuario le ha puesto
/// nombre, su inicial ("TG·T", como WA·P y WA·T en los mockups).
pub fn etiqueta(cuenta: &str) -> (String, Color) {
    let (base, color) = Servicio::de_cuenta(cuenta).map_or(("", Color::from_rgb_u8(0, 0, 0)), Servicio::etiqueta);
    let inicial = nombre_propio(cuenta).and_then(|n| n.chars().find(|c| c.is_alphanumeric()));
    match inicial {
        Some(i) => (format!("{base}·{}", i.to_uppercase()), color),
        None => (base.to_string(), color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_libres_y_etiquetas() {
        let mut cuentas = vec![CuentaGuardada {
            id: "fake-1".into(),
            servicio: Servicio::Pruebas,
            pausada: false,
            pendiente: false,
            nombre: None,
        }];
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |_| false), "tg-1");
        cuentas.push(CuentaGuardada {
            id: "tg-1".into(),
            servicio: Servicio::Telegram,
            pausada: true,
            pendiente: false,
            nombre: None,
        });
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |_| false), "tg-2");
        assert_eq!(id_libre(&cuentas, Servicio::Telegram, |id| id == "tg-2"), "tg-3");
        assert_eq!(etiqueta("tg-2").0, "TG");
        assert_eq!(nombre("fake-1"), "Pruebas");
        assert_eq!(nombre("tg-2"), "Telegram 2");
        assert_eq!(servicio("tg-2"), "Telegram");
        assert_eq!((servicio("sg-1"), etiqueta("sg-1").0.as_str()), ("Signal", "SG"));
        assert_eq!(id_libre(&cuentas, Servicio::Signal, |_| false), "sg-1");
        assert_eq!(Servicio::de_clave("signal"), Some(Servicio::Signal));
        let json = serde_json::to_string(&cuentas).unwrap();
        assert!(json.contains(r#""servicio":"telegram","pausada":true"#));
        assert!(!json.contains(r#""servicio":"pruebas","pausada""#));
        let leidas: Vec<CuentaGuardada> = serde_json::from_str(r#"[{"id":"tg-1","servicio":"telegram"}]"#).unwrap();
        assert!(!leidas[0].pausada);

        // Con nombre puesto por el usuario.
        cuentas[1].nombre = limpiar_nombre("  Trabajo\n ");
        recordar(&cuentas);
        assert_eq!(nombre("tg-1"), "Telegram · Trabajo");
        assert_eq!(etiqueta("tg-1").0, "TG·T");
        assert_eq!(etiqueta("fake-1").0, "FAKE");
        assert_eq!(limpiar_nombre("   "), None);
    }

    #[test]
    fn a_medio_vincular() {
        let carpeta = std::env::temp_dir().join(format!("zumby-cuentas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        for id in ["tg-1", "sg-1"] {
            std::fs::create_dir_all(carpeta.join("cuentas").join(id)).unwrap();
        }
        let json = r#"[{"id":"tg-1","servicio":"telegram"},{"id":"sg-1","servicio":"signal","pendiente":true}]"#;
        std::fs::write(ruta(&carpeta), json).unwrap();
        // Se quita con sus datos; las demás, igual que estaban.
        for _ in 0..2 {
            let cuentas = cargar(&carpeta, true);
            assert_eq!(cuentas.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["tg-1"]);
        }
        assert!(carpeta.join("cuentas/tg-1").is_dir() && !carpeta.join("cuentas/sg-1").exists());
        assert!(!std::fs::read_to_string(ruta(&carpeta)).unwrap().contains("pendiente"));
        // Sin ninguna, tampoco sale la de pruebas: toca la bienvenida.
        std::fs::write(ruta(&carpeta), "[]").unwrap();
        assert!(cargar(&carpeta, true).is_empty());
        let _ = std::fs::remove_dir_all(&carpeta);
    }
}
