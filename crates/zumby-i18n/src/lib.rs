//! Los textos de Zumby en cada idioma (CLAUDE.md §9).
//!
//! El texto en español es la clave y va escrito en el código: `t!("Hola, {nombre}")` en Rust y
//! `@tr("Hola")` en los `.slint`. Las traducciones están en un solo fichero por idioma
//! (`idiomas/en/LC_MESSAGES/zumby-app.po`), que leen esta librería y el compilador de Slint. Si a
//! un texto le falta la traducción, sale en español; un test avisa de los que faltan.
//!
//! **Los módulos y el núcleo escriben siempre en español**, y lo que mandan (errores, «Se ha unido
//! al grupo»…) se traduce al mostrarlo, con [`traducir`]. Así también cambia lo que ya está
//! guardado. Esos textos llevan `msgctxt "modulo"` en el catálogo, o "previa" si pueden salir como último
//! mensaje en la lista de chats: ahí va también lo que escribe la gente, que no se toca.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

// Para usar `t!` también aquí, en los tests.
extern crate self as zumby_i18n;

pub use zumby_i18n_macro::t;

/// Un texto que se guarda en español y se traduce al mostrarlo, con [`t()`] (en constantes).
#[macro_export]
macro_rules! marca {
    ($texto:literal) => {
        $texto
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Idioma {
    Espanol = 0,
    Ingles = 1,
}

impl Idioma {
    /// Como en `preferencias.json` y en las carpetas de `idiomas/`.
    pub fn codigo(self) -> &'static str {
        match self {
            Idioma::Espanol => "es",
            Idioma::Ingles => "en",
        }
    }

    /// El de un código (`en`, `en-GB`, `es_MX`…); si no lo hay, inglés.
    pub fn de(codigo: &str) -> Self {
        match codigo.split(['-', '_', '.']).next() {
            // En las otras lenguas de España se entiende mejor el español.
            Some("es" | "ca" | "gl" | "eu") => Idioma::Espanol,
            _ => Idioma::Ingles,
        }
    }

    /// El del sistema.
    pub fn del_sistema() -> Self {
        sys_locale::get_locale().map_or(Idioma::Espanol, |l| Self::de(&l))
    }
}

/// Con esto le dice la app a los procesos que lanza en qué idioma van.
pub const VARIABLE: &str = "ZUMBY_IDIOMA";

static ACTUAL: AtomicU8 = AtomicU8::new(Idioma::Espanol as u8);

pub fn poner(idioma: Idioma) {
    ACTUAL.store(idioma as u8, Ordering::Relaxed);
}

pub fn actual() -> Idioma {
    if ACTUAL.load(Ordering::Relaxed) == Idioma::Ingles as u8 { Idioma::Ingles } else { Idioma::Espanol }
}

/// El separador de los decimales: «2,4 MB».
pub fn coma() -> &'static str {
    if actual() == Idioma::Ingles { "." } else { "," }
}

/// El de los miles: «25.227».
pub fn punto_de_miles() -> &'static str {
    if actual() == Idioma::Ingles { "," } else { "." }
}

static INGLES: LazyLock<Catalogo> =
    LazyLock::new(|| Catalogo::leer(include_str!("../idiomas/en/LC_MESSAGES/zumby-app.po")));

#[derive(Default)]
struct Catalogo {
    textos: HashMap<String, String>,
    modulos: DeModulos,
    previas: DeModulos,
}

/// Lo que escriben los módulos y el núcleo: tal cual y, si tiene huecos, por trozos.
#[derive(Default)]
struct DeModulos {
    enteros: HashMap<String, String>,
    plantillas: Vec<Plantilla>,
}

struct Plantilla {
    /// Lo que va entre los huecos (uno más que huecos).
    trozos: Vec<String>,
    /// Los nombres de los huecos, en el orden del español. Solo en los de los errores (`e`) puede
    /// ir otro de estos textos; en los demás va lo que ha escrito alguien.
    huecos: Vec<String>,
    traduccion: String,
}

impl Catalogo {
    fn leer(po: &str) -> Self {
        let mut c = Self::default();
        for Entrada { contexto, id, traduccion } in entradas(po) {
            if traduccion.is_empty() || id.is_empty() {
                continue;
            }
            let grupo = match contexto.as_deref() {
                Some("modulo") => &mut c.modulos,
                Some("previa") => &mut c.previas,
                _ => {
                    c.textos.insert(id, traduccion);
                    continue;
                }
            };
            let (trozos, huecos) = partir(&id);
            if huecos.is_empty() {
                grupo.enteros.insert(id, traduccion);
            } else {
                grupo.plantillas.push(Plantilla { trozos, huecos, traduccion });
            }
        }
        for g in [&mut c.modulos, &mut c.previas] {
            // Las que más texto fijo tienen, primero.
            g.plantillas.sort_by_key(|p| std::cmp::Reverse(p.trozos.iter().map(String::len).sum::<usize>()));
        }
        c
    }
}

