//! Arreglos de texto para mostrarlo (no cambian lo que se guarda ni lo que se envía).
//!
//! - Las «letras matemáticas» (𝙇𝙉𝙍, 𝐇𝐨𝐥𝐚…, U+1D400–U+1D7FF) se usan como letras decorativas en
//!   nombres de grupos, pero ninguna fuente de la app las tiene y salían en blanco: se muestran
//!   como la letra normal equivalente (su forma NFKC).
//! - Los emojis que por defecto se presentan como texto (🕹, 🖥…) sin U+FE0F salían en blanco:
//!   se les añade U+FE0F para que se dibujen con la fuente de emojis.

use unicode_normalization::UnicodeNormalization;

/// El texto listo para dibujar.
pub fn para_mostrar(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut caracteres = texto.chars().peekable();
    while let Some(c) = caracteres.next() {
        if ('\u{1D400}'..='\u{1D7FF}').contains(&c) {
            salida.extend(c.nfkc());
            continue;
        }
        salida.push(c);
        if pide_seleccion_emoji(c) {
            let siguiente = caracteres.peek().copied();
            let ya_combina = siguiente.is_some_and(|s| {
                matches!(s, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}' | '\u{20E3}')
                    || ('\u{1F3FB}'..='\u{1F3FF}').contains(&s)
                    || ('\u{E0020}'..='\u{E007F}').contains(&s)
            });
            if !ya_combina {
                salida.push('\u{FE0F}');
            }
        }
    }
    salida
}

/// Un emoji suelto (una reacción) listo para dibujar: además de lo de `para_mostrar`, los
/// símbolos del plano básico sin U+FE0F (Telegram manda «❤», no «❤️») lo llevan, para que salgan
/// con la fuente de emojis y no en blanco y negro.
pub fn emoji(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len() + 3);
    let mostrado = para_mostrar(texto);
    let mut caracteres = mostrado.chars().peekable();
    while let Some(c) = caracteres.next() {
        salida.push(c);
        let simbolo = matches!(c, '\u{203C}' | '\u{2049}' | '\u{2100}'..='\u{33FF}');
        if simbolo && caracteres.peek() != Some(&'\u{FE0F}') {
            salida.push('\u{FE0F}');
        }
    }
    salida
}

/// En una sola línea (vistas previas de la lista de chats): los saltos de línea y los espacios
/// seguidos pasan a ser un espacio.
pub fn una_linea(texto: &str) -> String {
    para_mostrar(&texto.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Un trozo de un mensaje en una línea, con los emoticonos de texto como emojis.
pub fn vista_previa(texto: &str) -> String {
    una_linea(&crate::emoticonos::mostrar_texto(&zumby_i18n::traducir_previa(texto)))
}

/// El título de un chat. Algunos los pone Zumby («Notas personales», «Comentarios · …»).
pub fn titulo(texto: &str) -> String {
    una_linea(&zumby_i18n::traducir(texto))
}

/// Pictogramas de los bloques de emojis que por defecto se presentan como texto
/// (Emoji_Presentation=No). Lista de Unicode 15 para U+1F000–U+1FAFF.
fn pide_seleccion_emoji(c: char) -> bool {
    matches!(
        c as u32,
        0x1F170 | 0x1F171 | 0x1F17E | 0x1F17F | 0x1F202 | 0x1F237
            | 0x1F321..=0x1F32C
            | 0x1F336
            | 0x1F37D
            | 0x1F396..=0x1F39F
            | 0x1F3CB..=0x1F3CE
            | 0x1F3D4..=0x1F3DF
            | 0x1F3F3..=0x1F3F5
            | 0x1F3F7
            | 0x1F43F
            | 0x1F441
            | 0x1F4FD
            | 0x1F549..=0x1F54A
            | 0x1F56F..=0x1F570
            | 0x1F573..=0x1F579
            | 0x1F587
            | 0x1F58A..=0x1F58D
            | 0x1F590
            | 0x1F5A5
            | 0x1F5A8
            | 0x1F5B1..=0x1F5B2
            | 0x1F5BC
            | 0x1F5C2..=0x1F5C4
            | 0x1F5D1..=0x1F5D3
            | 0x1F5DC..=0x1F5DE
            | 0x1F5E1
            | 0x1F5E3
            | 0x1F5E8
            | 0x1F5EF
            | 0x1F5F3
            | 0x1F5FA
            | 0x1F6CB
            | 0x1F6CD..=0x1F6CF
            | 0x1F6E0..=0x1F6E5
            | 0x1F6E9
            | 0x1F6F0
            | 0x1F6F3
    )
}

#[cfg(test)]
mod tests {

    #[test]
    fn emojis_de_las_reacciones() {
        assert_eq!(emoji("❤"), "❤\u{FE0F}");
        assert_eq!(emoji("❤\u{FE0F}"), "❤\u{FE0F}");
        assert_eq!(emoji("❤\u{200D}🔥"), "❤\u{FE0F}\u{200D}🔥");
        assert_eq!(emoji("👍"), "👍");
    }
    use super::*;

    #[test]
    fn letras_matematicas_y_emojis_de_texto() {
        assert_eq!(para_mostrar("🕹 LaNaveRETRO [𝙇𝙉𝙍]"), "🕹\u{FE0F} LaNaveRETRO [LNR]");
        assert_eq!(para_mostrar("🕹\u{FE0F} ya"), "🕹\u{FE0F} ya");
        // Los emojis normales, los tonos de piel y las secuencias no se tocan.
        assert_eq!(para_mostrar("😀 👍🏽 👨‍👩‍👧"), "😀 👍🏽 👨‍👩‍👧");
        assert_eq!(una_linea("que te parece este?\nhttps://x  y"), "que te parece este? https://x y");
    }
}
