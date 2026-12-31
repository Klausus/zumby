//! Lee un paquete de emojis del usuario (CLAUDE.md §10): un zip o una carpeta con imágenes
//! (PNG, WebP, GIF o SVG), con `manifest.json` o con los nombres de Noto, Twemoji, OpenMoji…, o
//! una fuente de emojis ya hecha (TTF, OTF o TTC).
//!
//! Los ficheros del zip se leen en memoria y nunca se escriben con su ruta, así que no pueden
//! salirse de la carpeta («zip slip»).

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{ImageFormat, RgbaImage};
use serde::Deserialize;
use write_fonts::read::{FileRef, FontRef, TableProvider};
use write_fonts::types::Tag;

use crate::fuente_emojis::{self, LADO};
use zumby_i18n::t;

const MAX_ENTRADAS: usize = 60_000;
const MAX_IMAGEN: u64 = 2 << 20;
const MAX_TOTAL: u64 = 400 << 20;
const MAX_FUENTE: u64 = 300 << 20;
const MAX_EMOTICONOS: usize = 500;
/// Cuántos emoticonos propios caben entre todos los paquetes.
pub const MAX_NUMERO: u32 = 9_999;
/// Con lo que empieza la marca de un emoticono propio: 🟫. Tiene que ser un emoji de verdad (el
/// motor de texto busca los demás caracteres en las fuentes de texto) y estar en la fuente del
/// paquete; si no lo trae, se dibuja aquí (`CUADRADO`), y así no se pierde.
const BASE: char = '\u{1F7EB}';
const CUADRADO: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"><rect width="36" height="36" rx="4" fill="#9c5a3c"/></svg>"##;

/// La marca del emoticono `n` en un texto: `BASE` y su número en etiquetas invisibles, como las
/// banderas de Inglaterra o Escocia. En la fuente del paquete es una ligadura.
pub fn marca(n: u32) -> String {
    let etiquetas = n.to_string().chars().filter_map(|c| char::from_u32(0xE0000 + u32::from(c))).collect::<String>();
    format!("{BASE}{etiquetas}\u{E007F}")
}

fn secuencia_de(n: u32) -> Vec<char> {
    marca(n).chars().collect()
}

pub struct Importado {
    pub nombre: String,
    pub autor: String,
    pub fuente: Vec<u8>,
    pub emojis: usize,
    pub emoticonos: Vec<Emoticono>,
}

/// Un atajo de texto con su imagen.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Emoticono {
    pub codigo: String,
    /// Su número (`marca`), distinto en todos los paquetes. Los códigos de una imagen lo comparten.
    pub numero: u32,
    /// El emoji equivalente, para «Enviarlos como emoji».
    pub unicode: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Manifiesto {
    nombre: String,
    autor: String,
    emoji: BTreeMap<String, String>,
    emoticonos: Vec<EmoticonoManifiesto>,
}

#[derive(Deserialize)]
struct EmoticonoManifiesto {
    codigos: Vec<String>,
    imagen: String,
    #[serde(default)]
    unicode: Option<String>,
}

