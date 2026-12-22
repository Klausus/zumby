//! Vistas previas de enlaces leyendo la web (CLAUDE.md §7).
//!
//! En los servicios en los que la tarjeta la hace **quien envía** (WhatsApp) y en el módulo de
//! pruebas: se descarga la página y se leen sus metadatos (Open Graph, Twitter Cards, `<title>`
//! y el icono). YouTube y TikTok, por su oEmbed. En Telegram no hace falta: la prepara su servidor.
//!
//! **Visitar la web revela tu IP a esa web**, así que solo se hace con los enlaces que envías tú,
//! nunca con los que recibes. Límites: http y https, 8 s por petición, 5 redirecciones, 1 MB de
//! página y 5 MB de imagen, y nada de direcciones de la red local.

mod html;

use std::hash::{Hash, Hasher};
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use url::Url;
use zumby_protocol::{LinkPreview, MediaFile};

const ESPERA: Duration = Duration::from_secs(8);
const REDIRECCIONES: usize = 5;
const MAX_PAGINA: u64 = 1 << 20;
const MAX_IMAGEN: u64 = 5 << 20;
/// Genérico: sin el nombre de la app ni datos de quien la usa.
const AGENTE: &str = "Mozilla/5.0 (compatible; LinkPreview/1.0)";
/// Desde este ancho (y apaisada), la imagen va en grande.
const ANCHO_GRANDE: u32 = 400;

/// Direcciones escritas sin `https://` ni `www.` que cuentan como enlace ("ejemplo.com").
const DOMINIOS: &[&str] = &[
    "com", "net", "org", "es", "cat", "eu", "dev", "io", "app", "info", "me", "tv", "ai", "co", "fr", "de", "uk", "it",
    "pt", "gal", "eus", "be",
];

pub struct Opciones {
    /// Donde se guardan las imágenes.
    pub carpeta: PathBuf,
    /// Permite direcciones locales (solo para los tests).
    pub red_local: bool,
}

/// El primer enlace del texto: dónde está (en bytes) y su dirección completa.
pub fn primer_enlace(texto: &str) -> Option<(Range<usize>, String)> {
    let mut desde = 0;
    for palabra in texto.split_whitespace() {
        let inicio = desde + texto[desde..].find(palabra)?;
        desde = inicio + palabra.len();
        let sin_abrir = palabra.trim_start_matches(['(', '«', '"', '\'', '<', '[', '¿', '¡']);
        let inicio = inicio + palabra.len() - sin_abrir.len();
        let limpia = sin_abrir.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '»', '"', '\'', '>', ']', '…']);
        let minusculas = limpia.to_ascii_lowercase();
        let url = if minusculas.starts_with("https://") || minusculas.starts_with("http://") {
            limpia.to_string()
        } else if minusculas.starts_with("www.") || es_dominio(&minusculas) {
            format!("https://{limpia}")
        } else {
            continue;
        };
        if Url::parse(&url).is_ok_and(|u| u.host_str().is_some_and(|h| h.contains('.') || h.contains(':'))) {
            return Some((inicio..inicio + limpia.len(), url));
        }
    }
    None
}

fn es_dominio(palabra: &str) -> bool {
    let servidor = palabra.split(['/', '?', '#']).next().unwrap_or("");
    let mut partes = servidor.rsplit('.');
    let final_conocido = partes.next().is_some_and(|f| DOMINIOS.contains(&f));
    let mut resto = partes.peekable();
    final_conocido
        && resto.peek().is_some()
        && resto.all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-'))
}

/// La vista previa de `url`, con su imagen ya descargada en `carpeta`. `Err` dice por qué no hay.
pub fn generar(url: &str, opciones: &Opciones) -> Result<LinkPreview, String> {
    let direccion = Url::parse(url).map_err(|e| e.to_string())?;
    if let Some(previa) = por_oembed(&direccion, opciones) {
        return Ok(LinkPreview { url: url.into(), ..previa });
    }
    let r = pedir(&direccion, opciones, MAX_PAGINA)?;
    let mut previa = LinkPreview { url: url.into(), ..LinkPreview::default() };
    // El enlace es directamente una imagen.
    if r.tipo.starts_with("image/") {
        previa.image = Some(bajar_imagen(&r.url, opciones)?);
        previa.large = true;
        return Ok(previa);
    }
    if !(r.tipo.is_empty() || r.tipo.starts_with("text/html") || r.tipo.starts_with("application/xhtml")) {
        return Err(format!("no es una web ({})", r.tipo));
    }
    let m = html::leer(&a_texto(&r.datos, &r.tipo));
    previa.site_name = m.dato(&["og:site_name", "application-name"]);
    previa.title = m.titulo();
    previa.description = m.dato(&["og:description", "twitter:description", "description"]);
    previa.video = m.dato(&["og:video", "og:video:url", "og:video:secure_url"]).is_some()
        || m.dato(&["og:type"]).is_some_and(|t| t.starts_with("video"));
    previa.duration = m.dato(&["og:video:duration", "video:duration"]).and_then(|d| d.parse().ok()).unwrap_or_default();

    let portada = m.dato(&["og:image:secure_url", "og:image", "og:image:url", "twitter:image", "twitter:image:src"]);
    let imagen = |direccion: &str| {
        let direccion = r.url.join(direccion).map_err(|e| e.to_string())?;
        bajar_imagen(&direccion, opciones)
    };
    previa.image = portada.and_then(|p| imagen(&p).map_err(|e| eprintln!("[previas] sin portada: {e}")).ok());
    if let Some(i) = &previa.image {
        previa.large = previa.video || en_grande(i);
    } else {
        // Sin portada, el icono de la web (pequeño, a un lado).
        let iconos = m.iconos.iter().map(String::as_str).take(2).chain(["/favicon.ico"]);
        previa.image = iconos.into_iter().find_map(|i| imagen(i).ok());
    }
    if previa.title.is_none() && previa.description.is_none() && previa.image.is_none() {
        return Err("la web no trae título, descripción ni imagen".into());
    }
    Ok(previa)
}

