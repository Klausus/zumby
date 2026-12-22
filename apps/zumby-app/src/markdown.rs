//! Convierte el modelo común de texto con entidades (`FormattedText`) al markdown que
//! entiende `StyledText` de Slint (CommonMark + `<u>` y `<font color>`).
//!
//! Los desplazamientos de las entidades van en unidades UTF-16 (CLAUDE.md §3).
//!
//! Limitaciones conocidas (por las reglas de CommonMark):
//! - Un tramo con estilo que empieza o acaba en signo de puntuación pegado a una letra
//!   (p. ej. `a**(b)**c`) puede no reconocerse como negrita.
//! - Citas y spoilers se aproximan con color: `StyledText` no soporta citas en bloque.

use std::collections::BTreeSet;

use zumby_core::protocolo::{EntityKind, FormattedText};

use crate::bots::ENLACE_COMANDO;

/// Devuelve el markdown equivalente a `texto`.
pub fn a_markdown(texto: &FormattedText) -> String {
    let t = texto.text.as_str();
    let a_bytes = tabla_utf16_a_bytes(t);
    let byte = |utf16: u32| -> usize { a_bytes.get(utf16 as usize).copied().unwrap_or(t.len()) };

    // Entidades en bytes, descartando las vacías o fuera de rango.
    let entidades: Vec<(usize, usize, &EntityKind)> = texto
        .entities
        .iter()
        .map(|e| (byte(e.offset), byte(e.offset.saturating_add(e.length)), &e.kind))
        .filter(|(inicio, fin, _)| inicio < fin)
        .collect();

    let mut cortes: BTreeSet<usize> = [0, t.len()].into();
    for (inicio, fin, _) in &entidades {
        cortes.insert(*inicio);
        cortes.insert(*fin);
    }

    let mut salida = String::with_capacity(t.len() + 16);
    let cortes: Vec<usize> = cortes.into_iter().collect();
    for par in cortes.windows(2) {
        let (inicio, fin) = (par[0], par[1]);
        let activas: Vec<&EntityKind> =
            entidades.iter().filter(|(i, f, _)| *i <= inicio && fin <= *f).map(|(_, _, k)| *k).collect();
        tramo(&t[inicio..fin], &activas, &mut salida);
    }
    salida
}

/// Escribe un tramo de texto con los estilos activos. Los espacios de los extremos quedan
/// fuera de los delimitadores, porque CommonMark no reconoce `** hola**`.
fn tramo(texto: &str, estilos: &[&EntityKind], salida: &mut String) {
    let nucleo = texto.trim_matches(|c: char| c.is_whitespace());
    if estilos.is_empty() || nucleo.is_empty() {
        escapar(texto, salida);
        return;
    }
    let inicio_nucleo = texto.len() - texto.trim_start_matches(|c: char| c.is_whitespace()).len();
    escapar(&texto[..inicio_nucleo], salida);

    let tiene = |f: fn(&EntityKind) -> bool| estilos.iter().any(|k| f(k));
    // Un comando se pulsa como un enlace, pero de un tipo propio que no puede venir en un mensaje:
    // si no, un texto cualquiera podría enviar un comando sin que se vea cuál.
    let enlace = estilos.iter().find_map(|k| match k {
        EntityKind::TextUrl { url } if !url.trim_start().to_lowercase().starts_with(ENLACE_COMANDO) => {
            Some(url.clone())
        }
        EntityKind::BotCommand => Some(format!("{ENLACE_COMANDO}{nucleo}")),
        _ => None,
    });
    let color = if tiene(|k| matches!(k, EntityKind::Mention)) {
        Some("#1f6fd1")
    } else if tiene(|k| matches!(k, EntityKind::Spoiler)) {
        Some("#9aa6b3")
    } else if tiene(|k| matches!(k, EntityKind::Quote)) {
        Some("#5b6b7f")
    } else {
        None
    };
    let subrayado = tiene(|k| matches!(k, EntityKind::Underline));
    let tachado = tiene(|k| matches!(k, EntityKind::Strikethrough));
    let negrita = tiene(|k| matches!(k, EntityKind::Bold));
    let cursiva = tiene(|k| matches!(k, EntityKind::Italic));
    let codigo = tiene(|k| matches!(k, EntityKind::Code | EntityKind::Pre { .. }));

    // Apertura, de fuera hacia dentro.
    if enlace.is_some() {
        salida.push('[');
    }
    if let Some(c) = color {
        salida.push_str(&format!("<font color=\"{c}\">"));
    }
    if subrayado {
        salida.push_str("<u>");
    }
    if tachado {
        salida.push_str("~~");
    }
    match (negrita, cursiva) {
        (true, true) => salida.push_str("***"),
        (true, false) => salida.push_str("**"),
        (false, true) => salida.push('*'),
        (false, false) => {}
    }

    if codigo {
        // Un salto de línea dentro del código se vería como un espacio: una marca por línea.
        for (i, linea) in nucleo.split('\n').enumerate() {
            if i > 0 {
                escapar("\n", salida);
            }
            if !linea.trim().is_empty() {
                codigo_en_linea(linea.trim_end(), salida);
            }
        }
    } else {
        escapar(nucleo, salida);
    }

    // Cierre, en orden inverso.
    match (negrita, cursiva) {
        (true, true) => salida.push_str("***"),
        (true, false) => salida.push_str("**"),
        (false, true) => salida.push('*'),
        (false, false) => {}
    }
    if tachado {
        salida.push_str("~~");
    }
    if subrayado {
        salida.push_str("</u>");
    }
    if color.is_some() {
        salida.push_str("</font>");
    }
    if let Some(url) = enlace {
        salida.push_str("](<");
        for c in url.chars() {
            if matches!(c, '<' | '>' | '\\') || c.is_whitespace() {
                salida.push_str(&format!("%{:02X}", c as u32));
            } else {
                salida.push(c);
            }
        }
        salida.push_str(">)");
    }

    escapar(&texto[inicio_nucleo + nucleo.len()..], salida);
}