/// Lee `origen`. `libre` es el primer número de emoticono sin usar y `avance` recibe cuántas
/// imágenes van y cuántas son.
pub fn leer(origen: &Path, libre: u32, avance: &(dyn Fn(usize, usize) + Sync)) -> Result<Importado, String> {
    let base = origen.file_stem().map_or(t!("Paquete").into(), |s| s.to_string_lossy().into_owned());
    let extension = origen.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if matches!(extension.as_str(), "ttf" | "otf" | "ttc") {
        return fuente(origen, base);
    }
    let mut ficheros = if origen.is_dir() { Ficheros::carpeta(origen)? } else { Ficheros::zip(origen)? };
    let (nombre, autor, imagenes, emoticonos) = match manifiesto(&mut ficheros) {
        Some((carpeta, m)) => {
            let nombre = if m.nombre.trim().is_empty() { base } else { m.nombre.trim().chars().take(40).collect() };
            let (imagenes, emoticonos) = con_manifiesto(&ficheros, &carpeta, &m, libre);
            (nombre, m.autor.trim().chars().take(60).collect(), imagenes, emoticonos)
        }
        None => (base, String::new(), por_nombres(&mut ficheros), Vec::new()),
    };
    if imagenes.is_empty() {
        return Err(t!("No hay emojis en ese paquete: las imágenes deben llamarse como su código (1f600.png) o llevar un manifest.json.").into());
    }
    let mut pngs = convertir(&mut ficheros, &imagenes, avance)?;
    let emoticonos: Vec<Emoticono> =
        emoticonos.into_iter().filter(|e| pngs.contains_key(&secuencia_de(e.numero))).collect();
    let emojis = pngs.keys().filter(|s| !(s.len() > 1 && s[0] == BASE)).count();
    if pngs.is_empty() {
        return Err(t!("No se pudo leer ninguna imagen del paquete.").into());
    }
    if !emoticonos.is_empty()
        && let std::collections::btree_map::Entry::Vacant(e) = pngs.entry(vec![BASE])
    {
        e.insert(a_png(CUADRADO).ok_or(t!("No se pudo dibujar el paquete."))?);
    }
    let fuente = fuente_emojis::crear(&completas(pngs), &nombre)?;
    Ok(Importado { nombre, autor, fuente, emojis, emoticonos })
}

/// Las banderas y las teclas se escriben con letras y números que no tienen dibujo propio: si
/// el paquete trae solo algunas, las que faltan saldrían vacías en lugar de con el paquete
/// siguiente. Entonces, ninguna.
fn completas(mut pngs: BTreeMap<Vec<char>, Vec<u8>>) -> BTreeMap<Vec<char>, Vec<u8>> {
    let bandera = |s: &[char]| s.len() == 2 && s.iter().all(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(c));
    let tecla = |s: &[char]| s.last() == Some(&'\u{20E3}');
    if pngs.keys().filter(|s| bandera(s)).count() < 200 {
        pngs.retain(|s, _| !bandera(s) && !(s.len() == 1 && ('\u{1F1E6}'..='\u{1F1FF}').contains(&s[0])));
    }
    if pngs.keys().filter(|s| tecla(s)).count() < 12 {
        pngs.retain(|s, _| !tecla(s));
    }
    pngs
}

// ── Fuentes ya hechas ───────────────────────────────────────────────────────────────────────

fn fuente(origen: &Path, nombre: String) -> Result<Importado, String> {
    let bytes = leer_fichero(origen, MAX_FUENTE)?;
    let emojis = {
        let no_vale = |_| t!("Ese fichero no es una fuente válida.").to_string();
        let f: FontRef = match FileRef::new(&bytes).map_err(no_vale)? {
            FileRef::Font(f) => f,
            FileRef::Collection(c) => c.get(0).map_err(no_vale)?,
        };
        let tiene = |t: &[u8; 4]| f.table_data(Tag::new(t)).is_some();
        let capas = f.colr().is_ok_and(|c| c.num_base_glyph_records() > 0);
        if !(tiene(b"sbix") || (tiene(b"CBDT") && tiene(b"CBLC")) || capas) {
            return Err(if tiene(b"COLR") || tiene(b"SVG ") {
                t!("Esa fuente usa un formato de emojis (COLRv1 o SVG) que Zumby no sabe dibujar. Busca la versión CBDT o sbix.")
            } else {
                t!("Esa fuente no tiene emojis en color.")
            }
            .into());
        }
        let cmap = f.cmap().map_err(no_vale)?;
        // Las de los iPhone guardan las imágenes en un formato de Apple (emjc).
        if let (Ok(sbix), Some(g)) = (f.sbix(), cmap.map_codepoint('😀')) {
            let mut imagenes = sbix.strikes().iter().flatten().filter_map(|s| s.glyph_data(g).ok().flatten());
            if !imagenes.any(|i| i.graphic_type() == Tag::new(b"png ")) {
                return Err(
                    t!("Las imágenes de esa fuente están en un formato que Zumby no sabe leer (no son PNG).").into()
                );
            }
        }
        crate::emojis::sencillos().filter(|c| cmap.map_codepoint(*c).is_some_and(|g| g.to_u32() != 0)).count()
    };
    if emojis == 0 {
        return Err(t!("Esa fuente no tiene emojis en color.").into());
    }
    Ok(Importado { nombre, autor: String::new(), fuente: bytes, emojis, emoticonos: Vec::new() })
}

