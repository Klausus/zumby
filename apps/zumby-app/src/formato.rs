//! Formato del texto que se escribe (CLAUDE.md §7): marcas como las de WhatsApp en el cuadro de
//! escribir ↔ modelo común con entidades.
//!
//! | Marca | Formato |
//! |---|---|
//! | `*negrita*` (o `**`) | negrita |
//! | `_cursiva_` | cursiva |
//! | `__subrayado__` | subrayado |
//! | `~tachado~` (o `~~`) | tachado |
//! | `` `código` `` y ```` ```bloque``` ```` | código |
//! | `||oculto||` | spoiler |
//! | `[texto](https://…)` | enlace |
//! | `> ` al principio de una línea | cita |
//!
//! Una marca solo cuenta pegada al texto por dentro y separada de las letras por fuera: así
//! `5 * 3`, `nombre_de_fichero`, `^_^` y las direcciones web se quedan como están.

use zumby_core::protocolo::{EntityKind, FormattedText, TextEntity};

/// De más larga a más corta: `**` antes que `*`.
const MARCAS: [(&str, EntityKind); 7] = [
    ("**", EntityKind::Bold),
    ("__", EntityKind::Underline),
    ("~~", EntityKind::Strikethrough),
    ("||", EntityKind::Spoiler),
    ("*", EntityKind::Bold),
    ("_", EntityKind::Italic),
    ("~", EntityKind::Strikethrough),
];

#[derive(Default)]
struct Salida {
    texto: String,
    utf16: u32,
    entidades: Vec<TextEntity>,
}

impl Salida {
    fn poner(&mut self, c: char) {
        self.texto.push(c);
        self.utf16 += c.len_utf16() as u32;
    }

    /// Dónde empieza una entidad: el desplazamiento y su sitio en la lista (antes de las que
    /// vayan dentro).
    fn aqui(&self) -> (u32, usize) {
        (self.utf16, self.entidades.len())
    }

    fn marcar(&mut self, (desde, sitio): (u32, usize), kind: EntityKind) {
        if self.utf16 > desde {
            self.entidades.insert(sitio, TextEntity { offset: desde, length: self.utf16 - desde, kind });
        }
    }
}

/// Lo escrito, con las marcas convertidas en entidades (en unidades UTF-16).
pub fn leer(escrito: &str) -> FormattedText {
    let c: Vec<char> = escrito.chars().collect();
    let mut s = Salida::default();
    // Las citas van por líneas; los bloques de código pueden llevar líneas que empiecen por «>».
    let mut i = 0;
    let mut pendiente = 0;
    while i < c.len() {
        if let Some(fin) = bloque(&c, i) {
            i = fin;
            continue;
        }
        let principio_de_linea = i == 0 || c[i - 1] == '\n';
        if principio_de_linea && es_cita(&c, i) {
            en_linea(&c[pendiente..i], None, None, &mut s);
            let desde = s.aqui();
            let mut citado: Vec<char> = Vec::new();
            while es_cita(&c, i) {
                let fin = fin_de_linea(&c, i);
                if !citado.is_empty() {
                    citado.push('\n');
                }
                citado.extend(&c[i + 2..fin]);
                i = (fin + 1).min(c.len());
            }
            en_linea(&citado, None, None, &mut s);
            s.marcar(desde, EntityKind::Quote);
            // El salto de línea de detrás de la cita no es parte de ella.
            pendiente = if i > 0 && c[i - 1] == '\n' { i - 1 } else { i };
            continue;
        }
        i += 1;
    }
    en_linea(&c[pendiente..], None, None, &mut s);
    s.entidades.sort_by_key(|e| (e.offset, std::cmp::Reverse(e.length)));
    FormattedText { text: s.texto, entities: s.entidades }
}

fn es_cita(c: &[char], i: usize) -> bool {
    c.get(i) == Some(&'>') && c.get(i + 1) == Some(&' ') && fin_de_linea(c, i) > i + 2
}

fn fin_de_linea(c: &[char], i: usize) -> usize {
    c[i..].iter().position(|x| *x == '\n').map_or(c.len(), |f| i + f)
}

fn empieza(c: &[char], i: usize, marca: &str) -> bool {
    marca.chars().enumerate().all(|(k, m)| c.get(i + k) == Some(&m))
}

