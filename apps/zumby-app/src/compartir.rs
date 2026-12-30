//! Reenviar un mensaje a otros chats de la misma cuenta, y los botones de los bots que piden elegir
//! un chat (CLAUDE.md §13, fase 7). Los dos usan el mismo diálogo.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ModelRc, SharedString, VecModel};
use zumby_core::protocolo::{ChatKind, ChatSummary};

use crate::conversacion::{self, Conversacion};
use crate::{App, Destino, lista};

/// Un servicio no deja reenviar a cientos a la vez, y nadie lo necesita.
const MAXIMO: usize = 20;

#[derive(Default)]
pub struct Compartir {
    que: RefCell<Option<Que>>,
    /// En el orden en que se han marcado.
    elegidos: RefCell<Vec<String>>,
    busqueda: RefCell<String>,
}

enum Que {
    /// Estos mensajes de esta conversación.
    Mensajes(Vec<String>),
    /// Lo que hay que poner en el cuadro del chat elegido (`@bot texto`).
    Escribir(String),
}

impl Conversacion {
    pub fn conectar_compartir(self: &Rc<Self>, app: &Rc<App>) {
        let (c, a) = (Rc::downgrade(self), Rc::downgrade(app));
        let con = Rc::new(move |f: &dyn Fn(&Rc<Conversacion>, &Rc<App>)| {
            if let (Some(c), Some(app)) = (c.upgrade(), a.upgrade()) {
                f(&c, &app);
            }
        });
        let v = &self.ventana;
        v.on_buscar_destino({
            let con = con.clone();
            move |texto| {
                con(&|c, app| {
                    c.compartir.busqueda.replace(texto.to_string());
                    c.pintar_destinos(app);
                })
            }
        });
        v.on_elegir_destino({
            let con = con.clone();
            move |id| con(&|c, app| c.elegir_destino(app, &id))
        });
        v.on_reenviar({
            let con = con.clone();
            move || con(&|c, app| c.reenviar(app))
        });
        v.on_ver_estados({
            let con = con.clone();
            move || con(&|c, app| crate::historias::abrir(app, Some((&c.cuenta, &c.chat))))
        });
        v.on_cerrar_compartir(move || con(&|c, _| c.cerrar_compartir()));
    }

    /// «Reenviar…», cuando el servicio ha dicho que se puede.
    pub fn empezar_reenvio(&self, app: &App, id: &str) {
        let ids = self.juntos(id);
        let (_, mut texto, _) = self.cita(app, id);
        // TODO(i18n): con Fluent (§9).
        if ids.len() > 1 {
            texto = format!("{} fotos y vídeos: {texto}", ids.len());
        }
        self.abrir_compartir(app, Que::Mensajes(ids), "Reenviar a…", texto);
    }

    /// El botón de un bot que pide elegir un chat.
    pub fn elegir_donde_escribir(&self, app: &App, texto: String) {
        // TODO(i18n): con Fluent (§9).
        let titulo = if texto.starts_with('@') { "Elige un chat para compartirlo" } else { "Elige un chat" };
        self.abrir_compartir(app, Que::Escribir(texto), titulo, String::new());
    }

    fn abrir_compartir(&self, app: &App, que: Que, titulo: &str, trozo: String) {
        let v = &self.ventana;
        v.set_compartir_uno(matches!(que, Que::Escribir(_)));
        v.set_compartir_titulo(titulo.into());
        v.set_compartir_que(trozo.into());
        self.compartir.que.replace(Some(que));
        self.compartir.elegidos.borrow_mut().clear();
        self.compartir.busqueda.borrow_mut().clear();
        self.pintar_destinos(app);
        v.set_compartiendo(true);
    }

    pub fn cerrar_compartir(&self) {
        self.compartir.que.replace(None);
        self.ventana.set_compartiendo(false);
        self.ventana.set_destinos(ModelRc::default());
    }

    /// Los chats de la cuenta en los que se puede escribir, del más reciente al más antiguo.
    fn pintar_destinos(&self, app: &App) {
        let busca = lista::normalizar(self.compartir.busqueda.borrow().trim());
        let elegidos = self.compartir.elegidos.borrow();
        let chats = app.nucleo.chats().unwrap_or_default();
        let filas: Vec<Destino> = destinos(chats, &self.cuenta, &busca)
            .into_iter()
            .map(|c| {
                let (fondo, tinta) = conversacion::colores_avatar(&c.title);
                Destino {
                    elegido: elegidos.contains(&c.id),
                    id: c.id.as_str().into(),
                    titulo: crate::texto::una_linea(&c.title).into(),
                    iniciales: conversacion::iniciales(&c.title).into(),
                    foto: crate::fotos::clave(&self.cuenta, c.photo.as_deref()),
                    fondo,
                    tinta,
                    grupo: c.kind == ChatKind::Group,
                    bot: c.kind == ChatKind::Bot,
                }
            })
            .collect();
        self.ventana.set_elegidos(elegidos.len() as i32);
        self.ventana.set_destinos(ModelRc::new(VecModel::from(filas)));
    }

