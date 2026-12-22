//! Los metadatos de una página: Open Graph, Twitter Cards, `<title>` e iconos. No es un
//! analizador de HTML completo: recorre las etiquetas y se queda con las que interesan.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Metadatos {
    /// `property` o `name` en minúsculas → `content` (el primero que sale).
    meta: HashMap<String, String>,
    titulo: Option<String>,
    /// Iconos que se saben dibujar (sin SVG), del más grande al más pequeño.
    pub iconos: Vec<String>,
}

impl Metadatos {
    /// El primero de `nombres` que no esté vacío.
    pub fn dato(&self, nombres: &[&str]) -> Option<String> {
        nombres.iter().find_map(|n| self.meta.get(*n)).cloned()
    }

    pub fn titulo(&self) -> Option<String> {
        self.dato(&["og:title", "twitter:title"]).or_else(|| self.titulo.clone())
    }
}

pub fn leer(html: &str) -> Metadatos {
    let mut m = Metadatos::default();
    let mut iconos: Vec<(u32, String)> = Vec::new();
    let mut resto = html;
    while let Some(i) = resto.find('<') {
        resto = &resto[i..];
        if resto.starts_with("<!--") {
            resto = resto.find("-->").map_or("", |f| &resto[f + 3..]);
            continue;
        }
        let Some((nombre, atributos, despues)) = etiqueta(resto) else {
            resto = &resto[1..];
            continue;
        };
        resto = despues;
        match nombre.as_str() {
            "meta" => {
                let clave = atributos.get("property").or_else(|| atributos.get("name"));
                if let (Some(clave), Some(valor)) = (clave, atributos.get("content"))
                    && !valor.trim().is_empty()
                {
                    m.meta.entry(clave.trim().to_ascii_lowercase()).or_insert_with(|| una_linea(valor));
                }
            }
            "link" => {
                let rel = atributos.get("rel").map(|r| r.to_ascii_lowercase()).unwrap_or_default();
                let Some(href) = atributos.get("href").filter(|h| !h.trim().is_empty()) else { continue };
                let svg = atributos.get("type").is_some_and(|t| t.contains("svg"))
                    || href.split(['?', '#']).next().is_some_and(|h| h.to_ascii_lowercase().ends_with(".svg"));
                if svg || !rel.split_whitespace().any(|r| r == "icon" || r.starts_with("apple-touch-icon")) {
                    continue;
                }
                let lado = atributos.get("sizes").and_then(|s| s.split(['x', 'X']).next()?.trim().parse().ok());
                iconos.push((lado.unwrap_or(if rel.contains("apple") { 180 } else { 16 }), href.trim().to_string()));
            }
            "title" if m.titulo.is_none() => {
                let texto = &resto[..resto.find('<').unwrap_or(resto.len())];
                m.titulo = Some(una_linea(&entidades(texto))).filter(|t| !t.is_empty());
            }
            // Dentro puede haber cualquier cosa que parezca una etiqueta (también el <title> de un SVG).
            "script" | "style" | "svg" | "noscript" => resto = tras_cierre(resto, &nombre),
            _ => {}
        }
    }
    iconos.sort_by_key(|(lado, _)| std::cmp::Reverse(*lado));
    m.iconos = iconos.into_iter().map(|(_, i)| i).collect();
    m
}

/// Lo que hay después de `</nombre`.
fn tras_cierre<'a>(texto: &'a str, nombre: &str) -> &'a str {
    let cierre = format!("</{nombre}");
    let (t, c) = (texto.as_bytes(), cierre.as_bytes());
    t.windows(c.len()).position(|v| v.eq_ignore_ascii_case(c)).map_or("", |i| &texto[i + c.len()..])
}