fn en_linea(c: &[char], antes: Option<char>, despues: Option<char>, s: &mut Salida) {
    let mut i = 0;
    while i < c.len() {
        let previo = if i == 0 { antes } else { Some(c[i - 1]) };
        // Lo que no lleva formato dentro: código, enlaces y direcciones.
        if let Some(fin) = bloque(c, i) {
            let desde = s.aqui();
            let (lenguaje, dentro) = lenguaje(&c[i + 3..fin - 3]);
            dentro.iter().for_each(|x| s.poner(*x));
            s.marcar(desde, EntityKind::Pre { language: lenguaje });
            i = fin;
            continue;
        }
        if let Some(fin) = codigo(c, i) {
            let desde = s.aqui();
            c[i + 1..fin - 1].iter().for_each(|x| s.poner(*x));
            s.marcar(desde, EntityKind::Code);
            i = fin;
            continue;
        }
        if let Some((cierre, fin, url)) = enlace(c, i) {
            let desde = s.aqui();
            en_linea(&c[i + 1..cierre], Some('['), Some(']'), s);
            s.marcar(desde, EntityKind::TextUrl { url });
            i = fin;
            continue;
        }
        if let Some(fin) = direccion(c, i, previo) {
            c[i..fin].iter().for_each(|x| s.poner(*x));
            i = fin;
            continue;
        }
        let abre = previo.is_none_or(|p| p.is_whitespace() || "([{«\"'¿¡“‘—*_~|".contains(p));
        let par = MARCAS.iter().filter(|(m, _)| abre && empieza(c, i, m)).find_map(|(m, k)| {
            let largo = m.chars().count();
            cierre(c, i + largo, m, despues).map(|f| (i + largo, f, largo, k.clone()))
        });
        if let Some((inicio, fin, largo, kind)) = par {
            let desde = s.aqui();
            en_linea(&c[inicio..fin], Some(c[i]), Some(c[i]), s);
            s.marcar(desde, kind);
            i = fin + largo;
            continue;
        }
        s.poner(c[i]);
        i += 1;
    }
}

/// Dónde está la marca de cierre de la que se abrió justo antes de `inicio`.
fn cierre(c: &[char], inicio: usize, marca: &str, despues: Option<char>) -> Option<usize> {
    let largo = marca.chars().count();
    let signo = marca.chars().next()?;
    if c.get(inicio).is_none_or(|x| x.is_whitespace()) || (largo == 1 && c[inicio] == signo) {
        return None;
    }
    let mut j = inicio;
    while j < c.len() {
        let previo = if j == 0 { None } else { Some(c[j - 1]) };
        if let Some(fin) = bloque(c, j).or_else(|| codigo(c, j)).or_else(|| direccion(c, j, previo)) {
            j = fin;
            continue;
        }
        if j > inicio && empieza(c, j, marca) && !c[j - 1].is_whitespace() {
            let siguiente = c.get(j + largo).copied().or(despues);
            // Con una marca doble al lado (`*a **b***`), esta no es la suya.
            let suelta = c.get(j + largo) != Some(&signo) && (largo == 2 || c[j - 1] != signo);
            let fuera = siguiente.is_none_or(|x| x.is_whitespace() || ".,;:!?)]}»\"'”’…—*_~|".contains(x));
            let con_algo = c[inicio..j].iter().any(|x| !x.is_whitespace() && !"*_~|".contains(*x));
            if suelta && fuera && con_algo {
                return Some(j);
            }
        }
        j += 1;
    }
    None
}

/// Un bloque ```` ```…``` ```` que empieza en `i`: dónde acaba.
fn bloque(c: &[char], i: usize) -> Option<usize> {
    if !empieza(c, i, "```") {
        return None;
    }
    let fin = (i + 3..c.len()).find(|j| empieza(c, *j, "```"))?;
    c[i + 3..fin].iter().any(|x| !x.is_whitespace()).then_some(fin + 3)
}

/// Separa el lenguaje (```` ```rust ````) y quita los saltos de línea de los extremos.
fn lenguaje(c: &[char]) -> (Option<String>, &[char]) {
    let primera = fin_de_linea(c, 0);
    let nombre: String = c[..primera].iter().collect();
    let es_nombre = !nombre.is_empty()
        && nombre.len() <= 20
        && nombre.chars().all(|x| x.is_ascii_alphanumeric() || "+#-".contains(x));
    let hay_mas = c.get(primera..).is_some_and(|r| r.iter().any(|x| !x.is_whitespace()));
    let (lenguaje, mut dentro) =
        if es_nombre && primera < c.len() && hay_mas { (Some(nombre), &c[primera..]) } else { (None, c) };
    if dentro.first() == Some(&'\n') {
        dentro = &dentro[1..];
    }
    if dentro.last() == Some(&'\n') {
        dentro = &dentro[..dentro.len() - 1];
    }
    (lenguaje, dentro)
}