    fn elegir_destino(&self, app: &Rc<App>, id: &SharedString) {
        let texto = match &*self.compartir.que.borrow() {
            Some(Que::Escribir(texto)) => Some(texto.clone()),
            Some(Que::Mensajes(_)) => None,
            None => return,
        };
        let Some(texto) = texto else {
            {
                let mut elegidos = self.compartir.elegidos.borrow_mut();
                match elegidos.iter().position(|e| *e == id.as_str()) {
                    Some(i) => drop(elegidos.remove(i)),
                    None if elegidos.len() < MAXIMO => elegidos.push(id.to_string()),
                    None => {}
                }
            }
            // Cambia una fila: la lista entera se rehace, pero no se mueve.
            return self.marcar_destinos();
        };
        self.cerrar_compartir();
        if let Some(c) = app.abrir_conversacion(&self.cuenta, id) {
            c.escribir_en_el_cuadro(&texto);
        }
    }

    fn marcar_destinos(&self) {
        use slint::Model;
        let elegidos = self.compartir.elegidos.borrow();
        let filas = self.ventana.get_destinos();
        for i in 0..filas.row_count() {
            if let Some(mut f) = filas.row_data(i) {
                let elegido = elegidos.iter().any(|e| *e == f.id.as_str());
                if f.elegido != elegido {
                    f.elegido = elegido;
                    filas.set_row_data(i, f);
                }
            }
        }
        self.ventana.set_elegidos(elegidos.len() as i32);
    }

    fn reenviar(&self, app: &App) {
        let Some(Que::Mensajes(ids)) = self.compartir.que.replace(None) else { return };
        let a = std::mem::take(&mut *self.compartir.elegidos.borrow_mut());
        self.cerrar_compartir();
        if !a.is_empty() {
            // TODO(i18n): con Fluent (§9).
            self.envio.avisar(self, "Reenviando…".into(), false);
            app.nucleo.reenviar(&self.cuenta, &self.chat, ids, a);
        }
    }

    /// Ha terminado de reenviar.
    pub fn reenviado(&self, app: &App, a: &[String], error: Option<String>) {
        // TODO(i18n): con Fluent (§9).
        let texto = match (a, &error) {
            (_, Some(e)) if a.is_empty() => format!("No se pudo reenviar: {e}"),
            (_, Some(e)) => format!("Solo se ha reenviado a {}: {e}", cuantos(a.len())),
            ([uno], None) => {
                let chat = app.nucleo.chat(&self.cuenta, uno).ok().flatten();
                let titulo = chat.map(|c| crate::texto::una_linea(&c.title)).unwrap_or_default();
                format!("Reenviado a {titulo}.")
            }
            _ => format!("Reenviado a {}.", cuantos(a.len())),
        };
        if error.is_some() {
            self.envio.avisar(self, texto, true);
        } else {
            self.envio.avisar_un_rato(self, texto, Duration::from_secs(4));
        }
    }

    /// Pone un texto en el cuadro de escribir, sin enviarlo, con el cursor al final.
    pub fn escribir_en_el_cuadro(&self, texto: &str) {
        let v = &self.ventana;
        let fin = texto.len() as i32;
        v.set_borrador(texto.into());
        v.invoke_enfocar_entrada();
        v.invoke_seleccionar_entrada(fin, fin);
        v.invoke_texto_cambiado(texto.into());
    }
}

fn cuantos(n: usize) -> String {
    if n == 1 { "1 chat".into() } else { format!("{n} chats") }
}

fn destinos(chats: Vec<(String, ChatSummary)>, cuenta: &str, busca: &str) -> Vec<ChatSummary> {
    let mut suyos: Vec<ChatSummary> = chats
        .into_iter()
        .filter(|(c, ch)| c == cuenta && !ch.read_only && lista::normalizar(&ch.title).contains(busca))
        .map(|(_, ch)| ch)
        .collect();
    suyos.sort_by_key(|c| std::cmp::Reverse(c.last_activity));
    suyos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quien_se_puede_reenviar() {
        let chat = |id: &str, titulo: &str, hora, read_only| ChatSummary {
            last_activity: Some(hora),
            read_only,
            ..ChatSummary::new(id.to_string(), titulo.to_string(), ChatKind::Direct)
        };
        let chats = vec![
            ("tg-1".to_string(), chat("1", "Ana", 10, false)),
            ("tg-1".to_string(), chat("2", "Canal", 90, true)),
            ("tg-1".to_string(), chat("3", "Mamá", 50, false)),
            ("tg-2".to_string(), chat("4", "Otra cuenta", 60, false)),
        ];
        let ids =
            |busca: &str| -> Vec<String> { destinos(chats.clone(), "tg-1", busca).into_iter().map(|c| c.id).collect() };
        assert_eq!(ids(""), ["3", "1"], "recientes primero, solo donde se puede escribir y de esa cuenta");
        assert_eq!(ids("mama"), ["3"]);
    }
}