struct Entrada {
    contexto: Option<String>,
    id: String,
    traduccion: String,
}

/// Lo justo de un `.po`: `msgctxt`, `msgid` y `msgstr`, con sus líneas seguidas.
fn entradas(po: &str) -> Vec<Entrada> {
    let mut v = Vec::new();
    let mut e = Entrada { contexto: None, id: String::new(), traduccion: String::new() };
    let mut campo = 0;
    for linea in po.lines().map(str::trim) {
        let (nuevo, resto) = if let Some(r) = linea.strip_prefix("msgctxt ") {
            (1, r)
        } else if let Some(r) = linea.strip_prefix("msgid ") {
            (2, r)
        } else if let Some(r) = linea.strip_prefix("msgstr ") {
            (3, r)
        } else if linea.starts_with('"') {
            (campo, linea)
        } else {
            continue;
        };
        if campo == 3 && nuevo < 3 {
            v.push(std::mem::replace(&mut e, Entrada { contexto: None, id: String::new(), traduccion: String::new() }));
        }
        campo = nuevo;
        let texto = sin_comillas(resto);
        match campo {
            1 => e.contexto.get_or_insert_default().push_str(&texto),
            2 => e.id.push_str(&texto),
            _ => e.traduccion.push_str(&texto),
        }
    }
    v.push(e);
    v
}

fn sin_comillas(texto: &str) -> String {
    let dentro = texto.trim().trim_start_matches('"');
    let dentro = dentro.strip_suffix('"').unwrap_or(dentro);
    let mut s = String::with_capacity(dentro.len());
    let mut c = dentro.chars();
    while let Some(x) = c.next() {
        match x {
            '\\' => match c.next() {
                Some('n') => s.push('\n'),
                Some('t') => s.push('\t'),
                Some(y) => s.push(y),
                None => {}
            },
            _ => s.push(x),
        }
    }
    s
}

/// Lo fijo de un texto y los nombres de sus huecos. Los `{}` se numeran.
fn partir(texto: &str) -> (Vec<String>, Vec<String>) {
    let (mut trozos, mut huecos) = (vec![String::new()], Vec::new());
    let mut c = texto.chars().peekable();
    let mut sueltos = 0;
    while let Some(x) = c.next() {
        if (x == '{' || x == '}') && c.peek() == Some(&x) {
            c.next();
        } else if x == '{' {
            let nombre: String = c.by_ref().take_while(|y| *y != '}').collect();
            huecos.push(if nombre.is_empty() { sueltos.to_string() } else { nombre.clone() });
            sueltos += u32::from(nombre.is_empty());
            trozos.push(String::new());
            continue;
        }
        trozos.last_mut().expect("siempre hay uno").push(x);
    }
    (trozos, huecos)
}

/// Pone los valores en los huecos del texto.
fn rellenar(texto: &str, valores: &[(String, String)]) -> String {
    let (trozos, huecos) = partir(texto);
    let mut s = String::with_capacity(texto.len() + 16);
    for (i, trozo) in trozos.iter().enumerate() {
        s.push_str(trozo);
        if let Some((_, v)) = huecos.get(i).and_then(|h| valores.iter().find(|(n, _)| n == h)) {
            s.push_str(v);
        }
    }
    s
}

