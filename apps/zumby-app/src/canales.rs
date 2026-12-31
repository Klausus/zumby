//! Canales (CLAUDE.md §11): cuántos lo siguen, las visualizaciones de cada publicación, silenciarlo,
//! compartirlo y dejar de seguirlo (también salir de un grupo). Las publicaciones salen como tarjetas (`FilaMensaje` con `canal`).

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use slint::{SharedString, Timer, TimerMode};
use zumby_core::protocolo::{ChatInfo, ChatKind, ChatSummary};

use crate::conversacion::Conversacion;
use crate::{App, VentanaConversacion, lista};
use zumby_i18n::t;

/// Las publicaciones que se van viendo se mandan juntas, pasado este rato.
const RETARDO_VISTAS: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Canal {
    /// Publicaciones que se han visto y aún no se han mandado.
    pendientes: RefCell<Vec<String>>,
    /// Las ya mandadas desde que se abrió la conversación: solo cuentan una vez.
    mandadas: RefCell<HashSet<String>>,
    espera: Timer,
    enlace: RefCell<Option<String>>,
}

impl Conversacion {
    /// Se ve una publicación (su fila se acaba de crear).
    fn publicacion_vista(&self, app: &Rc<App>, id: &str) {
        if !self.canal.mandadas.borrow_mut().insert(id.to_string()) {
            return;
        }
        self.canal.pendientes.borrow_mut().push(id.to_string());
        if self.canal.espera.running() {
            return;
        }
        let (app, cuenta, chat) = (Rc::downgrade(app), self.cuenta.clone(), self.chat.clone());
        self.canal.espera.start(TimerMode::SingleShot, RETARDO_VISTAS, move || {
            let Some(app) = app.upgrade() else { return };
            let abierta = app.conversaciones.borrow().get(&(cuenta.clone(), chat.clone())).cloned();
            if let Some(c) = abierta {
                app.nucleo.ver_mensajes(&cuenta, &chat, c.canal.pendientes.take());
            }
        });
    }

    /// Han cambiado las visualizaciones de unas publicaciones.
    pub fn vistas_recibidas(&self, vistas: &[(String, u32)]) {
        for (id, n) in vistas {
            self.cambiar_fila(id, |f| f.vistas = compacto(*n).into());
        }
    }

    /// Ha cambiado el número de comentarios de unas publicaciones.
    pub fn comentarios_recibidos(&self, comentarios: &[(String, u32)]) {
        for (id, n) in comentarios {
            self.cambiar_fila(id, |f| f.comentarios = self::comentarios(Some(*n)).into());
        }
    }

    /// Han llegado los datos del canal.
    pub fn poner_canal(&self, info: &ChatInfo) {
        let v = &self.ventana;
        v.set_subtitulo(subtitulo(info.member_count, info.description.as_deref()).into());
        v.set_canal_con_enlace(info.link.is_some());
        *self.canal.enlace.borrow_mut() = info.link.clone();
    }

    fn compartir_canal(&self) {
        let Some(enlace) = self.canal.enlace.borrow().clone() else { return };
        self.ventana.invoke_copiar_texto(enlace.as_str().into());
        self.envio.avisar_un_rato(self, t!("Enlace del canal copiado: {enlace}"), Duration::from_secs(6));
    }

    /// Deja la ventana sin nada de otro canal (en el modo lite se reutiliza).
    pub fn limpiar_canal(v: &VentanaConversacion, chat: &ChatSummary) {
        let canal = chat.kind == ChatKind::Channel;
        v.set_canal(canal);
        v.set_comentarios(chat.comments);
        if chat.comments {
            v.set_subtitulo(t!("Los puede leer cualquiera que vea el canal").into());
        }
        v.set_canal_con_enlace(false);
        v.set_es_tuyo(false);
        v.set_dejando_canal(false);
        if canal {
            v.set_subtitulo(subtitulo(chat.members, None).into());
        }
    }