fn leer_fichero(ruta: &Path, maximo: u64) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| t!("No se puede leer el fichero: {e}");
    if std::fs::metadata(ruta).map_err(error)?.len() > maximo {
        return Err(t!("El fichero es demasiado grande.").into());
    }
    std::fs::read(ruta).map_err(error)
}

// ── De dónde salen los ficheros ─────────────────────────────────────────────────────────────

enum Ficheros {
    Zip { zip: Box<zip::ZipArchive<std::fs::File>>, rutas: Vec<String> },
    Carpeta { raiz: PathBuf, rutas: Vec<String> },
}

impl Ficheros {
    fn zip(origen: &Path) -> Result<Self, String> {
        let f = std::fs::File::open(origen).map_err(|e| t!("No se puede leer el fichero: {e}"))?;
        let zip = zip::ZipArchive::new(f).map_err(|_| t!("Ese fichero no es un zip válido.").to_string())?;
        if zip.len() > MAX_ENTRADAS {
            return Err(t!("El zip tiene demasiados ficheros.").into());
        }
        let rutas = (0..zip.len())
            .map(|i| zip.name_for_index(i).and_then(Result::ok).map(|n| n.into_owned()).unwrap_or_default())
            .collect();
        Ok(Self::Zip { zip: Box::new(zip), rutas })
    }

    fn carpeta(raiz: &Path) -> Result<Self, String> {
        let mut rutas = Vec::new();
        let mut pendientes = vec![raiz.to_path_buf()];
        while let Some(c) = pendientes.pop() {
            for e in std::fs::read_dir(&c).map_err(|e| t!("No se puede leer la carpeta: {e}"))?.flatten() {
                // Sin seguir enlaces.
                match e.file_type() {
                    Ok(t) if t.is_dir() => pendientes.push(e.path()),
                    Ok(t) if t.is_file() => {
                        if let Ok(r) = e.path().strip_prefix(raiz) {
                            rutas.push(r.to_string_lossy().replace('\\', "/"));
                        }
                    }
                    _ => {}
                }
                if rutas.len() > MAX_ENTRADAS {
                    return Err(t!("La carpeta tiene demasiados ficheros.").into());
                }
            }
        }
        rutas.sort();
        Ok(Self::Carpeta { raiz: raiz.to_path_buf(), rutas })
    }

    fn rutas(&self) -> &[String] {
        match self {
            Self::Zip { rutas, .. } | Self::Carpeta { rutas, .. } => rutas,
        }
    }

    fn leer(&mut self, i: usize) -> Option<Vec<u8>> {
        match self {
            Self::Zip { zip, .. } => {
                let f = zip.by_index(i).ok()?;
                let mut v = Vec::new();
                // El tamaño que dice el zip puede ser falso.
                f.take(MAX_IMAGEN + 1).read_to_end(&mut v).ok()?;
                (v.len() as u64 <= MAX_IMAGEN).then_some(v)
            }
            Self::Carpeta { raiz, rutas } => leer_fichero(&raiz.join(rutas.get(i)?), MAX_IMAGEN).ok(),
        }
    }
}

// ── Qué imagen es cada emoji ────────────────────────────────────────────────────────────────

