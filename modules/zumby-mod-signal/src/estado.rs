//! Lo que el módulo recuerda además de la base de presage: hasta dónde se ha leído cada chat y qué
//! mensajes temporales están contando. Va en `estado.bin`, cifrado con la clave del núcleo (con
//! quién hablas y cuándo también es privado).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use presage::libsignal_service::prelude::Uuid;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Datos {
    /// Nombre propio, para no esperar a la red al arrancar.
    pub nombre: Option<String>,
    /// Por chat, la marca de tiempo del último mensaje recibido que está leído.
    pub leidos: BTreeMap<String, u64>,
    pub caducan: Vec<Caduca>,
    /// La clave del historial que está subiendo el móvil, hasta que se importa.
    pub historial: Option<[u8; 32]>,
    /// Con qué versión de las marcas de los contactos se leyeron ([`crate::MARCAS_CONTACTOS`]).
    pub marcas_contactos: u32,
    /// Los votos de las encuestas del historial (los demás son mensajes de la base), por
    /// `convertir::origen`.
    pub encuestas: BTreeMap<String, Encuesta>,
    /// Tus estados de las últimas 24 horas, por su marca de tiempo.
    pub publicados: BTreeMap<u64, Publicado>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Publicado {
    /// A quién ha llegado: hay que decírselo si se elimina.
    pub para: Vec<Uuid>,
    /// Quién lo ha visto y cuándo (milisegundos).
    pub vistos: Vec<(Uuid, u64)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Encuesta {
    pub cerrada: bool,
    /// Quién, cuántas veces ha votado y las opciones de la última.
    pub votos: Vec<(Uuid, u32, Vec<u32>)>,
}

/// Un mensaje temporal que ya está contando.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Caduca {
    pub chat: String,
    pub mensaje: u64,
    /// Cuándo desaparece (milisegundos).
    pub cuando: u64,
}

pub struct Estado {
    fichero: PathBuf,
    cifrador: Aes256Gcm,
    pub datos: Datos,
}

const NONCE: usize = 12;

impl Estado {
    pub fn abrir(carpeta: &Path, clave: &str) -> Self {
        let resumen = Sha256::new().chain_update("zumby-signal-estado").chain_update(clave).finalize();
        let cifrador = Aes256Gcm::new_from_slice(&resumen).expect("SHA-256 da 32 bytes");
        let fichero = carpeta.join("estado.bin");
        let datos = match std::fs::read(&fichero) {
            Ok(bytes) => descifrar(&cifrador, &bytes).unwrap_or_else(|| {
                eprintln!("[mod-signal] estado.bin no se puede leer; se empieza de cero");
                Datos::default()
            }),
            Err(_) => Datos::default(),
        };
        Self { fichero, cifrador, datos }
    }

    pub fn guardar(&self) {
        if let Err(e) = self.escribir() {
            eprintln!("[mod-signal] no se pudo guardar el estado: {e}");
        }
    }

    fn escribir(&self) -> io::Result<()> {
        let nonce: [u8; NONCE] = rand::random();
        let texto = serde_json::to_vec(&self.datos)?;
        let cifrado =
            self.cifrador.encrypt(&Nonce::from(nonce), texto.as_slice()).map_err(|_| io::Error::other("cifrado"))?;
        // Primero a un fichero aparte: si se corta a medias, queda el anterior.
        let nuevo = self.fichero.with_extension("nuevo");
        std::fs::write(&nuevo, [&nonce[..], &cifrado].concat())?;
        std::fs::rename(nuevo, &self.fichero)
    }
}

fn descifrar(cifrador: &Aes256Gcm, bytes: &[u8]) -> Option<Datos> {
    let (nonce, cifrado) = bytes.split_first_chunk::<NONCE>()?;
    let texto = cifrador.decrypt(&Nonce::from(*nonce), cifrado).ok()?;
    serde_json::from_slice(&texto).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_guarda_cifrado() {
        let carpeta = std::env::temp_dir().join(format!("zumby-signal-estado-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let mut e = Estado::abrir(&carpeta, "clave");
        assert_eq!(e.datos, Datos::default());
        e.datos.leidos.insert("chat-secreto".into(), 7);
        e.datos.caducan.push(Caduca { chat: "chat-secreto".into(), mensaje: 7, cuando: 9 });
        e.guardar();
        let bytes = std::fs::read(carpeta.join("estado.bin")).unwrap();
        assert!(!bytes.windows(7).any(|v| v == b"secreto"));
        assert_eq!(Estado::abrir(&carpeta, "clave").datos, e.datos);
        // Con otra clave no se lee.
        assert_eq!(Estado::abrir(&carpeta, "otra").datos, Datos::default());
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
