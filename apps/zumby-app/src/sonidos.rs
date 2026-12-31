//! Qué sonido suena con cada cosa (Ajustes › Notificaciones › Sonidos).
//!
//! Tres momentos: un mensaje con aviso, un mensaje en una conversación abierta delante y un
//! zumbido. Cada uno suena con uno de los sonidos incluidos (propios, sintetizados con ffmpeg; no
//! los de MSN, §12), con uno que haya añadido el usuario o con ninguno.
//!
//! En las preferencias se guarda el id: el de un incluido (`campanita`), `ninguno` o
//! `propio:<fichero>` para los de `<datos>/sonidos/`. Vacío es el de por defecto.

use std::path::{Path, PathBuf};
use std::time::Duration;
use zumby_i18n::{marca, t};

/// Los sonidos que vienen con la app: (id, nombre, WAV).
pub const INCLUIDOS: &[(&str, &str, &[u8])] = &[
    ("dos-notas", marca!("Dos notas"), include_bytes!("../../../assets/sonidos/dos-notas.wav")),
    ("campanita", marca!("Campanita"), include_bytes!("../../../assets/sonidos/campanita.wav")),
    ("gota", marca!("Gota"), include_bytes!("../../../assets/sonidos/gota.wav")),
    ("suave", marca!("Suave"), include_bytes!("../../../assets/sonidos/suave.wav")),
    ("tic", marca!("Tic"), include_bytes!("../../../assets/sonidos/tic.wav")),
    ("zumbido", marca!("Zumbido"), include_bytes!("../../../assets/sonidos/zumbido.wav")),
];

pub const NINGUNO: &str = "ninguno";
const PROPIO: &str = "propio:";

/// Lo más que puede ocupar y durar un sonido añadido.
const MAX_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_DURACION: Duration = Duration::from_secs(10);
/// Formatos que sabe decodificar la app (rodio con symphonia).
pub const EXTENSIONES: &[&str] = &["wav", "mp3", "ogg", "flac"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evento {
    /// Mensaje nuevo con aviso (la conversación no está delante).
    Aviso,
    /// Mensaje nuevo en la conversación que tienes abierta delante.
    Chat,
    Zumbido,
}

impl Evento {
    pub fn de(clave: &str) -> Option<Self> {
        match clave {
            "aviso" => Some(Self::Aviso),
            "chat" => Some(Self::Chat),
            "zumbido" => Some(Self::Zumbido),
            _ => None,
        }
    }

    pub fn por_defecto(self) -> &'static str {
        match self {
            Self::Aviso => "dos-notas",
            Self::Chat => "suave",
            Self::Zumbido => "zumbido",
        }
    }
}

/// Qué hay que reproducir.
#[derive(Debug, PartialEq)]
pub enum Fuente {
    Incluido(&'static [u8]),
    Fichero(PathBuf),
}

pub fn carpeta(datos: &Path) -> PathBuf {
    datos.join("sonidos")
}

/// El sonido elegido (`valor`, de las preferencias) para `evento`. `None`: sin sonido.
pub fn fuente(valor: &str, evento: Evento, datos: &Path) -> Option<Fuente> {
    let valor = if valor.is_empty() { evento.por_defecto() } else { valor };
    if valor == NINGUNO {
        return None;
    }
    if let Some(fichero) = valor.strip_prefix(PROPIO) {
        let ruta = carpeta(datos).join(fichero);
        // Si lo han borrado de la carpeta, el de por defecto.
        return if ruta.is_file() { Some(Fuente::Fichero(ruta)) } else { fuente("", evento, datos) };
    }
    let wav = INCLUIDOS
        .iter()
        .find(|(id, ..)| *id == valor)
        .or_else(|| INCLUIDOS.iter().find(|(id, ..)| *id == evento.por_defecto()))?;
    Some(Fuente::Incluido(wav.2))
}

/// Los sonidos añadidos por el usuario (nombres de fichero), en orden.
pub fn propios(datos: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(carpeta(datos))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| EXTENSIONES.iter().any(|x| n.to_lowercase().ends_with(&format!(".{x}"))))
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// Las opciones de la lista: (valor, nombre). Primero «Sin sonido», luego los incluidos y los
/// propios.
pub fn opciones(datos: &Path) -> Vec<(String, String)> {
    let mut v = vec![(NINGUNO.to_string(), t!("Sin sonido").to_string())];
    v.extend(INCLUIDOS.iter().map(|(id, nombre, _)| (id.to_string(), zumby_i18n::t(nombre).to_string())));
    v.extend(propios(datos).into_iter().map(|f| (format!("{PROPIO}{f}"), nombre_propio(&f))));
    v
}

/// "Mi sonido.mp3" → "Mi sonido (tuyo)".
fn nombre_propio(fichero: &str) -> String {
    let base = Path::new(fichero).file_stem().map_or(fichero.into(), |s| s.to_string_lossy().into_owned());
    t!("{base} (tuyo)")
}

/// El valor que hay que marcar en la lista para lo guardado (vacío o un propio que ya no está:
/// el de por defecto).
pub fn valor_efectivo(valor: &str, evento: Evento, datos: &Path) -> String {
    if valor.is_empty() {
        return evento.por_defecto().into();
    }
    match valor.strip_prefix(PROPIO) {
        Some(f) if !carpeta(datos).join(f).is_file() => evento.por_defecto().into(),
        _ => valor.into(),
    }
}

pub fn es_propio(valor: &str) -> bool {
    valor.starts_with(PROPIO)
}

/// Copia un sonido del usuario a `<datos>/sonidos/` y devuelve su valor (`propio:<fichero>`).
/// Comprueba el formato, el tamaño y la duración, y que se pueda decodificar.
pub fn importar(datos: &Path, origen: &Path) -> Result<String, String> {
    let extension = origen.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !EXTENSIONES.contains(&extension.as_str()) {
        return Err(t!("Formato no admitido: usa WAV, MP3, OGG o FLAC.").into());
    }
    let tamano = std::fs::metadata(origen).map_err(|e| t!("No se puede leer el fichero: {e}"))?.len();
    if tamano > MAX_BYTES {
        return Err(t!("El sonido ocupa más de 2 MB.").into());
    }
    let bytes = std::fs::read(origen).map_err(|e| t!("No se puede leer el fichero: {e}"))?;
    comprobar(bytes)?;

    let destino = carpeta(datos);
    std::fs::create_dir_all(&destino).map_err(|e| t!("No se pudo crear la carpeta de sonidos: {e}"))?;
    let base = origen.file_stem().map_or("sonido".into(), |s| s.to_string_lossy().into_owned());
    let base: String = base.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '\0')).collect();
    let nombre = (1..)
        .map(|n| if n == 1 { format!("{base}.{extension}") } else { format!("{base} {n}.{extension}") })
        .find(|n| !destino.join(n).exists())
        .expect("siempre hay un nombre libre");
    std::fs::copy(origen, destino.join(&nombre)).map_err(|e| t!("No se pudo copiar el sonido: {e}"))?;
    Ok(format!("{PROPIO}{nombre}"))
}

