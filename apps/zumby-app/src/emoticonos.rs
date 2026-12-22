//! Emoticonos de texto (CLAUDE.md §10): `:)`, `;)`, `<3`… se ven como el emoji equivalente. Por
//! defecto solo cambia cómo se muestran; con «Enviarlos como emoji» también lo que se envía.
//!
//! Solo cuentan separados del texto (`http://`, `C:D` o `(nota:)` se quedan igual) y fuera del
//! código, los enlaces y las menciones. Los de letras (`(L)`, `(Y)`…) van aparte y desactivados:
//! en una conversación normal, «la opción (A)» no quiere ser un ángel.

use std::sync::atomic::{AtomicU8, Ordering};

use zumby_core::protocolo::{EntityKind, FormattedText};

use crate::lista::Preferencias;

/// De más largo a más corto entre los que empiezan igual.
const SIGNOS: &[(&str, &str)] = &[
    (">:(", "😠"),
    ("</3", "💔"),
    ("<3", "❤\u{FE0F}"),
    (":'(", "😢"),
    (":-)", "🙂"),
    (":)", "🙂"),
    ("=)", "🙂"),
    (":-D", "😃"),
    (":D", "😃"),
    (";-)", "😉"),
    (";)", "😉"),
    (":-(", "🙁"),
    (":(", "🙁"),
    (":-P", "😛"),
    (":-p", "😛"),
    (":P", "😛"),
    (":p", "😛"),
    (":-O", "😮"),
    (":-o", "😮"),
    (":O", "😮"),
    (":o", "😮"),
    (":-S", "😕"),
    (":S", "😕"),
    (":s", "😕"),
    (":-/", "😕"),
    (":/", "😕"),
    (":-|", "😐"),
    (":|", "😐"),
    (":-*", "😘"),
    (":*", "😘"),
    (":@", "😡"),
    (":$", "😳"),
    ("8-)", "😎"),
    ("B-)", "😎"),
    ("8-|", "🤓"),
    ("xD", "😆"),
    ("XD", "😆"),
];

/// Los de letras, en mayúscula o minúscula.
const LETRAS: &[(char, &str)] = &[
    ('L', "❤\u{FE0F}"),
    ('U', "💔"),
    ('Y', "👍"),
    ('N', "👎"),
    ('K', "💋"),
    ('F', "🌹"),
    ('W', "🥀"),
    ('G', "🎁"),
    ('H', "😎"),
    ('A', "😇"),
    ('6', "😈"),
    ('B', "🍺"),
    ('D', "🍸"),
    ('C', "☕"),
    ('S', "🌙"),
    ('*', "⭐"),
    ('8', "🎵"),
    ('I', "💡"),
    ('T', "📞"),
    ('P', "📷"),
    ('E', "📧"),
    ('@', "🐱"),
    ('&', "🐶"),
    ('^', "🎂"),
    ('{', "🤗"),
    ('}', "🤗"),
];

const VER_SIGNOS: u8 = 1;
const VER_LETRAS: u8 = 2;
const ENVIAR: u8 = 4;

/// Los ajustes, a mano para los sitios que muestran texto (la lista, los avisos, los mensajes).
static MODO: AtomicU8 = AtomicU8::new(0);

pub fn ajustar(p: &Preferencias) {
    let modo = if p.emoticonos { VER_SIGNOS } else { 0 }
        | if p.emoticonos_letras { VER_LETRAS } else { 0 }
        | if p.emoticonos_enviar { ENVIAR } else { 0 };
    MODO.store(modo, Ordering::Relaxed);
}

/// El mensaje para mostrarlo.
pub fn mostrar(t: &FormattedText) -> FormattedText {
    con_modo(t, MODO.load(Ordering::Relaxed))
}

/// Un trozo de texto sin formato (vistas previas).
pub fn mostrar_texto(t: &str) -> String {
    mostrar(&FormattedText::plain(t)).text
}

/// Lo escrito, listo para enviar: con su formato y, si se eligió, los emoticonos ya como emojis.
pub fn enviar(escrito: &str) -> FormattedText {
    let t = crate::formato::leer(escrito);
    let modo = MODO.load(Ordering::Relaxed);
    if modo & ENVIAR != 0 { con_modo(&t, modo) } else { t }
}

