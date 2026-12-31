//! Selector de emojis (CLAUDE.md §10): categorías, buscador (en el idioma de la app), recientes y tono de piel.
//!
//! Las listas (`assets/emojis/emojis-es.tsv` y `-en`) salen de los datos de Unicode con
//! `herramientas/generar-emojis.py`.

use std::sync::OnceLock;

use slint::{ComponentHandle, ModelRc, VecModel};
use zumby_i18n::Idioma;

use crate::conversacion::Conversacion;
use crate::lista::{Preferencias, normalizar};
use crate::{App, EmojiVisto, FilaEmojis};

const DATOS: &str = include_str!("../../../assets/emojis/emojis-es.tsv");
const DATOS_INGLES: &str = include_str!("../../../assets/emojis/emojis-en.tsv");
/// Emojis por fila y cuántos se recuerdan (tres filas).
const POR_FILA: usize = 9;
const RECIENTES: usize = 3 * POR_FILA;
/// La pestaña de los emoticonos de los paquetes importados.
const DE_PAQUETES: i32 = 9;
const TONOS: [char; 5] = ['\u{1F3FB}', '\u{1F3FC}', '\u{1F3FD}', '\u{1F3FE}', '\u{1F3FF}'];

pub struct Emoji {
    emoji: &'static str,
    /// Con el tono claro, si admite tono de piel.
    claro: &'static str,
    nombre: &'static str,
    categoria: i32,
    /// Nombre y palabras, sin mayúsculas ni acentos.
    busqueda: String,
}

fn todos() -> &'static [Emoji] {
    static ESPANOL: OnceLock<Vec<Emoji>> = OnceLock::new();
    static INGLES: OnceLock<Vec<Emoji>> = OnceLock::new();
    let (todos, datos) = match zumby_i18n::actual() {
        Idioma::Espanol => (&ESPANOL, DATOS),
        Idioma::Ingles => (&INGLES, DATOS_INGLES),
    };
    todos.get_or_init(|| {
        let mut categoria = 0;
        let mut lista = Vec::with_capacity(2000);
        for linea in datos.lines() {
            // «#️⃣» también empieza por «#»: las categorías son «#» y un número.
            if let Some(n) = linea.strip_prefix('#').and_then(|n| n.parse().ok()) {
                categoria = n;
                continue;
            }
            let mut c = linea.split('\t');
            let (Some(emoji), Some(claro), Some(nombre)) = (c.next(), c.next(), c.next()) else { continue };
            let busqueda = normalizar(&format!("{nombre}, {}", c.next().unwrap_or_default()));
            lista.push(Emoji { emoji, claro, nombre, categoria, busqueda });
        }
        lista
    })
}

/// Los que son un solo carácter, para contar cuántos tiene una fuente.
pub fn sencillos() -> impl Iterator<Item = char> {
    todos().iter().filter_map(|e| {
        let mut c = e.emoji.chars().filter(|c| *c != '\u{FE0F}');
        c.next().filter(|_| c.next().is_none())
    })
}

impl Emoji {
    /// Con el tono de piel elegido (de 1 a 5; 0, sin tono).
    fn con_tono(&self, tono: u8) -> String {
        match tono.checked_sub(1).and_then(|t| TONOS.get(usize::from(t))) {
            Some(t) if !self.claro.is_empty() => self.claro.replace(TONOS[0], &t.to_string()),
            _ => self.emoji.to_string(),
        }
    }
}

/// Los que tienen todas las palabras; primero aquellos cuyo nombre empieza por lo escrito.
fn buscar(texto: &str) -> Vec<&'static Emoji> {
    let texto = normalizar(texto.trim());
    // Al principio de una palabra: «sol» no encuentra «consola».
    let tiene =
        |e: &Emoji, p: &str| e.busqueda.split(|c: char| !c.is_alphanumeric()).any(|q| q.starts_with(p)) || e.emoji == p;
    let mut r: Vec<&Emoji> = todos().iter().filter(|e| texto.split_whitespace().all(|p| tiene(e, p))).collect();
    r.sort_by_key(|e| {
        let palabra = e.busqueda.split(|c: char| !c.is_alphanumeric()).any(|q| q == texto);
        (!e.busqueda.starts_with(&texto), !palabra)
    });
    r
}