/// Código en línea: dentro no se escapa nada; si el texto lleva comillas invertidas, se usa
/// un delimitador más largo.
fn codigo_en_linea(texto: &str, salida: &mut String) {
    let mas_larga = texto.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let valla = "`".repeat(mas_larga + 1);
    let relleno = if mas_larga > 0 { " " } else { "" };
    salida.push_str(&valla);
    salida.push_str(relleno);
    salida.push_str(texto);
    salida.push_str(relleno);
    salida.push_str(&valla);
}

/// Escapa la puntuación ASCII (para que no se interprete como markdown o HTML) y convierte
/// los saltos de línea en saltos forzados.
pub fn escapar(texto: &str, salida: &mut String) {
    for c in texto.chars() {
        match c {
            '\n' => salida.push_str("\\\n"),
            '\r' => {}
            c if c.is_ascii_punctuation() => {
                salida.push('\\');
                salida.push(c);
            }
            c => salida.push(c),
        }
    }
}

/// `tabla[i]` = posición en bytes de la unidad UTF-16 `i` (y una entrada final con la longitud).
fn tabla_utf16_a_bytes(texto: &str) -> Vec<usize> {
    let mut tabla = Vec::with_capacity(texto.len() + 1);
    for (byte, c) in texto.char_indices() {
        for _ in 0..c.len_utf16() {
            tabla.push(byte);
        }
    }
    tabla.push(texto.len());
    tabla
}

#[cfg(test)]
mod tests {
    use super::*;
    use zumby_core::protocolo::TextEntity;

    fn con(text: &str, entidades: &[(u32, u32, EntityKind)]) -> FormattedText {
        FormattedText {
            text: text.into(),
            entities: entidades
                .iter()
                .map(|(offset, length, kind)| TextEntity { offset: *offset, length: *length, kind: kind.clone() })
                .collect(),
        }
    }

    #[test]
    fn texto_plano_escapado() {
        let md = a_markdown(&con("5 * 3 = 15 <b> [x] - y\notra", &[]));
        assert_eq!(md, "5 \\* 3 \\= 15 \\<b\\> \\[x\\] \\- y\\\notra");
    }

    #[test]
    fn negrita_con_espacios_fuera() {
        let md = a_markdown(&con("hola mundo ", &[(5, 6, EntityKind::Bold)]));
        assert_eq!(md, "hola **mundo** ");
    }

    #[test]
    fn desplazamientos_utf16_tras_un_emoji() {
        // 😀 ocupa 2 unidades UTF-16 y 4 bytes.
        let md = a_markdown(&con("😀 ojo", &[(3, 3, EntityKind::Italic)]));
        assert_eq!(md, "😀 *ojo*");
    }

    #[test]
    fn enlace_y_estilos_anidados() {
        let md = a_markdown(&con(
            "ver web ya",
            &[(4, 3, EntityKind::TextUrl { url: "https://e.com/a b".into() }), (4, 3, EntityKind::Bold)],
        ));
        assert_eq!(md, "ver [**web**](<https://e.com/a%20b>) ya");
    }

    #[test]
    fn codigo_con_comillas_invertidas() {
        let md = a_markdown(&con("usa a`b", &[(4, 3, EntityKind::Code)]));
        assert_eq!(md, "usa `` a`b ``");
    }

    #[test]
    fn codigo_de_varias_lineas() {
        let md = a_markdown(&con("DEV  ok\nPRO  ok", &[(0, 15, EntityKind::Pre { language: None })]));
        assert_eq!(md, "`DEV  ok`\\\n`PRO  ok`");
    }

    #[test]
    fn comandos_que_se_pulsan() {
        let md = a_markdown(&con("usa /ayuda", &[(4, 6, EntityKind::BotCommand)]));
        assert_eq!(md, "usa [\\/ayuda](<zumby-comando:/ayuda>)");
        // Un enlace que llega en un mensaje no puede hacerse pasar por un comando.
        let falso = EntityKind::TextUrl { url: "Zumby-comando:/borrar".into() };
        assert_eq!(a_markdown(&con("una web", &[(4, 3, falso)])), "una web");
    }

    #[test]
    fn entidades_fuera_de_rango_no_rompen() {
        let md = a_markdown(&con("hola", &[(2, 50, EntityKind::Bold), (9, 1, EntityKind::Italic)]));
        assert_eq!(md, "ho**la**");
    }
}