/// El `manifest.json` menos profundo que sea de un paquete, y la carpeta en la que está.
fn manifiesto(f: &mut Ficheros) -> Option<(String, Manifiesto)> {
    let mut hay: Vec<usize> = (0..f.rutas().len())
        .filter(|i| f.rutas()[*i] == "manifest.json" || f.rutas()[*i].ends_with("/manifest.json"))
        .collect();
    hay.sort_by_key(|i| f.rutas()[*i].matches('/').count());
    hay.into_iter().find_map(|i| {
        let m: Manifiesto = serde_json::from_slice(&f.leer(i)?).ok()?;
        let carpeta = f.rutas()[i].strip_suffix("manifest.json")?.to_string();
        (!m.emoji.is_empty() || !m.emoticonos.is_empty()).then_some((carpeta, m))
    })
}

type Imagenes = BTreeMap<Vec<char>, usize>;

fn con_manifiesto(f: &Ficheros, carpeta: &str, m: &Manifiesto, libre: u32) -> (Imagenes, Vec<Emoticono>) {
    let indice: HashMap<&str, usize> =
        f.rutas().iter().enumerate().filter_map(|(i, r)| Some((r.strip_prefix(carpeta)?, i))).collect();
    let buscar = |ruta: &str| indice.get(ruta.trim_start_matches("./")).copied();
    let mut imagenes = Imagenes::new();
    for (codigo, ruta) in &m.emoji {
        if let (Some(s), Some(i)) = (secuencia(codigo), buscar(ruta)) {
            imagenes.insert(s, i);
        }
    }
    let mut emoticonos = Vec::new();
    let mut numero = libre;
    for e in m.emoticonos.iter().take(MAX_EMOTICONOS) {
        let codigos: Vec<&String> = e
            .codigos
            .iter()
            .filter(|c| (2..=16).contains(&c.len()) && c.chars().all(|x| x.is_ascii_graphic()))
            .collect();
        let (Some(i), false, true) = (buscar(&e.imagen), codigos.is_empty(), numero <= MAX_NUMERO) else {
            continue;
        };
        imagenes.insert(secuencia_de(numero), i);
        let unicode = e.unicode.as_ref().filter(|u| !u.is_empty() && u.chars().count() <= 10 && !u.is_ascii()).cloned();
        emoticonos.extend(codigos.into_iter().map(|c| Emoticono {
            codigo: c.clone(),
            numero,
            unicode: unicode.clone(),
        }));
        numero += 1;
    }
    (imagenes, emoticonos)
}

/// Los emojis de una carpeta y qué fichero es cada uno.
type Carpeta = Vec<(Vec<char>, usize)>;

/// Sin manifiesto: por el nombre de los ficheros. Si el emoji está en varias carpetas (varios
/// tamaños), de la que mejor le va.
fn por_nombres(f: &mut Ficheros) -> Imagenes {
    let mut carpetas: BTreeMap<String, Carpeta> = BTreeMap::new();
    for (i, ruta) in f.rutas().iter().enumerate() {
        let (carpeta, fichero) = ruta.rsplit_once('/').unwrap_or(("", ruta));
        // «__MACOSX/…/._1f600.png»: basura de los zip de macOS.
        if fichero.starts_with('.') || ruta.starts_with("__MACOSX") {
            continue;
        }
        let Some((nombre, extension)) = fichero.rsplit_once('.') else { continue };
        let extension = extension.to_lowercase();
        if !matches!(extension.as_str(), "png" | "webp" | "gif" | "svg") {
            continue;
        }
        if let Some(s) = secuencia(nombre) {
            carpetas.entry(format!("{carpeta}/{extension}")).or_default().push((s, i));
        }
    }
    let mut con_nota: Vec<(u32, Carpeta)> = carpetas
        .into_iter()
        .map(|(carpeta, lista)| {
            let mut nota = match f.leer(lista[0].1) {
                Some(b) if carpeta.ends_with("/svg") => u32::from(b.is_empty()) + 500,
                Some(b) => {
                    match image::ImageReader::new(Cursor::new(b)).with_guessed_format().map(|r| r.into_dimensions()) {
                        // Que sobre lo justo; si falta, peor que un SVG.
                        Ok(Ok((_, alto))) if alto >= LADO => (alto - LADO).min(499),
                        Ok(Ok((_, alto))) => 1000 - alto,
                        _ => 2000,
                    }
                }
                None => 2000,
            };
            let c = carpeta.to_lowercase();
            if c.contains("black") || c.contains("mono") {
                nota += 5000;
            }
            // Una carpeta suelta con cuatro iconos no es la de los emojis.
            if lista.len() < 20 {
                nota += 3000;
            }
            (nota, lista)
        })
        .collect();
    con_nota.sort_by_key(|(nota, _)| *nota);
    let mut imagenes = Imagenes::new();
    for (s, i) in con_nota.into_iter().flat_map(|(_, l)| l) {
        imagenes.entry(s).or_insert(i);
    }
    imagenes
}