fn en_grande(i: &MediaFile) -> bool {
    matches!((i.width, i.height), (Some(a), Some(b)) if a >= ANCHO_GRANDE && a * 5 >= b * 6)
}

/// YouTube y TikTok dan el título y la miniatura por oEmbed (sus páginas son muy pesadas y a
/// menudo piden aceptar cookies).
fn por_oembed(url: &Url, opciones: &Opciones) -> Option<LinkPreview> {
    let servidor = url.host_str()?;
    let es = |dominio: &str| servidor == dominio || servidor.ends_with(&format!(".{dominio}"));
    let servicio = if es("youtube.com") || es("youtu.be") {
        "https://www.youtube.com/oembed?format=json"
    } else if es("tiktok.com") {
        "https://www.tiktok.com/oembed"
    } else {
        return None;
    };
    let mut pregunta = Url::parse(servicio).ok()?;
    pregunta.query_pairs_mut().append_pair("url", url.as_str());
    let r = pedir(&pregunta, opciones, MAX_PAGINA).ok()?;
    let datos: serde_json::Value = serde_json::from_slice(&r.datos).ok()?;
    let texto = |clave: &str| datos[clave].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    let image = texto("thumbnail_url").and_then(|miniatura| {
        // La de oEmbed de YouTube es 4:3 con franjas negras; estas son 16:9 (no todas existen).
        let mejores = ["maxresdefault", "hq720", "mqdefault"].map(|m| miniatura.replace("hqdefault", m));
        let candidatas = if miniatura.contains("hqdefault") { mejores.to_vec() } else { Vec::new() };
        candidatas
            .iter()
            .chain([&miniatura])
            .find_map(|m| Url::parse(m).ok().and_then(|m| bajar_imagen(&m, opciones).ok()))
    });
    Some(LinkPreview {
        site_name: texto("provider_name"),
        title: Some(texto("title")?),
        description: texto("author_name"),
        large: image.is_some(),
        image,
        video: true,
        ..LinkPreview::default()
    })
}

struct Respuesta {
    /// La dirección final, tras las redirecciones.
    url: Url,
    tipo: String,
    datos: Vec<u8>,
}

/// GET con límites. Las redirecciones se siguen a mano para comprobar cada dirección.
fn pedir(url: &Url, opciones: &Opciones, maximo: u64) -> Result<Respuesta, String> {
    let agente: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(ESPERA))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .user_agent(AGENTE)
        .build()
        .into();
    let mut url = url.clone();
    for _ in 0..=REDIRECCIONES {
        comprobar(&url, opciones)?;
        let mut r = agente
            .get(url.as_str())
            .header("Accept", "text/html,application/xhtml+xml,application/json,image/*;q=0.9,*/*;q=0.5")
            .header("Accept-Language", "es,en;q=0.7")
            .call()
            .map_err(|e| e.to_string())?;
        let cabecera = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).map(|v| v.trim().to_string());
        if r.status().is_redirection() {
            let destino = cabecera("location").ok_or("redirección sin destino")?;
            url = url.join(&destino).map_err(|e| e.to_string())?;
            continue;
        }
        if !r.status().is_success() {
            return Err(format!("la web contesta {}", r.status().as_u16()));
        }
        let tipo = cabecera("content-type").unwrap_or_default().to_ascii_lowercase();
        let mut datos = Vec::new();
        r.body_mut().as_reader().take(maximo).read_to_end(&mut datos).map_err(|e| e.to_string())?;
        return Ok(Respuesta { url, tipo, datos });
    }
    Err("demasiadas redirecciones".into())
}