    pub fn conectar_canal(&self, con: impl Fn(&dyn Fn(&Conversacion, &Rc<App>)) + Clone + 'static) {
        let v = &self.ventana;
        v.on_publicacion_vista({
            let con = con.clone();
            move |id: SharedString| con(&|c, app| c.publicacion_vista(app, &id))
        });
        v.on_silenciar({
            let con = con.clone();
            move |segundos| {
                con(&|c, app| {
                    let (si, cuanto) = lista::silencio(segundos);
                    app.nucleo.silenciar(&c.cuenta, &c.chat, si, cuanto);
                })
            }
        });
        v.on_unirse({
            let con = con.clone();
            move || con(&|c, app| app.nucleo.unirse(&c.cuenta, &c.chat))
        });
        v.on_compartir_canal({
            let con = con.clone();
            move || con(&|c, _| c.compartir_canal())
        });
        v.on_dejar_canal(move |si| {
            con(&|c, app| {
                c.ventana.set_dejando_canal(false);
                if si {
                    app.nucleo.dejar_chat(&c.cuenta, &c.chat);
                }
            });
        });
    }
}

/// «Canal · 48,2 mil seguidores · La actualidad de la tecnología».
fn subtitulo(seguidores: Option<u32>, descripcion: Option<&str>) -> String {
    let mut partes = vec![t!("Canal").to_string()];
    match seguidores {
        Some(1) => partes.push(t!("1 seguidor").into()),
        // «1,2 M de seguidores».
        Some(n) if n >= 1_000_000 => partes.push(t!("{} de seguidores", compacto(n))),
        Some(n) => partes.push(t!("{} seguidores", compacto(n))),
        None => {}
    }
    if let Some(d) = descripcion {
        partes.push(crate::texto::una_linea(d));
    }
    partes.join(" · ")
}

/// El botón de los comentarios; vacío si no se puede comentar.
pub fn comentarios(cuantos: Option<u32>) -> String {
    match cuantos {
        None => String::new(),
        Some(0) => t!("Comentar").into(),
        Some(1) => t!("1 comentario").into(),
        Some(n) if n >= 1_000_000 => t!("{} de comentarios", compacto(n)),
        Some(n) => t!("{} comentarios", compacto(n)),
    }
}

/// Un número en poco sitio: 8312, «48,2 mil», «1,2 M». Recortado, no redondeado: no dice más de lo
/// que hay.
pub fn compacto(n: u32) -> String {
    let (divisor, millones) = match n {
        0..10_000 => return n.to_string(),
        10_000..1_000_000 => (1_000, false),
        _ => (1_000_000, true),
    };
    let (entero, decima) = (n / divisor, n % divisor / (divisor / 10));
    let n = if decima == 0 || entero >= 100 {
        entero.to_string()
    } else {
        format!("{entero}{}{decima}", zumby_i18n::coma())
    };
    if millones { t!("{n} M") } else { t!("{n} mil") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeros_en_poco_sitio() {
        let casos = [
            (0, "0"),
            (8_312, "8312"),
            (10_000, "10 mil"),
            (48_213, "48,2 mil"),
            (99_999, "99,9 mil"),
            (999_999, "999 mil"),
            (1_250_000, "1,2 M"),
        ];
        for (n, texto) in casos {
            assert_eq!(compacto(n), texto);
        }
    }

    #[test]
    fn boton_de_los_comentarios() {
        let casos =
            [(None, ""), (Some(0), "Comentar"), (Some(1), "1 comentario"), (Some(12_300), "12,3 mil comentarios")];
        for (n, texto) in casos {
            assert_eq!(comentarios(n), texto);
        }
    }

    #[test]
    fn subtitulo_del_canal() {
        assert_eq!(subtitulo(Some(48_213), Some("Noticias\ny más")), "Canal · 48,2 mil seguidores · Noticias y más");
        assert_eq!(subtitulo(Some(1), None), "Canal · 1 seguidor");
        assert_eq!(subtitulo(Some(2_000_000), None), "Canal · 2 M de seguidores");
        assert_eq!(subtitulo(None, None), "Canal");
    }
}
