//! Actualizaciones de Zumby (CLAUDE.md §16): buscarlas, comprobarlas y descargarlas. Sin interfaz;
//! instalarlas es cosa de la app.
//!
//! **Tres condiciones, las tres obligatorias, también al buscar a mano:**
//! 1. La versión es **más nueva** que la instalada.
//! 2. La **firma es válida**: `actualizacion.json` va firmado con nuestra clave (minisign) y lleva la
//!    suma SHA-256 y el tamaño del fichero.
//! 3. El fichero viene del **repositorio oficial**: la dirección la construye la app con la versión
//!    (nunca se lee del fichero firmado) y solo se siguen las redirecciones a donde GitHub guarda los
//!    ficheros de las releases.
//!
//! No hay forma de saltárselas: [`Nueva`] solo se consigue con [`buscar`], y [`Descargada`], con
//! [`Nueva::descargar`].

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

/// El repositorio oficial.
pub const REPOSITORIO: &str = "Klausus/zumby";
/// Nuestra clave pública. La privada no está en el repositorio.
const CLAVE: &str = include_str!("../clave.pub");
/// Donde GitHub guarda los ficheros de las releases.
const ALMACENES: &[&str] = &["release-assets.githubusercontent.com", "objects.githubusercontent.com"];
const MANIFIESTO: &str = "actualizacion.json";
const MAX_MANIFIESTO: u64 = 256 << 10;
const MAX_FICHERO: u64 = 500 << 20;
const REDIRECCIONES: usize = 4;
/// Genérico: no dice la versión ni nada de quien la usa.
const AGENTE: &str = "Mozilla/5.0 (compatible; Updater/1.0)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No se pudo llegar al servidor, o no contestó bien.
    Red(String),
    /// Lo publicado no lleva nuestra firma, o no es lo que se firmó.
    Firma(String),
    /// Lleva a un sitio que no es el repositorio oficial.
    Origen(String),
    /// No se pudo guardar en el disco.
    Disco(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Red(e) => write!(f, "red: {e}"),
            Self::Firma(e) => write!(f, "firma: {e}"),
            Self::Origen(e) => write!(f, "origen: {e}"),
            Self::Disco(e) => write!(f, "disco: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// `1.2.3`, y nada más: con ella se construye la dirección del fichero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn leer(texto: &str) -> Option<Self> {
        let mut partes = texto.split('.').map(|p| p.parse::<u32>().ok());
        let v = Self(partes.next()??, partes.next()??, partes.next()??);
        // Ni `01.2.3`, ni `+1.2.3`, ni una cuarta parte.
        (partes.next().is_none() && v.to_string() == texto).then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// `actualizacion.json`.
#[derive(Debug, Deserialize)]
struct Manifiesto {
    version: String,
    /// Por idioma ("es", "en"), una línea por novedad.
    #[serde(default)]
    novedades: BTreeMap<String, Vec<String>>,
    /// Por sistema ("macos-arm64"). Si falta el nuestro, para él no hay actualización.
    ficheros: BTreeMap<String, Fichero>,
}

#[derive(Debug, Clone, Deserialize)]
struct Fichero {
    tamano: u64,
    sha256: String,
    /// La versión mínima del sistema ("13.0").
    #[serde(default)]
    sistema_minimo: String,
}

/// De dónde se baja y con qué clave se comprueba.
#[derive(Clone)]
pub struct Origen {
    base: Url,
    clave: String,
    oficial: bool,
}

impl Origen {
    pub fn oficial() -> Self {
        let base = Url::parse(&format!("https://github.com/{REPOSITORIO}/releases/")).expect("dirección fija");
        Self { base, clave: CLAVE.trim().into(), oficial: true }
    }

    /// Un servidor de este equipo y otra clave.
    #[cfg(any(test, feature = "pruebas"))]
    pub fn de_pruebas(base: &str, clave: &str) -> Self {
        let base = Url::parse(base).expect("dirección de pruebas");
        assert_eq!(base.host_str(), Some("127.0.0.1"));
        Self { base, clave: clave.into(), oficial: false }
    }

    fn manifiesto(&self) -> Url {
        self.base.join(&format!("latest/download/{MANIFIESTO}")).expect("dirección fija")
    }

    fn fichero(&self, version: Version, nombre: &str) -> Url {
        self.base.join(&format!("download/v{version}/{nombre}")).expect("dirección fija")
    }

    /// ¿Se puede bajar algo de aquí?
    fn admite(&self, url: &Url) -> bool {
        if !self.oficial {
            return url.origin() == self.base.origin();
        }
        let servidor = url.host_str().unwrap_or("");
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && (ALMACENES.contains(&servidor)
                || (servidor == "github.com" && url.path().starts_with(self.base.path()) && !url.path().contains("%")))
    }

    /// Pide `url` siguiendo las redirecciones una a una, mirando a dónde lleva cada una.
    fn pedir(&self, mut url: Url) -> Result<ureq::Body, Error> {
        let agente: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .https_only(self.oficial)
            .user_agent(AGENTE)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .build()
            .into();
        for _ in 0..=REDIRECCIONES {
            if !self.admite(&url) {
                return Err(Error::Origen(url.host_str().unwrap_or("?").into()));
            }
            let r = agente.get(url.as_str()).call().map_err(|e| Error::Red(e.to_string()))?;
            if r.status().is_redirection() {
                let a = r.headers().get("location").and_then(|l| l.to_str().ok());
                url = a.and_then(|a| url.join(a).ok()).ok_or_else(|| Error::Red("redirección sin destino".into()))?;
            } else if r.status().is_success() {
                return Ok(r.into_body());
            } else {
                return Err(Error::Red(r.status().to_string()));
            }
        }
        Err(Error::Red("demasiadas redirecciones".into()))
    }

    fn pedir_pequeno(&self, url: Url) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        let leidos = self.pedir(url)?.into_reader().take(MAX_MANIFIESTO + 1).read_to_end(&mut bytes);
        match leidos.map_err(|e| Error::Red(e.to_string()))? as u64 {
            n if n > MAX_MANIFIESTO => Err(Error::Firma("fichero demasiado grande".into())),
            _ => Ok(bytes),
        }
    }

    fn comprobar_firma(&self, datos: &[u8], firma: &[u8]) -> Result<(), Error> {
        let mal = |e: &dyn fmt::Display| Error::Firma(e.to_string());
        // La clave, con o sin su línea de comentario.
        let clave = self.clave.lines().last().unwrap_or("");
        let clave = PublicKey::from_base64(clave.trim()).map_err(|e| mal(&e))?;
        let firma = std::str::from_utf8(firma).map_err(|e| mal(&e))?;
        let firma = Signature::decode(firma).map_err(|e| mal(&e))?;
        clave.verify(datos, &firma, false).map_err(|e| mal(&e))
    }
}

/// Este equipo.
#[derive(Debug, Clone)]
pub struct Equipo {
    /// La versión instalada.
    pub version: Version,
    /// "macos-arm64".
    pub sistema: String,
    /// La versión del sistema ("15.2"). Vacía si no se sabe.
    pub version_sistema: String,
}

impl Equipo {
    /// Cómo se llama el fichero de esa versión en la release.
    fn nombre_fichero(&self, version: Version) -> String {
        let arquitectura = self.sistema.rsplit('-').next().unwrap_or("");
        format!("Zumby-{version}-{arquitectura}.dmg")
    }
}

/// Una versión más nueva, con la firma comprobada y por descargar.
#[derive(Clone)]
pub struct Nueva {
    pub version: Version,
    pub tamano: u64,
    novedades: BTreeMap<String, Vec<String>>,
    sha256: String,
    nombre: String,
    origen: Origen,
}

impl Nueva {
    /// Las novedades en ese idioma o, si no están, en español.
    pub fn novedades(&self, idioma: &str) -> &[String] {
        self.novedades.get(idioma).or_else(|| self.novedades.get("es")).map_or(&[], Vec::as_slice)
    }

    /// La descarga en `carpeta` y la comprueba. Si ya estaba entera de antes, no la vuelve a bajar.
    /// `avance` recibe los bytes que lleva.
    pub fn descargar(&self, carpeta: &Path, mut avance: impl FnMut(u64)) -> Result<Descargada, Error> {
        let disco = |e: std::io::Error| Error::Disco(e.to_string());
        std::fs::create_dir_all(carpeta).map_err(disco)?;
        let ruta = carpeta.join(&self.nombre);
        let lista = Descargada { nueva: self.clone(), ruta: ruta.clone() };
        if lista.comprobar().is_ok() {
            return Ok(lista);
        }
        let parcial = carpeta.join("descarga.parcial");
        let mut f = std::fs::File::create(&parcial).map_err(disco)?;
        let mut cuerpo = self.origen.pedir(self.origen.fichero(self.version, &self.nombre))?.into_reader();
        let (mut suma, mut llevo, mut trozo) = (Sha256::new(), 0u64, vec![0u8; 128 << 10]);
        loop {
            let n = cuerpo.read(&mut trozo).map_err(|e| Error::Red(e.to_string()))?;
            if n == 0 {
                break;
            }
            llevo += n as u64;
            if llevo > self.tamano {
                return Err(Error::Firma("el fichero es más grande de lo que dice la firma".into()));
            }
            suma.update(&trozo[..n]);
            f.write_all(&trozo[..n]).map_err(disco)?;
            avance(llevo);
        }
        f.sync_all().map_err(disco)?;
        if llevo != self.tamano {
            return Err(Error::Red("la descarga se ha cortado".into()));
        }
        if hex(&suma.finalize()) != self.sha256 {
            let _ = std::fs::remove_file(&parcial);
            return Err(Error::Firma("el fichero no es el que se firmó".into()));
        }
        std::fs::rename(&parcial, &ruta).map_err(disco)?;
        Ok(lista)
    }
}

/// Descargada y comprobada.
#[derive(Clone)]
pub struct Descargada {
    pub nueva: Nueva,
    pub ruta: PathBuf,
}

impl Descargada {
    /// ¿Sigue siendo el fichero que se firmó? Se vuelve a mirar justo antes de instalar.
    pub fn comprobar(&self) -> Result<(), Error> {
        let disco = |e: std::io::Error| Error::Disco(e.to_string());
        let mut f = std::fs::File::open(&self.ruta).map_err(disco)?;
        let (mut suma, mut tamano, mut trozo) = (Sha256::new(), 0u64, vec![0u8; 128 << 10]);
        loop {
            match f.read(&mut trozo).map_err(disco)? {
                0 => break,
                n => {
                    suma.update(&trozo[..n]);
                    tamano += n as u64;
                }
            }
        }
        if tamano != self.nueva.tamano || hex(&suma.finalize()) != self.nueva.sha256 {
            return Err(Error::Firma("el fichero no es el que se firmó".into()));
        }
        Ok(())
    }
}

/// ¿Hay una versión más nueva para este equipo? `None` si no la hay (o pide un sistema más nuevo).
pub fn buscar(origen: &Origen, equipo: &Equipo) -> Result<Option<Nueva>, Error> {
    let url = origen.manifiesto();
    let mut url_firma = url.clone();
    url_firma.set_path(&format!("{}.minisig", url.path()));
    let datos = origen.pedir_pequeno(url)?;
    // La firma, antes de mirar lo que dice.
    origen.comprobar_firma(&datos, &origen.pedir_pequeno(url_firma)?)?;
    elegir(&datos, origen, equipo)
}

/// ¿Lo aceptarían las Zumby instaladas? Lo mira quien publica, antes de hacerlo.
pub fn comprobar_publicado(datos: &[u8], firma: &[u8]) -> Result<Version, Error> {
    let origen = Origen::oficial();
    origen.comprobar_firma(datos, firma)?;
    let antes = Equipo { version: Version(0, 0, 0), sistema: "macos-arm64".into(), version_sistema: String::new() };
    elegir(datos, &origen, &antes)?.map(|n| n.version).ok_or_else(|| Error::Firma("sin fichero para el Mac".into()))
}

fn elegir(datos: &[u8], origen: &Origen, equipo: &Equipo) -> Result<Option<Nueva>, Error> {
    let m: Manifiesto = serde_json::from_slice(datos).map_err(|e| Error::Firma(e.to_string()))?;
    let version = Version::leer(&m.version).ok_or_else(|| Error::Firma(format!("versión {:?}", m.version)))?;
    if version <= equipo.version {
        return Ok(None);
    }
    let Some(f) = m.ficheros.get(&equipo.sistema) else { return Ok(None) };
    if !sistema_vale(&f.sistema_minimo, &equipo.version_sistema) {
        return Ok(None);
    }
    if f.tamano == 0 || f.tamano > MAX_FICHERO || f.sha256.len() != 64 {
        return Err(Error::Firma("tamaño o suma no válidos".into()));
    }
    Ok(Some(Nueva {
        version,
        tamano: f.tamano,
        sha256: f.sha256.to_ascii_lowercase(),
        nombre: equipo.nombre_fichero(version),
        novedades: m.novedades,
        origen: origen.clone(),
    }))
}

fn sistema_vale(minimo: &str, este: &str) -> bool {
    let partes = |v: &str| {
        let mut p = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        (p.next().unwrap_or(0), p.next().unwrap_or(0))
    };
    minimo.is_empty() || este.is_empty() || partes(este) >= partes(minimo)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