/// Las filas que se ven: lo buscado o la categoría (-1, los recientes).
fn filas(busqueda: &str, categoria: i32, p: &Preferencias) -> Vec<Vec<EmojiVisto>> {
    let visto = |emoji: String, nombre: &str| EmojiVisto {
        ver: crate::texto::emoji(&emoji).into(),
        emoji: emoji.into(),
        nombre: nombre.into(),
    };
    // Los de los paquetes: se escribe el código y se ve su imagen.
    let propios = if categoria == DE_PAQUETES || categoria < 0 { crate::emoticonos::propios() } else { Vec::new() };
    let propio = |(codigo, ver): &(String, String)| EmojiVisto {
        ver: ver.as_str().into(),
        emoji: codigo.as_str().into(),
        nombre: codigo.as_str().into(),
    };
    let elegidos: Vec<EmojiVisto> = if !busqueda.trim().is_empty() {
        buscar(busqueda).into_iter().map(|e| visto(e.con_tono(p.tono_piel), e.nombre)).collect()
    } else if categoria == DE_PAQUETES {
        propios.iter().map(propio).collect()
    } else if categoria < 0 {
        p.emojis_recientes
            .iter()
            // Los de un paquete que ya no está, fuera.
            .filter_map(|r| {
                if es_codigo(r) {
                    return propios.iter().find(|(c, _)| c == r).map(propio);
                }
                let sin_tono: String = r.chars().filter(|c| !TONOS.contains(c) && *c != '\u{FE0F}').collect();
                let igual = |e: &&Emoji| e.emoji.chars().filter(|c| *c != '\u{FE0F}').eq(sin_tono.chars());
                Some(visto(r.clone(), todos().iter().find(igual).map_or("", |e| e.nombre)))
            })
            .collect()
    } else {
        todos().iter().filter(|e| e.categoria == categoria).map(|e| visto(e.con_tono(p.tono_piel), e.nombre)).collect()
    };
    elegidos.chunks(POR_FILA).map(<[EmojiVisto]>::to_vec).collect()
}

/// Un emoticono de texto y no un emoji.
fn es_codigo(emoji: &str) -> bool {
    emoji.is_ascii()
}

/// El último usado, el primero.
fn recordar(recientes: &mut Vec<String>, emoji: &str) {
    recientes.retain(|r| r != emoji);
    recientes.insert(0, emoji.to_string());
    recientes.truncate(RECIENTES);
}