/// Los caracteres de un nombre de fichero o una clave del manifiesto, sin U+FE0F: `1f44d-1f3fd`
/// (Twemoji, OpenMoji), `emoji_u1f44d_1f3fd` (Noto), `pulgar_1f44d`…
fn secuencia(nombre: &str) -> Option<Vec<char>> {
    let trozos: Vec<Option<char>> = nombre
        .split(['-', '_', ' '])
        .map(|t| {
            let t = t.to_lowercase();
            let t = t.strip_prefix("u+").or_else(|| t.strip_prefix('u')).unwrap_or(&t);
            let vale = (2..=6).contains(&t.len()) && t.chars().all(|c| c.is_ascii_hexdigit());
            vale.then(|| u32::from_str_radix(t, 16).ok().and_then(char::from_u32)).flatten().filter(|c| de_emoji(*c))
        })
        .collect();
    // El tramo del final; si no, el del principio («1f600_cara»).
    let hasta_hueco = |v: &mut dyn Iterator<Item = &Option<char>>| -> Vec<char> { v.map_while(|c| *c).collect() };
    let mut s = hasta_hueco(&mut trozos.iter().rev());
    s.reverse();
    if s.is_empty() {
        s = hasta_hueco(&mut trozos.iter());
    }
    s.retain(|c| *c != '\u{FE0F}');
    let tecla = s.len() == 2 && s[1] == '\u{20E3}';
    let primero = *s.first()?;
    let empieza_bien = tecla || !(primero.is_ascii() || matches!(primero, '\u{200D}' | '\u{20E3}'));
    let ascii_suelto = !tecla && s.iter().any(char::is_ascii);
    (empieza_bien && !ascii_suelto && s.len() <= 12).then_some(s)
}

/// Caracteres que pueden salir en un emoji («face» o «dad» también son números en hexadecimal).
fn de_emoji(c: char) -> bool {
    matches!(u32::from(c),
        0x23 | 0x2A | 0x30..=0x39 | 0xA9 | 0xAE | 0x200D | 0x2030..=0x33FF
        | 0xFE0F | 0x1F000..=0x1FAFF | 0xE0020..=0xE007F)
}

// ── Imágenes ────────────────────────────────────────────────────────────────────────────────

