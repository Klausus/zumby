//! Los estados de solo texto. Telegram solo admite fotos y vídeos, así que el texto se dibuja
//! sobre un color, como hacen las demás apps, y se manda como una foto.
//!
//! Se dibuja con `resvg` y no con Slint: la ventana mide menos que la foto y con el modo GPU no se
//! puede dibujar fuera de ella.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use image::RgbImage;
use resvg::usvg::fontdb::{Database, ID};
use resvg::{tiny_skia, usvg};

/// Lo que cabe en un estado sin que la letra quede demasiado pequeña.
pub const MAXIMO: usize = 500;
/// El hueco para el texto: arriba y abajo, las apps ponen encima el nombre y los botones.
const ANCHO: f32 = 900.0;
const ALTO: f32 = 1240.0;
/// De la letra más grande a la más pequeña.
const TAMANOS: [f32; 9] = [128.0, 112.0, 96.0, 84.0, 72.0, 64.0, 56.0, 48.0, 40.0];
const INTERLINEA: f32 = 1.25;
/// Tamaño al que se miden las palabras.
const MEDIDA: f32 = 100.0;
/// Entre palabras, a `MEDIDA`.
const ESPACIO: f32 = 28.0;
const LETRA: &str = "'Segoe UI', 'Helvetica Neue', 'Noto Sans', 'DejaVu Sans', sans-serif";

/// Los fondos, de arriba a la izquierda a abajo a la derecha.
pub const FONDOS: [(u32, u32); 8] = [
    (0x3d8be6, 0x16406f),
    (0x2f9e44, 0x0f5f4a),
    (0xf08c3a, 0xc9473f),
    (0xe0559a, 0x7a3fb5),
    (0x7b61d9, 0x2f3a9e),
    (0x15a3a3, 0x1a5f8f),
    (0xc99a1e, 0x8f4a12),
    (0x3a4658, 0x141b26),
];

/// Las fuentes del sistema (leerlas tarda un poco: una vez).
fn del_sistema() -> &'static Database {
    static FUENTES: OnceLock<Database> = OnceLock::new();
    FUENTES.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        db
    })
}

/// Dibuja textos con unas fuentes de emojis, la primera la principal.
struct Pintor {
    opciones: usvg::Options<'static>,
    /// Ancho de cada palabra a `MEDIDA`.
    anchos: RefCell<HashMap<String, f32>>,
    /// Familia de la fuente de emojis principal.
    emojis: Option<String>,
}

impl Pintor {
    fn nuevo(fuentes: &[PathBuf]) -> Self {
        let mut db = del_sistema().clone();
        let mut ids: Vec<ID> = Vec::new();
        for f in fuentes {
            let antes: Vec<ID> = db.faces().map(|c| c.id).collect();
            if let Err(e) = db.load_font_file(f) {
                eprintln!("[zumby] no se pudo leer {}: {e}", f.display());
            }
            ids.extend(db.faces().map(|c| c.id).filter(|id| !antes.contains(id)));
        }
        let emojis = ids.first().and_then(|id| Some(db.face(*id)?.families.first()?.0.clone()));
        let por_defecto = usvg::FontResolver::default_fallback_selector();
        let resolver = usvg::FontResolver {
            select_font: usvg::FontResolver::default_font_selector(),
            // Lo que no tenga una fuente, primero en los paquetes de emojis.
            select_fallback: Box::new(move |c, usadas, db| {
                let paquete = ids.iter().find(|id| !usadas.contains(id) && tiene(db, **id, c));
                paquete.copied().or_else(|| por_defecto(c, usadas, db))
            }),
        };
        let opciones = usvg::Options { fontdb: Arc::new(db), font_resolver: resolver, ..usvg::Options::default() };
        Self { opciones, anchos: RefCell::default(), emojis }
    }

    /// Un trozo sin espacios, con una sola fuente. `usvg` mezcla mal varias en un mismo texto (y con
    /// algunos emojis falla): cada palabra y cada emoji van por separado. Los emojis piden la suya,
    /// porque la de los textos tiene algunos en blanco y negro.
    fn trozo(&self, (emoji, texto): &(bool, String), x: f32, y: f32, tamano: f32) -> String {
        let texto = texto.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let (fuente, peso) = match self.emojis.as_ref().filter(|_| *emoji) {
            Some(f) => (format!("'{}'", f.replace(['\'', '"', '&', '<'], "")), 400),
            None => (LETRA.to_string(), 700),
        };
        format!(
            "<text x='{x}' y='{y}' fill='#ffffff' font-family=\"{fuente}\" font-weight='{peso}' font-size='{tamano}'>{texto}</text>"
        )
    }

