//! La clave de cifrado de los datos (CLAUDE.md §3).
//!
//! - Una clave aleatoria de 256 bits por instalación. Cifra las bases del core (SQLCipher) y,
//!   más adelante, los almacenes de las librerías (TDLib tiene `database_encryption_key`).
//! - Se guarda en el **llavero del sistema** (Llavero de macOS, Administrador de credenciales de
//!   Windows, Secret Service en Linux). El llavero solo guarda la clave, nunca la sesión.
//! - Al desarrollar se puede guardar en un fichero (`de_fichero`): con firma *ad hoc*, macOS
//!   vuelve a pedir permiso para leer el llavero cada vez que cambia el binario (§16), es decir,
//!   en cada compilación.

use std::fmt;
use std::path::Path;

/// Servicio y cuenta de la entrada del llavero.
const SERVICIO: &str = "dev.klausus.zumby";
const ENTRADA: &str = "clave-datos";

#[derive(Debug, thiserror::Error)]
pub enum ClaveError {
    #[error("no se puede usar el llavero del sistema: {0}")]
    Llavero(#[from] keyring::Error),
    #[error("no se pudo generar una clave aleatoria: {0}")]
    Aleatorio(String),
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

    /// La clave del llavero del sistema. Si no hay ninguna, la genera y la guarda.
    pub fn del_llavero() -> Result<Self, ClaveError> {
        Self::del_llavero_con(SERVICIO, ENTRADA)
    }

    fn del_llavero_con(servicio: &str, entrada: &str) -> Result<Self, ClaveError> {
        let entrada = keyring::Entry::new(servicio, entrada)?;
        match entrada.get_password() {
            Ok(hex) => Self::desde_hex(&hex),
            Err(keyring::Error::NoEntry) => {
                let clave = Self::generar()?;
                entrada.set_password(&clave.hex())?;
                Ok(clave)
            }
            Err(e) => Err(e.into()),
        }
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

    /// Usa el llavero de verdad (con una entrada de prueba que borra al acabar). No se ejecuta
    /// por defecto: `cargo test -p zumby-core -- --ignored llavero`.
    #[test]
    #[ignore]
    fn llavero_real() {
        let entrada = format!("prueba-{}", std::process::id());
        let primera = Clave::del_llavero_con(SERVICIO, &entrada).unwrap();
        assert_eq!(Clave::del_llavero_con(SERVICIO, &entrada).unwrap(), primera);
        keyring::Entry::new(SERVICIO, &entrada).unwrap().delete_credential().unwrap();
    }
}