fn codigo(c: &[char], i: usize) -> Option<usize> {
    if c.get(i) != Some(&'`') || c.get(i + 1).is_none_or(|x| *x == '`') {
        return None;
    }
    let fin = (i + 1..c.len()).take_while(|j| c[*j] != '\n').find(|j| c[*j] == '`')?;
    c[i + 1..fin].iter().any(|x| !x.is_whitespace()).then_some(fin + 1)
}

/// `[texto](dirección)` en `i`: el `]`, el final y la dirección.
fn enlace(c: &[char], i: usize) -> Option<(usize, usize, String)> {
    if c.get(i) != Some(&'[') {
        return None;
    }
    let cierre = (i + 1..c.len()).take_while(|j| c[*j] != '\n').find(|j| c[*j] == ']' && c.get(j + 1) == Some(&'('))?;
    let mut nivel = 0;
    let fin = (cierre + 1..c.len()).take_while(|j| !c[*j].is_whitespace()).find(|j| {
        nivel += match c[*j] {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        nivel == 0
    })?;
    let url: String = c[cierre + 2..fin].iter().collect();
    let url = url_completa(&url)?;
    c[i + 1..cierre].iter().any(|x| !x.is_whitespace()).then_some((cierre, fin + 1, url))
}

/// La dirección con `https://` si no lo lleva; `None` si no es una web.
fn url_completa(url: &str) -> Option<String> {
    let minusculas = url.to_lowercase();
    if let Some(resto) = minusculas.strip_prefix("https://").or_else(|| minusculas.strip_prefix("http://")) {
        return (!resto.is_empty()).then(|| url.to_string());
    }
    let servidor = minusculas.split(['/', '?', '#']).next()?;
    let (nombre, dominio) = servidor.rsplit_once('.')?;
    (!nombre.is_empty() && dominio.len() >= 2 && dominio.chars().all(char::is_alphabetic) && !url.contains(':'))
        .then(|| format!("https://{url}"))
}

/// Una dirección escrita tal cual: sus `_` y `*` no son marcas (salvo las del final).
fn direccion(c: &[char], i: usize, previo: Option<char>) -> Option<usize> {
    if previo.is_some_and(char::is_alphanumeric) || !["https://", "http://", "www."].iter().any(|p| empieza(c, i, p)) {
        return None;
    }
    let mut fin = (i..c.len()).find(|j| c[*j].is_whitespace()).unwrap_or(c.len());
    while fin > i && "*_~|.,;:!?)]»\"'".contains(c[fin - 1]) {
        fin -= 1;
    }
    Some(fin)
}

/// Lo contrario de [`leer`]: el texto con marcas, para editarlo. El segundo valor dice si al
/// volver a leerlo queda igual (si no, algo del formato puede cambiar al guardar).
pub fn escribir(t: &FormattedText) -> (String, bool) {
    // Las que se pueden escribir, sin espacios en los extremos. Una dirección tal cual no lleva
    // marcas y las menciones las pone el servicio.
    let unidades: Vec<u16> = t.text.encode_utf16().collect();
    let blanco =
        |i: u32| unidades.get(i as usize).and_then(|u| char::from_u32(u32::from(*u))).is_some_and(char::is_whitespace);
    let mut entidades: Vec<(u32, u32, &EntityKind)> = Vec::new();
    for e in &t.entities {
        let (mut desde, mut hasta) = (e.offset, (e.offset + e.length).min(unidades.len() as u32));
        while desde < hasta && blanco(desde) {
            desde += 1;
        }
        while hasta > desde && blanco(hasta - 1) {
            hasta -= 1;
        }
        let tal_cual = match &e.kind {
            EntityKind::Mention | EntityKind::BotCommand => true,
            EntityKind::TextUrl { url } => {
                let visto = String::from_utf16_lossy(&unidades[desde.min(hasta) as usize..hasta as usize]);
                let simple = |u: &str| {
                    let u = u.to_lowercase();
                    let u = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(&u);
                    u.trim_end_matches('/').to_string()
                };
                simple(&visto) == simple(url)
            }
            _ => false,
        };
        if desde < hasta && !tal_cual {
            entidades.push((desde, hasta, &e.kind));
        }
    }
    entidades.sort_by_key(|(desde, hasta, _)| (*desde, std::cmp::Reverse(*hasta)));

    let mut salida = String::with_capacity(t.text.len() + 16);
    let mut abiertas: Vec<(u32, &EntityKind)> = Vec::new();
    let (mut siguiente, mut i) = (0, 0u32);
    let mut citando = false;
    let cerrar = |abiertas: &mut Vec<(u32, &EntityKind)>, i: u32, salida: &mut String| {
        while abiertas.last().is_some_and(|(hasta, _)| *hasta <= i) {
            let (_, k) = abiertas.pop().expect("hay una");
            salida.push_str(&marcas(k).1);
        }
    };
    for c in t.text.chars() {
        cerrar(&mut abiertas, i, &mut salida);
        while let Some((desde, hasta, k)) = entidades.get(siguiente).filter(|e| e.0 <= i) {
            debug_assert!(desde <= hasta);
            if matches!(k, EntityKind::Quote) {
                salida.push_str("> ");
                citando = true;
            }
            salida.push_str(&marcas(k).0);
            abiertas.push((*hasta, k));
            siguiente += 1;
        }
        citando = citando && abiertas.iter().any(|(_, k)| matches!(k, EntityKind::Quote));
        salida.push(c);
        if c == '\n' && citando {
            salida.push_str("> ");
        }
        i += c.len_utf16() as u32;
    }
    cerrar(&mut abiertas, u32::MAX, &mut salida);

    let vuelta = leer(&salida);
    let mut otras: Vec<(u32, u32, &EntityKind)> =
        vuelta.entities.iter().map(|e| (e.offset, e.offset + e.length, &e.kind)).collect();
    let orden = |v: &mut Vec<(u32, u32, &EntityKind)>| v.sort_by_key(|(d, h, k)| (*d, *h, format!("{k:?}")));
    orden(&mut otras);
    orden(&mut entidades);
    let igual = vuelta.text == t.text && otras == entidades;
    (salida, igual)
}

/// La marca que abre y la que cierra.
fn marcas(k: &EntityKind) -> (String, String) {
    let dos = |m: &str| (m.to_string(), m.to_string());
    match k {
        EntityKind::Bold => dos("*"),
        EntityKind::Italic => dos("_"),
        EntityKind::Underline => dos("__"),
        EntityKind::Strikethrough => dos("~"),
        EntityKind::Spoiler => dos("||"),
        EntityKind::Code => dos("`"),
        EntityKind::Pre { language: None } => dos("```"),
        EntityKind::Pre { language: Some(l) } => (format!("```{l}\n"), "```".into()),
        EntityKind::TextUrl { url } => ("[".into(), format!("]({url})")),
        EntityKind::Quote | EntityKind::Mention | EntityKind::BotCommand => dos(""),
    }
}

/// Un botón de la barra de formato sobre lo seleccionado (`a` y `b`, en bytes, en cualquier
/// orden): el texto nuevo y lo que queda seleccionado. Sin selección, pone las marcas y deja el
/// cursor en medio. Si ya tenía ese formato, se lo quita.
pub fn aplicar(texto: &str, a: usize, b: usize, tipo: &str) -> (String, usize, usize) {
    let dentro = |i: usize| {
        let mut i = i.min(texto.len());
        while !texto.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let (mut a, mut b) = (dentro(a.min(b)), dentro(a.max(b)));
    let elegido = &texto[a..b];
    if !elegido.trim().is_empty() {
        a += elegido.len() - elegido.trim_start().len();
        b -= elegido.len() - elegido.trim_end().len();
    } else {
        b = a;
    }
    let (antes, elegido, despues) = (&texto[..a], &texto[a..b], &texto[b..]);
    let marca = match tipo {
        "negrita" => "*",
        "cursiva" => "_",
        "subrayado" => "__",
        "tachado" => "~",
        "spoiler" => "||",
        "codigo" if elegido.contains('\n') => "```",
        "codigo" => "`",
        "cita" => {
            // Las líneas enteras de la selección.
            let inicio = antes.rfind('\n').map_or(0, |i| i + 1);
            let fin = b + despues.find('\n').unwrap_or(despues.len());
            let lineas: Vec<&str> = texto[inicio..fin].split('\n').collect();
            let quitar = lineas.iter().all(|l| l.starts_with("> "));
            let nuevas: Vec<String> =
                lineas.iter().map(|l| if quitar { l[2..].to_string() } else { format!("> {l}") }).collect();
            let nuevas = nuevas.join("\n");
            let final_ = inicio + nuevas.len();
            return (format!("{}{nuevas}{}", &texto[..inicio], &texto[fin..]), final_, final_);
        }
        "enlace" => {
            // Con una dirección seleccionada, falta el texto; si no, la dirección.
            if let Some(url) = url_completa(elegido).filter(|_| !elegido.contains(char::is_whitespace)) {
                let nuevo = format!("{antes}[texto]({url}){despues}");
                return (nuevo, a + 1, a + 1 + "texto".len());
            }
            let visible = if elegido.is_empty() { "texto" } else { elegido };
            let nuevo = format!("{antes}[{visible}](https://){despues}");
            let direccion = a + 1 + visible.len() + 2;
            return (nuevo, direccion, direccion + "https://".len());
        }
        _ => return (texto.to_string(), a, b),
    };
    let n = marca.len();
    let signo = &marca[..1];
    // `_` no debe confundirse con la mitad de `__`.
    let exacta = |fuera_antes: &str, fuera_despues: &str| {
        n > 1 || !(fuera_antes.ends_with(signo) || fuera_despues.starts_with(signo))
    };
    if let (Some(x), Some(y)) = (antes.strip_suffix(marca), despues.strip_prefix(marca))
        && exacta(x, y)
    {
        return (format!("{x}{elegido}{y}"), a - n, b - n);
    }
    if let Some(medio) = elegido.strip_prefix(marca).and_then(|e| e.strip_suffix(marca))
        && !medio.is_empty()
        && exacta(if medio.starts_with(signo) { signo } else { "" }, "")
    {
        return (format!("{antes}{medio}{despues}"), a, b - 2 * n);
    }
    (format!("{antes}{marca}{elegido}{marca}{despues}"), a + n, b + n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use EntityKind::*;

    /// El texto y sus entidades como (tramo, tipo).
    fn leido(escrito: &str) -> (String, Vec<(String, EntityKind)>) {
        let t = leer(escrito);
        let u: Vec<u16> = t.text.encode_utf16().collect();
        let tramo = |e: &TextEntity| String::from_utf16_lossy(&u[e.offset as usize..(e.offset + e.length) as usize]);
        let e = t.entities.iter().map(|e| (tramo(e), e.kind.clone())).collect();
        (t.text, e)
    }

    fn comprobar(escrito: &str, texto: &str, entidades: &[(&str, EntityKind)]) {
        let esperado = entidades.iter().map(|(t, k)| (t.to_string(), k.clone())).collect::<Vec<_>>();
        assert_eq!(leido(escrito), (texto.to_string(), esperado), "{escrito}");
    }

    #[test]
    fn marcas_sencillas_y_anidadas() {
        comprobar("😀 *hola* y _adiós_.", "😀 hola y adiós.", &[("hola", Bold), ("adiós", Italic)]);
        comprobar(
            "**a** ~b~ ~~c~~ __d__ ||e||",
            "a b c d e",
            &[("a", Bold), ("b", Strikethrough), ("c", Strikethrough), ("d", Underline), ("e", Spoiler)],
        );
        comprobar("*muy _bien_ hecho*", "muy bien hecho", &[("muy bien hecho", Bold), ("bien", Italic)]);
        comprobar("*_los dos_*", "los dos", &[("los dos", Bold), ("los dos", Italic)]);
        comprobar("***a***", "a", &[("a", Bold), ("a", Bold)]);
        comprobar("(*a*), «_b_»", "(a), «b»", &[("a", Bold), ("b", Italic)]);
        comprobar("*dos\nlíneas*", "dos\nlíneas", &[("dos\nlíneas", Bold)]);
    }

    #[test]
    fn lo_que_no_es_formato() {
        for t in [
            "5 * 3 * 2 = 30",
            "5*3*2",
            "nombre_de_fichero_largo",
            "^_^ hola ^_^",
            "-_- vale -_-",
            "¯\\_(ツ)_/¯",
            "* uno\n* dos",
            "~5 euros o ~6",
            "****",
            "_____",
            "* hola*",
            "*hola *",
            "https://a.es/x_y_z?q=*b* y ya",
            "[nota](sin enlace) [otra](nota) [x]",
            "``` ```",
            "a || b || c",
            ">sin espacio",
            "📳",
            "",
        ] {
            comprobar(t, t, &[]);
        }
    }

    #[test]
    fn codigo_enlaces_y_citas() {
        comprobar("usa `a *b* c` ya", "usa a *b* c ya", &[("a *b* c", Code)]);
        comprobar("```rust\nlet x = 1;\n```", "let x = 1;", &[("let x = 1;", Pre { language: Some("rust".into()) })]);
        comprobar("```\n> a_b_\n```", "> a_b_", &[("> a_b_", Pre { language: None })]);
        let url = |u: &str| TextUrl { url: u.into() };
        comprobar(
            "[mi *web*](ejemplo.es/a_(b))!",
            "mi web!",
            &[("mi web", url("https://ejemplo.es/a_(b)")), ("web", Bold)],
        );
        comprobar("*https://a.es/x_y*", "https://a.es/x_y", &[("https://a.es/x_y", Bold)]);
        comprobar(
            "dijo\n> hola *tú*\n> y más\nvale",
            "dijo\nhola tú\ny más\nvale",
            &[("hola tú\ny más", Quote), ("tú", Bold)],
        );
    }

    #[test]
    fn ida_y_vuelta() {
        for t in [
            "😀 *hola* y _adiós_.",
            "*muy _bien_ hecho* ~no~ __sí__ ||oculto||",
            "*_los dos_*",
            "`a*b*` y ```rust\nlet x = 1;```",
            "[mi web](https://ejemplo.es/a) y https://otra.es/x_y",
            "dijo\n> hola *tú*\n> y más\nvale",
            "> solo cita",
        ] {
            let (escrito, igual) = escribir(&leer(t));
            assert_eq!((escrito.as_str(), igual), (t, true));
        }
        // Espacios en los extremos (los clientes los dejan) y la dirección que marca el servicio.
        let e = |offset, length, kind| TextEntity { offset, length, kind };
        let t = FormattedText { text: "hola tú".into(), entities: vec![e(0, 5, Bold)] };
        assert_eq!(escribir(&t), ("*hola* tú".into(), true));
        let t = FormattedText { text: "ve a a.es".into(), entities: vec![e(5, 4, url_de("https://a.es/"))] };
        assert_eq!(escribir(&t), ("ve a a.es".into(), true));
        // Unas marcas escritas sin formato pasarían a tenerlo: se avisa.
        assert_eq!(escribir(&FormattedText::plain("*hola*")), ("*hola*".into(), false));
        // Negrita en media palabra: no se puede escribir con marcas.
        let t = FormattedText { text: "palabra".into(), entities: vec![e(0, 3, Bold)] };
        assert!(!escribir(&t).1);
    }

    fn url_de(u: &str) -> EntityKind {
        TextUrl { url: u.into() }
    }

    #[test]
    fn botones_de_la_barra() {
        let a = |t: &str, i, f, k: &str| aplicar(t, i, f, k);
        assert_eq!(a("hola tú", 0, 5, "negrita"), ("*hola* tú".into(), 1, 5));
        // Otra vez: se quita, con las marcas fuera o dentro de la selección.
        assert_eq!(a("*hola* tú", 5, 1, "negrita"), ("hola tú".into(), 0, 4));
        assert_eq!(a("*hola* tú", 0, 6, "negrita"), ("hola tú".into(), 0, 4));
        // Cursiva dentro de un subrayado: no le quita media marca.
        assert_eq!(a("__hola__", 2, 6, "cursiva"), ("___hola___".into(), 3, 7));
        assert_eq!(a("", 0, 0, "tachado"), ("~~".into(), 1, 1));
        assert_eq!(a("a\nb", 0, 3, "codigo"), ("```a\nb```".into(), 3, 6));
        assert_eq!(a("mi web", 3, 6, "enlace"), ("mi [web](https://)".into(), 9, 17));
        assert_eq!(a("ve a a.es", 5, 9, "enlace"), ("ve a [texto](https://a.es)".into(), 6, 11));
        assert_eq!(a("uno\ndos", 5, 5, "cita"), ("uno\n> dos".into(), 9, 9));
        assert_eq!(a("> uno\n> dos", 0, 11, "cita"), ("uno\ndos".into(), 7, 7));
        assert_eq!(a("ñ", 1, 1, "negrita").0, "**ñ");
    }
}