    fn arbol(&self, dentro: &str) -> Result<usvg::Tree, String> {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1080' height='1920' xml:space='preserve'>{dentro}</svg>"
        );
        usvg::Tree::from_str(&svg, &self.opciones).map_err(|e| e.to_string())
    }

    /// Lo que ocupa una palabra a `MEDIDA`.
    fn ancho(&self, palabra: &str) -> f32 {
        partir(palabra).iter().map(|t| self.ancho_trozo(t)).sum()
    }

    fn ancho_trozo(&self, trozo: &(bool, String)) -> f32 {
        if let Some(a) = self.anchos.borrow().get(&trozo.1) {
            return *a;
        }
        let a = self.arbol(&self.trozo(trozo, 0.0, 200.0, MEDIDA)).map_or(0.0, |t| t.root().abs_bounding_box().width());
        self.anchos.borrow_mut().insert(trozo.1.clone(), a);
        a
    }

    /// Reparte el texto en líneas de `maximo` (medido a `MEDIDA`).
    fn lineas(&self, texto: &str, maximo: f32) -> Vec<String> {
        let mut lineas = Vec::new();
        for parrafo in texto.lines() {
            let (mut linea, mut ocupa) = (String::new(), 0.0);
            for palabra in parrafo.split_whitespace() {
                for trozo in self.que_quepa(palabra, maximo) {
                    let a = self.ancho(&trozo);
                    if !linea.is_empty() && ocupa + ESPACIO + a > maximo {
                        lineas.push(std::mem::take(&mut linea));
                        ocupa = 0.0;
                    }
                    if !linea.is_empty() {
                        linea.push(' ');
                        ocupa += ESPACIO;
                    }
                    linea.push_str(&trozo);
                    ocupa += a;
                }
            }
            lineas.push(linea);
        }
        lineas
    }

    /// Una palabra que no cabe en una línea (un enlace), en trozos.
    fn que_quepa(&self, palabra: &str, maximo: f32) -> Vec<String> {
        let a = self.ancho(palabra);
        if a <= maximo {
            return vec![palabra.to_string()];
        }
        let letras: Vec<char> = palabra.chars().collect();
        // Por lo que ocupa cada letra de media, con margen para las anchas.
        let caben = ((letras.len() as f32 * maximo / a * 0.85) as usize).max(1);
        letras.chunks(caben).map(|c| c.iter().collect()).collect()
    }

    fn dibujar(&self, texto: &str, fondo: usize) -> Result<RgbImage, String> {
        // En cada tamaño, si cabe a lo alto; una palabra no se parte si con otro menor cabe entera.
        let larga = texto.split_whitespace().map(|p| self.ancho(p)).fold(0.0, f32::max);
        let minimo = TAMANOS[TAMANOS.len() - 1];
        let (tamano, lineas) = TAMANOS
            .iter()
            .filter(|t| **t == minimo || larga * **t / MEDIDA <= ANCHO)
            .map(|t| (*t, self.lineas(texto, ANCHO * MEDIDA / t)))
            .find(|(t, l)| *t == minimo || l.len() as f32 * t * INTERLINEA <= ALTO)
            .ok_or("sin tamaño")?;
        let alto = lineas.len() as f32 * tamano * INTERLINEA;
        let (a, b) = FONDOS[fondo % FONDOS.len()];
        let mut dentro = format!(
            "<defs><linearGradient id='f' x1='0' y1='0' x2='1' y2='1'><stop offset='0' stop-color='#{a:06x}'/>\
             <stop offset='1' stop-color='#{b:06x}'/></linearGradient></defs><rect width='1080' height='1920' fill='url(#f)'/>"
        );
        for (i, l) in lineas.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            let y = 960.0 - alto / 2.0 + tamano * INTERLINEA * (i as f32 + 0.78);
            let escala = tamano / MEDIDA;
            let palabras: Vec<&str> = l.split(' ').collect();
            let huecos = (palabras.len() - 1) as f32 * ESPACIO;
            let ocupa = palabras.iter().map(|p| self.ancho(p)).sum::<f32>() + huecos;
            let mut x = 540.0 - ocupa * escala / 2.0;
            for p in palabras {
                for t in partir(p) {
                    dentro.push_str(&self.trozo(&t, x, y, tamano));
                    x += self.ancho_trozo(&t) * escala;
                }
                x += ESPACIO * escala;
            }
        }
        let arbol = self.arbol(&dentro)?;
        let mut lienzo = tiny_skia::Pixmap::new(1080, 1920).ok_or("sin memoria")?;
        resvg::render(&arbol, tiny_skia::Transform::identity(), &mut lienzo.as_mut());
        // El fondo es opaco: no hay transparencia que deshacer.
        let rgb = lienzo.data().as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        RgbImage::from_raw(1080, 1920, rgb).ok_or_else(|| "medidas".into())
    }
}