/// El texto en el idioma actual. Mejor con `t!("…")`.
pub fn t(texto: &'static str) -> &'static str {
    match actual() {
        Idioma::Espanol => texto,
        Idioma::Ingles => INGLES.textos.get(texto).map_or(texto, String::as_str),
    }
}

/// Lo mismo, con huecos (vacío el nombre, `{}`). Los errores (`e`, `error`), que vienen de un módulo
/// o del núcleo, también se traducen.
pub fn con(texto: &'static str, valores: &[(&str, &dyn Display)]) -> String {
    let mut sueltos = 0;
    let valores: Vec<(String, String)> = valores
        .iter()
        .map(|(nombre, valor)| {
            let valor = valor.to_string();
            match *nombre {
                "" => {
                    sueltos += 1;
                    ((sueltos - 1).to_string(), valor)
                }
                "e" | "error" => (nombre.to_string(), traducir(&valor)),
                _ => (nombre.to_string(), valor),
            }
        })
        .collect();
    rellenar(t(texto), &valores)
}

/// Traduce algo que ha escrito un módulo o el núcleo en español. Lo que no conoce lo deja igual.
pub fn traducir(texto: &str) -> String {
    match actual() {
        Idioma::Espanol => texto.to_string(),
        Idioma::Ingles => INGLES.traducir(texto),
    }
}

/// Lo mismo, con el último mensaje de un chat: solo lo que no puede haber escrito alguien.
pub fn traducir_previa(texto: &str) -> String {
    match actual() {
        Idioma::Espanol => texto.to_string(),
        Idioma::Ingles => INGLES.traducir_con(&[&INGLES.previas], texto).unwrap_or_else(|| texto.to_string()),
    }
}

impl Catalogo {
    fn traducir(&self, texto: &str) -> String {
        self.traducir_con(&[&self.modulos, &self.previas], texto).unwrap_or_else(|| texto.to_string())
    }

    fn traducir_con(&self, grupos: &[&DeModulos], texto: &str) -> Option<String> {
        if let Some(t) = grupos.iter().find_map(|g| g.enteros.get(texto)) {
            return Some(t.clone());
        }
        for p in grupos.iter().flat_map(|g| &g.plantillas) {
            if let Some(valores) = p.encaja(texto) {
                // Dentro puede ir otro de estos textos («No se pudo enviar: la cuenta no…»).
                let valor = |h: &str, v: &str| if h == "e" { self.traducir(v) } else { v.to_string() };
                let valores: Vec<_> = p.huecos.iter().zip(valores).map(|(h, v)| (h.clone(), valor(h, v))).collect();
                return Some(rellenar(&p.traduccion, &valores));
            }
        }
        None
    }
}

impl Plantilla {
    /// Lo que hay en cada hueco, si el texto tiene esta forma.
    fn encaja<'a>(&self, texto: &'a str) -> Option<Vec<&'a str>> {
        let (primero, resto) = self.trozos.split_first()?;
        let mut queda = texto.strip_prefix(primero.as_str())?;
        let mut valores = Vec::with_capacity(self.huecos.len());
        for (i, trozo) in resto.iter().enumerate() {
            let hasta = if i + 1 == resto.len() {
                queda.ends_with(trozo.as_str()).then(|| queda.len() - trozo.len())?
            } else {
                queda.find(trozo.as_str())?
            };
            if hasta == 0 {
                return None;
            }
            valores.push(&queda[..hasta]);
            queda = &queda[hasta + trozo.len()..];
        }
        Some(valores)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PO: &str = r#"
msgid ""
msgstr "Content-Type: text/plain; charset=UTF-8\n"

msgid "Hola, {nombre}"
msgstr "Hello, {nombre}"

msgid "{} de {}"
msgstr "{0} of {1}"

msgid ""
"Dos "
"líneas\n"
msgstr "Two lines\n"

msgctxt "modulo"
msgid "No se pudo enviar: {e}"
msgstr "Could not send it: {e}"

msgctxt "modulo"
msgid "la cuenta no está conectada"
msgstr "the account is not connected"

msgctxt "modulo"
msgid "Ha cambiado el nombre a «{}»"
msgstr "Changed the name to “{}”"
"#;

    #[test]
    fn leer_y_traducir() {
        let c = Catalogo::leer(PO);
        assert_eq!(c.textos["Dos líneas\n"], "Two lines\n");
        assert_eq!(c.textos.len(), 3);
        let v = |n: &str, x: &str| (n.to_string(), x.to_string());
        assert_eq!(rellenar(&c.textos["Hola, {nombre}"], &[v("nombre", "Ana")]), "Hello, Ana");
        assert_eq!(rellenar(&c.textos["{} de {}"], &[v("0", "3"), v("1", "12")]), "3 of 12");
        // Lo de los módulos, también uno dentro de otro.
        assert_eq!(
            c.traducir("No se pudo enviar: la cuenta no está conectada"),
            "Could not send it: the account is not connected"
        );
        assert_eq!(c.traducir("Ha cambiado el nombre a «Los de siempre»"), "Changed the name to “Los de siempre”");
        assert_eq!(c.traducir("Hola, {nombre}"), "Hola, {nombre}", "los demás no");
        assert_eq!(c.traducir("cualquier otra cosa"), "cualquier otra cosa");
    }

    #[test]
    fn la_macro() {
        let nombre = "Ana";
        assert_eq!(t!("Hola"), "Hola");
        assert_eq!(t!("Hola, {nombre}"), "Hola, Ana");
        assert_eq!(t!("{} de {}", 1 + 2, "12"), "3 de 12");
        assert_eq!(t!("{a} y {}", 2, a = nombre), "Ana y 2");
    }

    #[test]
    fn idiomas_del_sistema() {
        assert_eq!(Idioma::de("es-MX"), Idioma::Espanol);
        assert_eq!(Idioma::de("ca_ES.UTF-8"), Idioma::Espanol);
        assert_eq!(Idioma::de("en-GB"), Idioma::Ingles);
        assert_eq!(Idioma::de("fr"), Idioma::Ingles);
    }
}