/// La etiqueta de apertura con la que empieza `texto` (en `<`): nombre, atributos y lo que sigue.
fn etiqueta(texto: &str) -> Option<(String, HashMap<String, String>, &str)> {
    let dentro = &texto[1..];
    let fin = dentro.find(|c: char| !c.is_ascii_alphanumeric())?;
    if fin == 0 {
        return None;
    }
    let nombre = dentro[..fin].to_ascii_lowercase();
    let mut atributos = HashMap::new();
    let mut r = &dentro[fin..];
    loop {
        r = r.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if let Some(despues) = r.strip_prefix('>') {
            return Some((nombre, atributos, despues));
        }
        let fin = r.find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/'))?;
        if fin == 0 {
            // Un «=» suelto: se salta.
            r = &r[1..];
            continue;
        }
        let atributo = r[..fin].to_ascii_lowercase();
        r = r[fin..].trim_start();
        let mut valor = "";
        if let Some(v) = r.strip_prefix('=') {
            let v = v.trim_start();
            (valor, r) = match v.chars().next()? {
                c @ ('"' | '\'') => {
                    let cierre = v[1..].find(c)?;
                    (&v[1..1 + cierre], &v[cierre + 2..])
                }
                _ => {
                    let cierre = v.find(|c: char| c.is_whitespace() || c == '>')?;
                    (&v[..cierre], &v[cierre..])
                }
            };
        }
        atributos.entry(atributo).or_insert_with(|| entidades(valor));
    }
}

fn una_linea(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cambia las entidades (`&amp;`, `&#243;`, `&oacute;`) por su carácter.
fn entidades(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = resto.find('&') {
        salida.push_str(&resto[..i]);
        resto = &resto[i..];
        let fin = resto.char_indices().take(12).find(|(_, c)| *c == ';').map(|(f, _)| f);
        match fin.and_then(|f| Some((f, caracter(&resto[1..f])?))) {
            Some((f, c)) => {
                salida.push(c);
                resto = &resto[f + 1..];
            }
            None => {
                salida.push('&');
                resto = &resto[1..];
            }
        }
    }
    salida + resto
}

fn caracter(nombre: &str) -> Option<char> {
    if let Some(n) = nombre.strip_prefix('#') {
        let codigo = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(codigo).filter(|c| !c.is_control());
    }
    Some(match nombre {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "ntilde" => 'ñ',
        "Ntilde" => 'Ñ',
        "uuml" => 'ü',
        "ccedil" => 'ç',
        "agrave" => 'à',
        "egrave" => 'è',
        "ograve" => 'ò',
        "iquest" => '¿',
        "iexcl" => '¡',
        "laquo" => '«',
        "raquo" => '»',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        "euro" => '€',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_graph_titulo_e_iconos() {
        let m = leer(
            r#"<!doctype html><!-- <meta property="og:title" content="no"> --><html><head>
            <script>var x = "<title>tampoco</title>";</script>
            <TITLE>El t&iacute;tulo
              de la p&#225;gina</TITLE>
            <meta content='Uno &amp; "dos"' property=og:title />
            <meta name="Description" content="  Una   descripción ">
            <meta property="og:image" content="">
            <link rel="icon" href="/f.svg"><link rel="icon" href="/f.ico">
            <link rel="apple-touch-icon" href="/a.png"></head>"#,
        );
        assert_eq!(m.titulo().unwrap(), "Uno & \"dos\"");
        assert_eq!(m.titulo.as_deref(), Some("El título de la página"));
        assert_eq!(m.dato(&["og:description", "description"]).unwrap(), "Una descripción");
        assert_eq!(m.dato(&["og:image"]), None);
        assert_eq!(m.iconos, ["/a.png", "/f.ico"]);
    }

    #[test]
    fn html_roto() {
        for h in ["<", "<meta", "<meta content=\"sin cierre", "a < b > c", "<meta =x>", "<é>", "<script>", "&#xD800;&"]
        {
            assert_eq!(leer(h).titulo(), None, "{h}");
        }
        assert_eq!(entidades("a & b &nada; &#0; ñ&"), "a & b &nada; &#0; ñ&");
    }
}