/// Pone `nuevo` en lugar de lo seleccionado (en bytes): el texto y dónde queda el cursor.
fn insertar(texto: &str, a: i32, b: i32, nuevo: &str) -> (String, usize) {
    let dentro = |i: i32| {
        let mut i = usize::try_from(i).unwrap_or(0).min(texto.len());
        while !texto.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let (a, b) = (dentro(a.min(b)), dentro(a.max(b)));
    // Un emoticono solo se reconoce separado del texto.
    let hueco = |c: Option<char>| if es_codigo(nuevo) && c.is_some_and(|c| !c.is_whitespace()) { " " } else { "" };
    let nuevo = &format!("{}{nuevo}{}", hueco(texto[..a].chars().next_back()), hueco(texto[b..].chars().next()));
    (format!("{}{nuevo}{}", &texto[..a], &texto[b..]), a + nuevo.len())
}

impl Conversacion {
    /// Los callbacks del selector.
    pub fn conectar_emojis(&self) {
        let v = &self.ventana;
        let con = {
            let v = v.as_weak();
            move |f: &dyn Fn(&crate::VentanaConversacion, &App)| {
                let app = crate::APP.with(|a| a.borrow().clone());
                if let (Some(v), Some(app)) = (v.upgrade(), app) {
                    f(&v, &app);
                }
            }
        };
        v.on_abrir_emojis({
            let con = con.clone();
            move || {
                con(&|v, app| {
                    if v.get_eligiendo_emoji() {
                        v.set_eligiendo_emoji(false);
                        v.invoke_enfocar_entrada();
                        return;
                    }
                    v.set_busqueda_emoji("".into());
                    v.set_categoria_emoji(if app.prefs().emojis_recientes.is_empty() { 0 } else { -1 });
                    v.set_tono_piel(app.prefs().tono_piel.into());
                    v.set_emojis_de_paquetes(!crate::emoticonos::propios().is_empty());
                    refrescar(v, app);
                    v.set_eligiendo_emoji(true);
                })
            }
        });
        v.on_cambiar_emojis({
            let con = con.clone();
            move || con(&refrescar)
        });
        v.on_elegir_tono({
            let con = con.clone();
            move |tono| {
                con(&|v, app| {
                    app.prefs.borrow_mut().tono_piel = u8::try_from(tono).unwrap_or(0).min(5);
                    app.guardar_preferencias();
                    v.set_tono_piel(tono);
                    refrescar(v, app);
                })
            }
        });
        v.on_poner_emoji(move |emoji, ancla, cursor| {
            con(&|v, app| {
                let (texto, sitio) = insertar(&v.get_borrador(), ancla, cursor, &emoji);
                v.set_borrador(texto.as_str().into());
                v.invoke_seleccionar_entrada(sitio as i32, sitio as i32);
                v.invoke_texto_cambiado(texto.into());
                // Los recientes que se están viendo no se mueven: se verán al volver a abrirlo.
                recordar(&mut app.prefs.borrow_mut().emojis_recientes, &emoji);
                app.guardar_preferencias();
            })
        });
    }
}

fn refrescar(v: &crate::VentanaConversacion, app: &App) {
    let filas = filas(&v.get_busqueda_emoji(), v.get_categoria_emoji(), &app.prefs());
    let filas: Vec<FilaEmojis> =
        filas.into_iter().map(|f| FilaEmojis { emojis: ModelRc::new(VecModel::from(f)) }).collect();
    v.set_filas_emojis(ModelRc::new(VecModel::from(filas)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hallados(t: &str) -> Vec<&'static str> {
        buscar(t).iter().map(|e| e.emoji).collect()
    }

    #[test]
    fn busca_en_espanol_y_sin_acentos() {
        assert!(todos().len() > 1800);
        assert!(todos().iter().any(|e| e.emoji == "#\u{FE0F}\u{20E3}" && e.categoria == 7));
        assert_eq!(hallados("corazon rojo")[0], "❤\u{FE0F}");
        assert!(hallados("CAFÉ").contains(&"☕"));
        assert_eq!(hallados("españa"), ["🇪🇸"]);
        assert!(hallados("xyzzy").is_empty());
        // Un 📳 suelto sería un zumbido.
        assert!(!todos().iter().any(|e| e.emoji == "📳"));
    }

    #[test]
    fn tonos_y_recientes() {
        let e = |x: &str| todos().iter().find(|e| e.emoji == x).expect("está");
        assert_eq!(e("👍").con_tono(3), "👍🏽");
        assert_eq!(e("👍").con_tono(0), "👍");
        assert_eq!(e("😀").con_tono(3), "😀");
        assert_eq!(e("👩‍💻").con_tono(5), "👩🏿‍💻");
        let mut p = Preferencias::default();
        for x in ["😀", "👍🏽", "😀"] {
            recordar(&mut p.emojis_recientes, x);
        }
        assert_eq!(p.emojis_recientes, ["😀", "👍🏽"]);
        let f = filas("", -1, &p);
        assert_eq!((f[0][0].nombre.as_str(), f[0][1].nombre.as_str()), ("cara sonriendo", "pulgar hacia arriba"));
        assert_eq!(filas("", 0, &p)[0].len(), POR_FILA);
    }

    #[test]
    fn se_insertan_en_el_cursor() {
        assert_eq!(insertar("año ya", 4, 4, "🎉"), ("año🎉 ya".into(), 8));
        assert_eq!(insertar("hola", 4, 0, "👋"), ("👋".into(), 4));
        assert_eq!(insertar("ñ", 1, 9, "😀"), ("😀".into(), 4));
        // Los emoticonos de los paquetes, separados del texto.
        assert_eq!(insertar("hola", 4, 4, ":)"), ("hola :)".into(), 7));
        assert_eq!(insertar("a b", 2, 2, ":)"), ("a :) b".into(), 5));
    }
}
