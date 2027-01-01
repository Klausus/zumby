//! La clave de cifrado de los datos (CLAUDE.md §3).
//!
//! - Una clave aleatoria de 256 bits por instalación. Cifra las bases del core (SQLCipher) y,
//!   más adelante, los almacenes de las librerías (TDLib tiene `database_encryption_key`).
//! - Se guarda en el **llavero del sistema** (Llavero de macOS, Administrador de credenciales de
//!   Windows, Secret Service en Linux). El llavero solo guarda la clave, nunca la sesión.
//! - macOS solo deja leer una entrada a la app que la creó, y sin certificado de Apple cada versión
//!   es para él **otra app**. Por eso cada versión tiene su propia entrada: la que se va le pasa la
//!   clave a la nueva (`guardar_en_llavero`) al actualizar. `llavero.json`, en la carpeta de datos,
//!   dice cuál es la de ahora.
//! - Al desarrollar se puede guardar en un fichero (`de_fichero`): con firma *ad hoc*, macOS
//!   vuelve a pedir permiso para leer el llavero cada vez que cambia el binario (§16), es decir,
//!   en cada compilación.

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Servicio y cuenta de la entrada del llavero.
const SERVICIO: &str = "dev.klausus.zumby";
/// La entrada de la 0.1.0, que no tenía `llavero.json`.
const ENTRADA: &str = "clave-datos";
const DONDE: &str = "llavero.json";

/// Qué entrada del llavero es la de esta carpeta de datos, y qué versión la creó.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Donde {
    entrada: String,
    version: String,
}