fn tiene(db: &Database, id: ID, c: char) -> bool {
    use write_fonts::read::{FontRef, TableProvider};
    db.with_face_data(id, |datos, indice| {
        let mapa = FontRef::from_index(datos, indice).ok()?.cmap().ok()?;
        mapa.map_codepoint(c)
    })
    .flatten()
    .is_some()
}

/// Separa los emojis (cada uno entero, con su tono y sus uniones) del resto.
fn partir(texto: &str) -> Vec<(bool, String)> {
    let bandera = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let mut v: Vec<(bool, String)> = Vec::new();
    let mut letras = texto.chars().peekable();
    while let Some(c) = letras.next() {
        let anterior = v.last_mut().filter(|(emoji, _)| *emoji).map(|(_, t)| t);
        // Lo que sigue al emoji de antes: un tono de piel, una unión, la otra mitad de una bandera…
        let sigue = anterior.filter(|t| {
            matches!(c, '\u{200D}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
                || t.ends_with('\u{200D}')
                || (bandera(c) && t.chars().filter(|x| bandera(*x)).count() == 1)
        });
        if let Some(t) = sigue {
            t.push(c);
            continue;
        }
        // «❤️», «1️⃣»: son emojis por lo que llevan detrás.
        let emoji = matches!(c, '\u{1F000}'..='\u{1FFFF}') || matches!(letras.peek(), Some('\u{FE0F}' | '\u{20E3}'));
        match v.last_mut() {
            Some((false, t)) if !emoji => t.push(c),
            _ => v.push((emoji, c.to_string())),
        }
    }
    v
}

/// El texto sobre un fondo, a 1080 × 1920. `emojis`: las fuentes de los paquetes, la principal
/// primero. Tarda (~0,1 s; la primera vez, algo más): en otro hilo.
pub fn componer(texto: &str, fondo: usize, emojis: &[PathBuf]) -> Result<RgbImage, String> {
    Pintor::nuevo(emojis).dibujar(&crate::texto::emoji(texto.trim()), fondo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noto() -> Vec<PathBuf> {
        vec![crate::carpeta_recursos().join("NotoColorEmoji.ttf")]
    }

    #[test]
    fn emojis_aparte() {
        let p = |t: &str| partir(t).into_iter().map(|(e, t)| if e { format!("[{t}]") } else { t }).collect::<String>();
        assert_eq!(p("hola 👍🏽 a 2 €"), "hola [👍🏽] a 2 €");
        assert_eq!(p("❤️ 1️⃣ ©"), "[❤️] [1️⃣] ©");
        assert_eq!(p("👨‍👩‍👧🇪🇸🇫🇷"), "[👨‍👩‍👧][🇪🇸][🇫🇷]");
    }

    #[test]
    fn el_texto_se_reparte_en_lineas() {
        let p = Pintor::nuevo(&noto());
        if p.ancho("nn") == 0.0 {
            return eprintln!("sin fuentes: no se prueba");
        }
        let l = p.lineas("uno dos\n\ntres", 10_000.0);
        assert_eq!(l, ["uno dos", "", "tres"]);
        let l = p.lineas("una frase que no cabe en una sola línea", 700.0);
        assert!(l.len() > 2 && l.iter().all(|l| p.ancho(l) <= 720.0), "{l:?}");
        // Un enlace larguísimo se parte, sin perder nada.
        let largo = "https://example.com/".repeat(8);
        assert_eq!(p.lineas(&largo, 900.0).concat(), largo);
    }

    #[test]
    fn se_dibuja_centrado_y_con_los_emojis_en_color() {
        let blanco = |p: &image::Rgb<u8>| p.0.iter().all(|c| *c > 240);
        let i = componer("Hola a todos", 0, &noto()).unwrap();
        assert_eq!(i.dimensions(), (1080, 1920));
        if !i.pixels().any(blanco) {
            return eprintln!("sin fuentes: no se prueba");
        }
        let filas: Vec<u32> = i.enumerate_pixels().filter(|(_, _, p)| blanco(p)).map(|(_, y, _)| y).collect();
        let (a, b) = (filas[0], filas[filas.len() - 1]);
        assert!(a.abs_diff(1920 - b) < 60, "{a}–{b}");
        // El corazón de Noto es rojo; sobre el fondo azul no hay otro.
        let i = componer("❤", 0, &noto()).unwrap();
        assert!(i.pixels().filter(|p| p.0[0] > 180 && p.0[1] < 90 && p.0[2] < 90).count() > 1000);
        // Lo más largo que se admite cabe entre los márgenes.
        let i = componer(&"palabras ".repeat(MAXIMO / 9), 7, &noto()).unwrap();
        assert!(
            i.enumerate_pixels()
                .filter(|(_, _, p)| blanco(p))
                .all(|(x, y, _)| { (80..1000).contains(&x) && (300..1620).contains(&y) })
        );
    }
}
