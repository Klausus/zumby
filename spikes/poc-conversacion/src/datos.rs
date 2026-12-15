//! Genera una conversación de prueba larga, con texto enriquecido, emojis de todo tipo,
//! enlaces, stickers, notas de voz y zumbidos.

use slint::{Color, StyledText};
use zumby_protocol::{EntityKind, FormattedText, TextEntity};

use crate::markdown::a_markdown;
use crate::{Mensaje, TipoMensaje};

pub const ANA: &str = "Ana García";
pub const YO: &str = "Joan";

/// Qué contiene cada plantilla de mensaje.
enum Contenido {
    Texto(FormattedText),
    Sticker,
    NotaVoz,
    Video,
    YouTube,
    Sistema(&'static str),
}

/// Construye un `FormattedText` a partir de tramos `(texto, estilo)`, calculando los
/// desplazamientos UTF-16 como lo haría un módulo real.
fn tramos(partes: &[(&str, Option<EntityKind>)]) -> FormattedText {
    let mut texto = String::new();
    let mut entidades = Vec::new();
    for (parte, estilo) in partes {
        let offset = texto.encode_utf16().count() as u32;
        texto.push_str(parte);
        if let Some(kind) = estilo {
            entidades.push(TextEntity { offset, length: parte.encode_utf16().count() as u32, kind: kind.clone() });
        }
    }
    FormattedText { text: texto, entities: entidades }
}

fn plano(texto: &str) -> Contenido {
    Contenido::Texto(FormattedText { text: texto.into(), entities: vec![] })
}

fn plantillas() -> Vec<(bool, Contenido)> {
    use EntityKind::*;
    let ana = false;
    let yo = true;
    vec![
        (ana, plano("Ya estoy de vuelta de Lisboa 🇵🇹✈️")),
        (ana, plano("¿Café mañana por la mañana? ☕")),
        (yo, plano("¡Claro! A las 10 en el sitio de siempre 👍🏽")),
        (
            yo,
            Contenido::Texto(tramos(&[
                ("Por cierto, estoy haciendo un ", None),
                ("cliente tipo messenger", Some(Bold)),
                (" para WhatsApp y Telegram 😎", None),
            ])),
        ),
        (ana, plano("Jajaja qué nostalgia 😂😂 ¿Tendrá zumbidos?")),
        (ana, Contenido::Sticker),
        (
            yo,
            Contenido::Texto(tramos(&[
                ("Mira esto: ", None),
                ("cómo construir un cliente ligero", Some(TextUrl { url: "https://blog.ejemplo.dev/clientes".into() })),
            ])),
        ),
        (
            ana,
            Contenido::Texto(tramos(&[
                ("Mañana ", None),
                ("sin falta", Some(Italic)),
                (" a las 10 (", None),
                ("no a las 9:30", Some(Strikethrough)),
                (") y trae el cable ", None),
                ("USB-C", Some(Code)),
            ])),
        ),
        (ana, plano("👨‍👩‍👧‍👦 Comida familiar el domingo en casa de la abuela")),
        (yo, Contenido::NotaVoz),
        (ana, Contenido::Video),
        (yo, Contenido::YouTube),
        (
            ana,
            plano(
                "Te cuento lo del viaje:\n- El primer día fuimos a Belém\n- El segundo, a Sintra 🏰\n1. Pastéis de nata\n2. Bacalhau à Brás\nY el último día… ¡lluvia! 🌧️",
            ),
        ),
        (yo, plano("😀")),
        (ana, plano("❤️🔥✨")),
        (
            yo,
            plano(
                "Símbolos raros: 5 * 3 = 15, ruta C:\\Users\\ana, <etiqueta>, [corchetes] y _guiones_bajos_ #hashtag",
            ),
        ),
        (ana, plano("Banderas y nuevos: 🇪🇸 🇫🇷 🇯🇵 🏳️‍🌈 👩🏻‍💻 🧑🏿‍🚀 🫠 🪿 🫎")),
        (
            yo,
            Contenido::Texto(tramos(&[
                ("@Ana", Some(Mention)),
                (" ¿has visto el ", None),
                ("subrayado", Some(Underline)),
                (" y la ", None),
                ("negrita cursiva", Some(Bold)),
                ("?", None),
            ])),
        ),
        (
            ana,
            plano(
                "Este es un mensaje largo para comprobar cómo se reparten las líneas cuando el texto no cabe en el ancho de la ventana. Incluye acentos (áéíóú, ñ, ü), signos de apertura ¿¡ y algún emoji en medio 🙂 para ver si la línea mantiene la altura y la alineación. Si redimensionas la ventana, el texto debería volver a repartirse sin saltos raros.",
            ),
        ),
        (ana, Contenido::Sistema("Ana García te ha enviado un zumbido.")),
        (yo, plano("Perdona, estaba en la ducha jaja 🚿")),
    ]
}

/// Genera `cantidad` mensajes alternando las plantillas.
pub fn generar(cantidad: usize) -> Vec<Mensaje> {
    let plantillas = plantillas();
    let mut mensajes = Vec::with_capacity(cantidad);
    let mut autor_anterior: Option<bool> = None;
    for i in 0..cantidad {
        let (propio, contenido) = &plantillas[i % plantillas.len()];
        let minutos = 9 * 60 + (i as u32 * 7 / 3) % (14 * 60);
        let hora = format!("{:02}:{:02}", minutos / 60, minutos % 60);
        let sistema = matches!(contenido, Contenido::Sistema(_));
        let cabecera = !sistema && autor_anterior != Some(*propio);
        autor_anterior = if sistema { None } else { Some(*propio) };
        mensajes.push(crear(*propio, &hora, cabecera, contenido));
    }
    mensajes
}

/// Mensaje propio escrito en la caja de texto (texto plano, sin entidades).
pub fn propio(texto: &str, hora: &str, cabecera: bool) -> Mensaje {
    crear(true, hora, cabecera, &plano(texto))
}

/// Línea de sistema (p. ej. un zumbido).
pub fn sistema(texto: &'static str, hora: &str) -> Mensaje {
    crear(false, hora, false, &Contenido::Sistema(texto))
}

fn crear(propio: bool, hora: &str, cabecera: bool, contenido: &Contenido) -> Mensaje {
    let (tipo, cuerpo, solo_emojis) = match contenido {
        Contenido::Texto(t) => {
            let md = a_markdown(t);
            let cuerpo = StyledText::from_markdown(&md).unwrap_or_else(|e| {
                eprintln!("[poc] markdown no válido ({e}): {md}");
                StyledText::from_plain_text(&t.text)
            });
            (TipoMensaje::Texto, cuerpo, es_solo_emojis(&t.text))
        }
        Contenido::Sticker => (TipoMensaje::Sticker, StyledText::default(), false),
        Contenido::NotaVoz => (TipoMensaje::NotaVoz, StyledText::default(), false),
        Contenido::Video => (TipoMensaje::Video, StyledText::default(), false),
        Contenido::YouTube => (TipoMensaje::Youtube, StyledText::default(), false),
        Contenido::Sistema(texto) => (TipoMensaje::Sistema, StyledText::from_plain_text(texto), false),
    };
    Mensaje {
        autor: if propio { YO } else { ANA }.into(),
        color_autor: if propio { Color::from_rgb_u8(0x1d, 0x4f, 0x91) } else { Color::from_rgb_u8(0x7a, 0x23, 0x58) },
        propio,
        hora: hora.into(),
        cabecera,
        tipo,
        cuerpo,
        solo_emojis,
    }
}

/// Aproximación para la prueba: de 1 a 3 "caracteres visibles", todos fuera de ASCII y sin
/// letras. La versión real usará la segmentación en grafemas y los datos de emojis (§10).
fn es_solo_emojis(texto: &str) -> bool {
    let visibles: Vec<char> = texto
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(*c, '\u{FE0F}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}'))
        .collect();
    (1..=3).contains(&visibles.len()) && visibles.iter().all(|c| !c.is_ascii() && !c.is_alphanumeric())
}