fn con_modo(t: &FormattedText, modo: u8) -> FormattedText {
    if modo & (VER_SIGNOS | VER_LETRAS) == 0 || t.text.is_empty() {
        return t.clone();
    }
    // Donde no se toca nada, en unidades UTF-16.
    let intocables: Vec<(u32, u32)> = t
        .entities
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EntityKind::Code | EntityKind::Pre { .. } | EntityKind::TextUrl { .. } | EntityKind::Mention
            )
        })
        .map(|e| (e.offset, e.offset + e.length))
        .collect();
    let mut texto = String::with_capacity(t.text.len());
    // Cada cambio: dónde empezaba y acababa, y cuánto crece (en UTF-16).
    let mut cambios: Vec<(u32, u32, i64)> = Vec::new();
    let (mut i, mut utf16) = (0, 0u32);
    let mut tras_emoticono = false;
    while let Some(c) = t.text[i..].chars().next() {
        let resto = &t.text[i..];
        let libre = tras_emoticono
            || t.text[..i]
                .chars()
                .next_back()
                .is_none_or(|p| p.is_whitespace() || "¡¿\"«“".contains(p) || !p.is_ascii() && !p.is_alphanumeric());
        let hallado = if libre { emoticono(resto, modo) } else { None };
        if let Some((largo, emoji)) = hallado {
            // Los emoticonos son ASCII: bytes y UTF-16 coinciden.
            let fin = utf16 + largo as u32;
            if !intocables.iter().any(|(a, b)| utf16 < *b && fin > *a) {
                texto.push_str(emoji);
                cambios.push((utf16, fin, emoji.encode_utf16().count() as i64 - largo as i64));
                i += largo;
                utf16 = fin;
                tras_emoticono = true;
                continue;
            }
        }
        tras_emoticono = false;
        texto.push(c);
        i += c.len_utf8();
        utf16 += c.len_utf16() as u32;
    }
    if cambios.is_empty() {
        return t.clone();
    }
    let mover = |p: u32, fin: bool| -> u32 {
        let mut n = i64::from(p);
        for (a, b, crece) in &cambios {
            if *b <= p {
                n += crece;
            } else if *a < p {
                // Un límite en medio del emoticono: al borde del emoji.
                n = n - i64::from(p - a) + if fin { i64::from(b - a) + crece } else { 0 };
            }
        }
        n.max(0) as u32
    };
    let mut entities = t.entities.clone();
    for e in &mut entities {
        let (a, b) = (mover(e.offset, false), mover(e.offset + e.length, true));
        (e.offset, e.length) = (a, b - a);
    }
    FormattedText { text: texto, entities }
}

/// El emoticono con el que empieza `t`: cuánto ocupa y su emoji.
fn emoticono(t: &str, modo: u8) -> Option<(usize, &'static str)> {
    let acaba = |largo: usize| {
        let resto = &t[largo..];
        resto.chars().next().is_none_or(|c| {
            c.is_whitespace()
                || ".,;!?…\"»”".contains(c)
                || (!c.is_ascii() && !c.is_alphanumeric())
                // Otro emoticono pegado: `:):)`.
                || directo(resto, modo).is_some()
        })
    };
    let (mut largo, emoji) = directo(t, modo)?;
    // `:)))`, `xDDD`.
    let ultimo = t.as_bytes()[largo - 1];
    if !t.starts_with('(') && matches!(ultimo, b')' | b'(' | b'D') {
        largo += t.as_bytes()[largo..].iter().take_while(|b| **b == ultimo).count();
    }
    acaba(largo).then_some((largo, emoji))
}

fn directo(t: &str, modo: u8) -> Option<(usize, &'static str)> {
    if modo & VER_SIGNOS != 0
        && let Some((s, e)) = SIGNOS.iter().find(|(s, _)| t.starts_with(s))
    {
        return Some((s.len(), e));
    }
    if modo & VER_LETRAS != 0 {
        let mut c = t.chars();
        if let (Some('('), Some(letra), Some(')')) = (c.next(), c.next(), c.next()) {
            return LETRAS.iter().find(|(l, _)| *l == letra.to_ascii_uppercase()).map(|(_, e)| (3, *e));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ver(t: &str, modo: u8) -> String {
        con_modo(&FormattedText::plain(t), modo).text
    }

    #[test]
    fn signos() {
        let v = |t: &str| ver(t, VER_SIGNOS);
        assert_eq!(v("hola :) ¿qué tal? ;-)"), "hola 🙂 ¿qué tal? 😉");
        assert_eq!(v(":):D"), "🙂😃");
        assert_eq!(v("jaja xDDD, :)))!"), "jaja 😆, 🙂!");
        assert_eq!(v("te quiero <3 y </3 :'("), "te quiero ❤\u{FE0F} y 💔 😢");
        assert_eq!(v("👍:)"), "👍🙂");
        for igual in ["http://a.es", "C:D", "(nota:)", "a las 8:30", "10:D5", ":Dado", "std::option", "(L) y (A)", ""] {
            assert_eq!(v(igual), igual);
        }
    }

    #[test]
    fn letras() {
        assert_eq!(ver("(L) (y)(H) f(x) la(s)", VER_LETRAS), "❤\u{FE0F} 👍😎 f(x) la(s)");
        assert_eq!(ver("(L) :)", VER_LETRAS), "❤\u{FE0F} :)");
        assert_eq!(ver("(L) :)", 0), "(L) :)");
    }

    #[test]
    fn las_entidades_siguen_en_su_sitio() {
        let t = crate::formato::leer(":) *hola <3* y `:)` _fin_");
        let r = con_modo(&t, VER_SIGNOS);
        assert_eq!(r.text, "🙂 hola ❤\u{FE0F} y :) fin");
        let u: Vec<u16> = r.text.encode_utf16().collect();
        let tramos: Vec<String> = r
            .entities
            .iter()
            .map(|e| String::from_utf16_lossy(&u[e.offset as usize..(e.offset + e.length) as usize]))
            .collect();
        assert_eq!(tramos, ["hola ❤\u{FE0F}", ":)", "fin"]);
    }
}