/// Que se pueda decodificar y no dure más de la cuenta.
fn comprobar(bytes: Vec<u8>) -> Result<(), String> {
    use rodio::Source;
    let fuente = rodio::Decoder::new(std::io::Cursor::new(bytes))
        .map_err(|_| t!("No se puede reproducir ese fichero.").to_string())?;
    match fuente.total_duration() {
        Some(d) if d > MAX_DURACION => Err(t!("El sonido dura más de 10 segundos.").into()),
        _ => Ok(()),
    }
}

/// Borra un sonido propio (`propio:<fichero>`).
pub fn quitar(datos: &Path, valor: &str) {
    let Some(f) = valor.strip_prefix(PROPIO) else { return };
    // Solo dentro de la carpeta de sonidos.
    if f.contains(['/', '\\']) || f.starts_with('.') {
        return;
    }
    if let Err(e) = std::fs::remove_file(carpeta(datos).join(f)) {
        eprintln!("[zumby] no se pudo borrar el sonido {f}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carpeta_prueba(nombre: &str) -> PathBuf {
        let c = std::env::temp_dir().join(format!("zumby-sonidos-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&c);
        std::fs::create_dir_all(&c).unwrap();
        c
    }

    #[test]
    fn eleccion_por_defecto_ninguno_e_incluidos() {
        let datos = carpeta_prueba("eleccion");
        let zumbido = INCLUIDOS.iter().find(|s| s.0 == "zumbido").unwrap().2;
        assert_eq!(fuente("", Evento::Zumbido, &datos), Some(Fuente::Incluido(zumbido)));
        assert_eq!(fuente(NINGUNO, Evento::Chat, &datos), None);
        let gota = INCLUIDOS.iter().find(|s| s.0 == "gota").unwrap().2;
        assert_eq!(fuente("gota", Evento::Aviso, &datos), Some(Fuente::Incluido(gota)));
        // Un propio que ya no está: el de por defecto.
        let suave = INCLUIDOS.iter().find(|s| s.0 == "suave").unwrap().2;
        assert_eq!(fuente("propio:no-esta.wav", Evento::Chat, &datos), Some(Fuente::Incluido(suave)));
        assert_eq!(valor_efectivo("propio:no-esta.wav", Evento::Chat, &datos), "suave");
        assert_eq!(opciones(&datos)[0].1, "Sin sonido");
        assert_eq!(opciones(&datos).len(), 1 + INCLUIDOS.len());
    }

    #[test]
    fn importar_comprueba_y_copia() {
        let datos = carpeta_prueba("importar");
        let origen = datos.join("mio.wav");
        std::fs::write(&origen, INCLUIDOS[0].2).unwrap();
        let valor = importar(&datos, &origen).unwrap();
        assert_eq!(valor, "propio:mio.wav");
        assert_eq!(importar(&datos, &origen).unwrap(), "propio:mio 2.wav");
        assert_eq!(propios(&datos), ["mio 2.wav", "mio.wav"]);
        assert!(opciones(&datos).iter().any(|(v, n)| v == "propio:mio.wav" && n == "mio (tuyo)"));
        assert!(matches!(fuente(&valor, Evento::Aviso, &datos), Some(Fuente::Fichero(_))));

        // Ni otros formatos ni ficheros que no son audio.
        let texto = datos.join("nota.txt");
        std::fs::write(&texto, "hola").unwrap();
        assert!(importar(&datos, &texto).is_err());
        let falso = datos.join("falso.mp3");
        std::fs::write(&falso, "esto no es un mp3").unwrap();
        assert!(importar(&datos, &falso).is_err());

        quitar(&datos, &valor);
        assert_eq!(propios(&datos), ["mio 2.wav"]);
        quitar(&datos, "propio:../mio.wav");
        assert!(origen.exists(), "no se borra nada fuera de la carpeta de sonidos");
    }
}