/// Solo http y https, y nada de la red local (el router, un servidor de casa…): un enlace no debe
/// servir para que Zumby haga peticiones dentro de tu red.
fn comprobar(url: &Url, opciones: &Opciones) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("no se admite {}:", url.scheme()));
    }
    if opciones.red_local {
        return Ok(());
    }
    let servidor = url.host_str().ok_or("sin servidor")?.trim_matches(['[', ']']);
    let puerto = url.port_or_known_default().unwrap_or(443);
    let mut direcciones = (servidor, puerto).to_socket_addrs().map_err(|e| e.to_string())?.peekable();
    if direcciones.peek().is_none() || direcciones.any(|d| !es_publica(d.ip())) {
        return Err("la dirección no es pública".into());
    }
    Ok(())
}

fn es_publica(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, ..] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_broadcast()
                || v.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19)))
        }
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => es_publica(v4.into()),
            // Las direcciones públicas de IPv6 son 2000::/3.
            None => v.segments()[0] & 0xe000 == 0x2000,
        },
    }
}

/// Descarga una imagen que la app sepa dibujar y apunta sus medidas.
fn bajar_imagen(url: &Url, opciones: &Opciones) -> Result<MediaFile, String> {
    let r = pedir(url, opciones, MAX_IMAGEN + 1)?;
    if r.datos.len() as u64 > MAX_IMAGEN {
        return Err("la imagen es demasiado grande".into());
    }
    use imagesize::ImageType as T;
    let (extension, mime) = match imagesize::image_type(&r.datos).map_err(|e| e.to_string())? {
        T::Jpeg => ("jpg", "image/jpeg"),
        T::Png => ("png", "image/png"),
        T::Webp => ("webp", "image/webp"),
        T::Gif => ("gif", "image/gif"),
        T::Ico => ("ico", "image/x-icon"),
        otro => return Err(format!("formato de imagen no admitido: {otro:?}")),
    };
    let medidas = imagesize::blob_size(&r.datos).map_err(|e| e.to_string())?;
    let mut hash = std::hash::DefaultHasher::new();
    (url.as_str(), &r.datos).hash(&mut hash);
    let nombre = format!("{:016x}.{extension}", hash.finish());
    let ruta = guardar(&opciones.carpeta, &nombre, &r.datos).map_err(|e| e.to_string())?;
    Ok(MediaFile {
        id: nombre,
        path: Some(ruta.display().to_string()),
        mime: Some(mime.into()),
        size: Some(r.datos.len() as u64),
        width: u32::try_from(medidas.width).ok(),
        height: u32::try_from(medidas.height).ok(),
        ..MediaFile::default()
    })
}

fn guardar(carpeta: &Path, nombre: &str, datos: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(carpeta)?;
    let ruta = carpeta.join(nombre);
    std::fs::write(&ruta, datos)?;
    Ok(ruta)
}

/// La página en texto: con el juego de caracteres de la cabecera, el de su `<meta>` o UTF-8.
fn a_texto(datos: &[u8], tipo: &str) -> String {
    let etiqueta = |t: &str| -> Option<String> {
        let resto = &t[t.find("charset=")? + 8..];
        let valor = resto.trim_start_matches(['"', '\'', ' ']);
        Some(valor.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect())
    };
    let principio = String::from_utf8_lossy(&datos[..datos.len().min(2048)]).to_ascii_lowercase();
    let juego = etiqueta(tipo)
        .or_else(|| etiqueta(&principio))
        .and_then(|e| encoding_rs::Encoding::for_label(e.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    juego.decode(datos).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlaces_en_el_texto() {
        let e = |t: &str| primer_enlace(t).map(|(r, u)| (t[r].to_string(), u));
        let par = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(
            e("Mira (https://ejemplo.dev/a?b=1)."),
            par("https://ejemplo.dev/a?b=1", "https://ejemplo.dev/a?b=1")
        );
        assert_eq!(e("ñ www.ejemplo.dev, vale"), par("www.ejemplo.dev", "https://www.ejemplo.dev"));
        assert_eq!(e("entra en pagina.com!"), par("pagina.com", "https://pagina.com"));
        assert_eq!(e("nos vemos.luego a las 9.30 en el fichero.txt"), None);
        assert_eq!(e("hola https:// adiós"), None);
        assert_eq!(e(".com"), None);
    }

    #[test]
    fn direcciones_publicas() {
        let p = |t: &str| es_publica(t.parse().unwrap());
        assert!(p("1.1.1.1") && p("2606:4700::1111"));
        for local in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!p(local), "{local}");
        }
        let o = Opciones { carpeta: PathBuf::new(), red_local: false };
        assert!(generar("http://127.0.0.1:9/", &o).is_err());
        assert!(generar("file:///etc/passwd", &o).is_err());
    }

    #[test]
    fn juegos_de_caracteres() {
        assert_eq!(a_texto(b"<meta charset=iso-8859-1>\xe1", "text/html"), "<meta charset=iso-8859-1>á");
        assert_eq!(a_texto("á".as_bytes(), "text/html; charset=utf-8"), "á");
    }
}