/// Los PNG de 72×72. Las imágenes que fallan se saltan.
fn convertir(
    f: &mut Ficheros,
    imagenes: &Imagenes,
    avance: &(dyn Fn(usize, usize) + Sync),
) -> Result<BTreeMap<Vec<char>, Vec<u8>>, String> {
    let total = imagenes.len();
    let hechas = AtomicUsize::new(0);
    let hilos = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2).clamp(1, 6));
    let lista: Vec<(&Vec<char>, usize)> = imagenes.iter().map(|(s, i)| (s, *i)).collect();
    let mut pngs = BTreeMap::new();
    let mut leidos = 0u64;
    // Por tandas, para no tener todo el paquete en memoria.
    for tanda in lista.chunks(256) {
        let datos: Vec<(&Vec<char>, Option<Vec<u8>>)> = tanda.iter().map(|(s, i)| (*s, f.leer(*i))).collect();
        leidos += datos.iter().filter_map(|(_, d)| d.as_ref()).map(|d| d.len() as u64).sum::<u64>();
        if leidos > MAX_TOTAL {
            return Err(t!("El paquete ocupa demasiado.").into());
        }
        let trozo = datos.len().div_ceil(hilos);
        let parte: Vec<(Vec<char>, Vec<u8>)> = std::thread::scope(|h| {
            let tareas: Vec<_> = datos
                .chunks(trozo)
                .map(|t| {
                    h.spawn(|| {
                        t.iter()
                            .filter_map(|(s, d)| {
                                hechas.fetch_add(1, Ordering::Relaxed);
                                Some(((*s).clone(), a_png(d.as_deref()?)?))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            tareas.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
        });
        pngs.extend(parte);
        avance(hechas.load(Ordering::Relaxed), total);
    }
    Ok(pngs)
}

/// Cualquier imagen admitida, en un PNG de 72×72 con ella centrada (de los GIF, el primer
/// fotograma: en una fuente no hay animaciones).
fn a_png(datos: &[u8]) -> Option<Vec<u8>> {
    let imagen = match image::guess_format(datos) {
        Ok(ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP) => {
            let mut lector = image::ImageReader::new(Cursor::new(datos)).with_guessed_format().ok()?;
            let mut limites = image::Limits::default();
            (limites.max_image_width, limites.max_image_height) = (Some(4096), Some(4096));
            lector.limits(limites);
            lector.decode().ok()?.into_rgba8()
        }
        Ok(_) => return None,
        Err(_) => svg(datos)?,
    };
    let (ancho, alto) = imagen.dimensions();
    // Ya a su medida (Twemoji): tal cual, que ocupa menos.
    if (ancho, alto) == (LADO, LADO) && datos.starts_with(b"\x89PNG") {
        return Some(datos.to_vec());
    }
    let imagen = if ancho.max(alto) > LADO || ancho.max(alto) < LADO {
        let escala = LADO as f32 / ancho.max(alto) as f32;
        // Los emoticonos antiguos (19 px) se amplían como mucho al doble, para que no queden borrosos.
        let escala = escala.min(2.0);
        let medida = |m: u32| ((m as f32 * escala).round() as u32).clamp(1, LADO);
        image::imageops::resize(&imagen, medida(ancho), medida(alto), image::imageops::FilterType::Lanczos3)
    } else {
        imagen
    };
    let mut lienzo = RgbaImage::new(LADO, LADO);
    let (x, y) = ((LADO - imagen.width()) / 2, (LADO - imagen.height()) / 2);
    image::imageops::replace(&mut lienzo, &imagen, x.into(), y.into());
    let mut png = Vec::new();
    lienzo.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).ok()?;
    Some(png)
}

/// Sin scripts ni ficheros de fuera: `resvg` no los ejecuta y aquí no se le deja abrir nada.
fn svg(datos: &[u8]) -> Option<RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let opciones = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let arbol = usvg::Tree::from_data(datos, &opciones).ok()?;
    let mayor = arbol.size().width().max(arbol.size().height());
    let escala = LADO as f32 / mayor;
    let mut lienzo = tiny_skia::Pixmap::new(LADO, LADO)?;
    let centrar = |m: f32| (LADO as f32 - m * escala) / 2.0;
    let t = tiny_skia::Transform::from_scale(escala, escala)
        .post_translate(centrar(arbol.size().width()), centrar(arbol.size().height()));
    resvg::render(&arbol, t, &mut lienzo.as_mut());
    let puntos = lienzo.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(LADO, LADO, puntos.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn s(t: &str) -> Vec<char> {
        t.chars().filter(|c| *c != '\u{FE0F}').collect()
    }

    fn png(color: [u8; 4], lado: u32) -> Vec<u8> {
        let mut v = Vec::new();
        RgbaImage::from_pixel(lado, lado, image::Rgba(color))
            .write_to(&mut Cursor::new(&mut v), ImageFormat::Png)
            .unwrap();
        v
    }

    fn zip_de(nombre: &str, ficheros: &[(&str, Vec<u8>)]) -> PathBuf {
        let ruta = std::env::temp_dir().join(format!("zumby-{nombre}-{}.zip", std::process::id()));
        let mut z = zip::ZipWriter::new(std::fs::File::create(&ruta).unwrap());
        for (n, d) in ficheros {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
        ruta
    }

    #[test]
    fn nombres_de_los_ficheros() {
        assert_eq!(secuencia("1f44d-1f3fd"), Some(s("👍🏽")));
        assert_eq!(secuencia("emoji_u1f468_200d_1f469_200d_1f467"), Some(s("👨‍👩‍👧")));
        assert_eq!(secuencia("2764-FE0F"), Some(s("❤")));
        assert_eq!(secuencia("23-20e3"), Some(s("#⃣")));
        assert_eq!(secuencia("grinning-face_1f600"), Some(s("😀")));
        assert_eq!(secuencia("1f600_cara"), Some(s("😀")));
        for no in ["face", "add", "logo", "23", "200d", "icon-32", "dad_bad"] {
            assert_eq!(secuencia(no), None, "{no}");
        }
    }

    #[test]
    fn un_zip_con_manifiesto() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#00f"/><image href="/etc/passwd" width="5" height="5"/></svg>"##;
        let m = r#"{"nombre":"Mío","autor":"Yo",
            "emoji":{"1f600":"img/a.png","2764":"img/b.svg","1f1ea-1f1f8":"img/a.png","1f44d-1f3fd":"img/no-esta.png"},
            "emoticonos":[{"codigos":[":)",":-)","con espacio"],"imagen":"img/c.png","unicode":"🙂"},{"codigos":["(xyz)"],"imagen":"../../etc/passwd"}]}"#;
        let ruta = zip_de(
            "manifiesto",
            &[
                ("mio/manifest.json", m.into()),
                ("mio/img/a.png", png([255, 0, 0, 255], 72)),
                ("mio/img/b.svg", svg.to_vec()),
                ("mio/img/c.png", png([0, 255, 0, 255], 19)),
                ("../fuera.png", png([0, 0, 0, 255], 8)),
            ],
        );
        let p = leer(&ruta, 5, &|_, _| ()).unwrap();
        std::fs::remove_file(&ruta).unwrap();
        assert_eq!((p.nombre.as_str(), p.autor.as_str()), ("Mío", "Yo"));
        let e = |c: &str| Emoticono { codigo: c.into(), numero: 5, unicode: Some("🙂".into()) };
        assert_eq!(p.emoticonos, [e(":)"), e(":-)")]);
        let f = FontRef::new(&p.fuente).unwrap();
        let hay = |c: char| f.cmap().unwrap().map_codepoint(c).is_some();
        assert!(hay('😀') && hay('❤') && hay(BASE) && hay('\u{FE0F}'));
        // Una sola bandera: mejor ninguna, para que las demás salgan con el paquete siguiente.
        assert!(!hay('\u{1F1EA}') && !hay('👍'));
    }

    #[test]
    fn lo_que_no_vale() {
        let nada = |_: usize, _: usize| ();
        let ruta = zip_de("vacio", &[("leeme.txt", b"hola".to_vec()), ("1f600.png", b"no es un png".to_vec())]);
        assert!(leer(&ruta, 0, &nada).is_err());
        std::fs::write(&ruta, b"no es un zip").unwrap();
        assert!(leer(&ruta, 0, &nada).is_err());
        let otra = ruta.with_extension("ttf");
        std::fs::rename(&ruta, &otra).unwrap();
        assert!(leer(&otra, 0, &nada).is_err());
        std::fs::remove_file(otra).unwrap();
    }

    /// Con un paquete de verdad: `ZUMBY_PAQUETE_PRUEBA=twemoji.zip`.
    #[test]
    fn un_paquete_de_verdad() {
        let Some(ruta) = std::env::var_os("ZUMBY_PAQUETE_PRUEBA") else { return };
        let t = std::time::Instant::now();
        let p = leer(Path::new(&ruta), 0, &|_, _| ()).unwrap();
        eprintln!("{}: {} emojis, {} KB, {:.1?}", p.nombre, p.emojis, p.fuente.len() / 1024, t.elapsed());
        assert!(p.emojis > 1000);
    }
}