impl Donde {
    pub fn leer(datos: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(datos.join(DONDE)).ok()?).ok()
    }

    pub fn escribir(&self, datos: &Path) -> std::io::Result<()> {
        let nueva = datos.join(format!("{DONDE}.nuevo"));
        std::fs::write(&nueva, serde_json::to_vec(self)?)?;
        std::fs::rename(nueva, datos.join(DONDE))
    }

    pub fn entrada(&self) -> &str {
        &self.entrada
    }

    /// Borra una entrada que ya no es la de esos datos. La de ahora, nunca: no se podrían abrir.
    pub fn olvidar(datos: &Path, entrada: &str) -> Result<(), ClaveError> {
        match Self::leer(datos) {
            Some(d) if d.entrada != entrada => {
                Self { entrada: entrada.into(), version: String::new() }.borrar_entrada()
            }
            _ => Err(ClaveError::NoValida),
        }
    }

    /// Borra la entrada. Solo puede la versión que la creó.
    pub fn borrar_entrada(&self) -> Result<(), ClaveError> {
        Ok(keyring::Entry::new(SERVICIO, &self.entrada)?.delete_credential()?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClaveError {
    #[error("no se puede usar el llavero del sistema: {0}")]
    Llavero(#[from] keyring::Error),
    #[error("no se pudo generar una clave aleatoria: {0}")]
    Aleatorio(String),
    #[error("la clave de los datos no está en el llavero")]
    NoEsta,
    #[error("la clave guardada no es válida")]
    NoValida,
    #[error("no se pudo leer o guardar la clave: {0}")]
    Fichero(#[from] std::io::Error),
}

/// Clave de 256 bits. No se muestra nunca (ni en `Debug`).
#[derive(Clone, PartialEq, Eq)]
pub struct Clave([u8; 32]);

impl fmt::Debug for Clave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clave(…)")
    }
}

impl Clave {
    pub fn generar() -> Result<Self, ClaveError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| ClaveError::Aleatorio(e.to_string()))?;
        Ok(Self(bytes))
    }

    /// En hexadecimal (64 caracteres), como la pide SQLCipher.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn desde_hex(texto: &str) -> Result<Self, ClaveError> {
        let texto = texto.trim();
        if texto.len() != 64 || !texto.is_ascii() {
            return Err(ClaveError::NoValida);
        }
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&texto[i * 2..i * 2 + 2], 16).map_err(|_| ClaveError::NoValida)?;
        }
        Ok(Self(bytes))
    }

    /// La clave del llavero del sistema. Si no hay ninguna y tampoco datos, la genera y la guarda.
    ///
    /// Si la entrada es de otra versión (se ha actualizado a mano), macOS habrá preguntado al leerla:
    /// se guarda en una propia para que no vuelva a hacerlo. La otra se queda, que borrarla también lo
    /// preguntaría.
    pub fn del_llavero(datos: &Path, version: &str) -> Result<Self, ClaveError> {
        let donde = Donde::leer(datos);
        let entrada = donde.as_ref().map_or(ENTRADA, |d| &d.entrada);
        match keyring::Entry::new(SERVICIO, entrada)?.get_password() {
            Ok(hex) => {
                let clave = Self::desde_hex(&hex)?;
                if donde.is_none_or(|d| d.version != version)
                    && let Err(e) = clave.guardar_en_llavero(datos, version)
                {
                    eprintln!("[zumby] la clave sigue en la entrada de otra versión: {e}");
                }
                Ok(clave)
            }
            // Con una clave nueva, los datos que ya hay no se podrían abrir.
            Err(keyring::Error::NoEntry) if hay_datos(datos) => Err(ClaveError::NoEsta),
            Err(keyring::Error::NoEntry) => {
                let clave = Self::generar()?;
                clave.guardar_en_llavero(datos, version)?;
                Ok(clave)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// La guarda en una entrada nueva, de quien llama, y la apunta como la de esos datos.
    pub fn guardar_en_llavero(&self, datos: &Path, version: &str) -> Result<(), ClaveError> {
        let mut azar = [0u8; 4];
        getrandom::fill(&mut azar).map_err(|e| ClaveError::Aleatorio(e.to_string()))?;
        let donde = Donde {
            entrada: format!("{ENTRADA}-{version}-{:08x}", u32::from_ne_bytes(azar)),
            version: version.to_string(),
        };
        let entrada = keyring::Entry::new(SERVICIO, &donde.entrada)?;
        entrada.set_password(&self.hex())?;
        if Self::desde_hex(&entrada.get_password()?)? != *self {
            return Err(ClaveError::NoValida);
        }
        std::fs::create_dir_all(datos)?;
        Ok(donde.escribir(datos)?)
    }

    /// Solo para desarrollar: la clave en un fichero legible solo por el usuario. Si no existe,
    /// la genera y lo crea.
    pub fn de_fichero(ruta: &Path) -> Result<Self, ClaveError> {
        match std::fs::read_to_string(ruta) {
            Ok(hex) => Self::desde_hex(&hex),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let clave = Self::generar()?;
                if let Some(carpeta) = ruta.parent() {
                    std::fs::create_dir_all(carpeta)?;
                }
                escribir_privado(ruta, &clave.hex())?;
                Ok(clave)
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// ¿Hay alguna base que necesite la clave?
fn hay_datos(datos: &Path) -> bool {
    std::fs::read_dir(datos.join("cuentas")).is_ok_and(|c| c.flatten().any(|c| c.path().join("zumby.sqlite").exists()))
}

#[cfg(unix)]
fn escribir_privado(ruta: &Path, texto: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(ruta)?;
    f.write_all(texto.as_bytes())
}

#[cfg(not(unix))]
fn escribir_privado(ruta: &Path, texto: &str) -> std::io::Result<()> {
    std::fs::write(ruta, texto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_ida_y_vuelta_y_no_se_muestra() {
        let clave = Clave::generar().unwrap();
        assert_eq!(clave.hex().len(), 64);
        assert_eq!(Clave::desde_hex(&clave.hex()).unwrap(), clave);
        assert_ne!(Clave::generar().unwrap(), clave);
        assert_eq!(format!("{clave:?}"), "Clave(…)");
        assert!(Clave::desde_hex("corta").is_err());
        assert!(Clave::desde_hex(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn fichero_se_crea_una_vez_y_es_privado() {
        let ruta = std::env::temp_dir().join(format!("zumby-clave-{}", std::process::id()));
        let _ = std::fs::remove_file(&ruta);
        let primera = Clave::de_fichero(&ruta).unwrap();
        assert_eq!(Clave::de_fichero(&ruta).unwrap(), primera);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_file(&ruta).unwrap();
    }

    /// Usa el llavero de verdad (con entradas de prueba que borra al acabar). No se ejecuta
    /// por defecto: `cargo test -p zumby-core -- --ignored llavero`.
    #[test]
    #[ignore]
    fn llavero_real() {
        let datos = std::env::temp_dir().join(format!("zumby-llavero-{}", std::process::id()));
        // Sin `llavero.json` miraría la entrada de la app instalada.
        std::fs::create_dir_all(&datos).unwrap();
        Donde { entrada: "prueba-que-no-existe".into(), version: "0.0.1".into() }.escribir(&datos).unwrap();
        let primera = Clave::del_llavero(&datos, "0.0.1").unwrap();
        let uno = Donde::leer(&datos).unwrap();
        assert_eq!(Clave::del_llavero(&datos, "0.0.1").unwrap(), primera);
        assert_eq!(Donde::leer(&datos).unwrap().entrada, uno.entrada, "la misma versión no cambia de entrada");
        // Otra versión: la misma clave en su propia entrada.
        assert_eq!(Clave::del_llavero(&datos, "0.0.2").unwrap(), primera);
        let dos = Donde::leer(&datos).unwrap();
        assert_ne!(dos.entrada, uno.entrada);
        assert!(Donde::olvidar(&datos, dos.entrada()).is_err(), "la de ahora no se borra");
        Donde::olvidar(&datos, uno.entrada()).unwrap();
        // Sin la entrada y con datos no se inventa otra clave.
        dos.borrar_entrada().unwrap();
        std::fs::create_dir_all(datos.join("cuentas/tg-1")).unwrap();
        std::fs::write(datos.join("cuentas/tg-1/zumby.sqlite"), b"").unwrap();
        assert!(matches!(Clave::del_llavero(&datos, "0.0.2"), Err(ClaveError::NoEsta)));
        std::fs::remove_dir_all(&datos).unwrap();
    }
}
