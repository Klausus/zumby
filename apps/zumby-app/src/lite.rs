//! Modo lite (§5, `ModoLite.dc.html`): una sola ventana con los chats de todas las cuentas a la
//! izquierda y las conversaciones en pestañas.
//!
//! - La ventana es la de conversación (`VentanaConversacion` con `lite`), y solo la pestaña activa
//!   tiene montada su `Conversacion`. De las demás se guarda el título, la posición del scroll y
//!   cuántos mensajes nuevos tienen (el borrador ya se guarda en la base al cambiar de pestaña).
//! - Una pestaña con mensajes nuevos parpadea en naranja unos segundos y se queda naranja.
//! - Un zumbido de otra pestaña hace temblar la ventana entera.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::{Color, ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use zumby_core::protocolo::{ChatKind, ChatSummary};

use crate::conversacion::{self, Conversacion};
use crate::{App, EstadoModulo, FilaLite, PestanaLite, VentanaConversacion, lista};
use zumby_i18n::t;

/// Veces que cambia de color una pestaña con mensajes nuevos antes de quedarse naranja.
const PARPADEOS: u32 = 6;

struct Pestana {
    cuenta: String,
    chat: String,
    titulo: String,
    /// Distancia desde el final de la lista al salir de la pestaña.
    desde_abajo: f32,
    /// Mensajes sin leer (de la base) cuando no es la activa.
    nuevos: u32,
}

pub struct Lite {
    pub ventana: VentanaConversacion,
    pestanas: RefCell<Vec<Pestana>>,
    activa: Cell<Option<usize>>,
    /// La conversación de la pestaña activa (también está en `App::conversaciones`).
    conversacion: RefCell<Option<Rc<Conversacion>>>,
    busqueda: RefCell<String>,
    temblor: Rc<Timer>,
    parpadeo: Rc<Timer>,
    parpadeos: Rc<Cell<u32>>,
}

impl Lite {
    pub fn crear(app: &Rc<App>) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaConversacion::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        crate::actualizar::vestir(&ventana);
        ventana.set_lite(true);
        ventana.set_hay_conversacion(false);
        ventana.set_parpadeo(true);
        ventana.window().set_position(slint::LogicalPosition::new(60.0, 50.0));
        let lite = Rc::new(Self {
            ventana,
            pestanas: RefCell::default(),
            activa: Cell::new(None),
            conversacion: RefCell::default(),
            busqueda: RefCell::default(),
            temblor: Rc::default(),
            parpadeo: Rc::default(),
            parpadeos: Rc::default(),
        });
        lite.conectar(app);
        lite.poner_marco(app);
        Ok(lite)
    }

    fn conectar(self: &Rc<Self>, app: &Rc<App>) {
        let v = &self.ventana;
        let debil = Rc::downgrade(self);
        let app_debil = Rc::downgrade(app);
        let con = Rc::new(move |f: &dyn Fn(&Rc<Self>, &Rc<App>)| {
            if let (Some(l), Some(app)) = (debil.upgrade(), app_debil.upgrade()) {
                f(&l, &app);
            }
        });
        v.on_buscar_lite({
            let con = con.clone();
            move |texto| {
                con(&|l, app| {
                    *l.busqueda.borrow_mut() = texto.to_string();
                    l.refrescar_lista(app);
                    app.busqueda.cambia(app, &texto);
                })
            }
        });
        v.set_resultados(app.busqueda.modelo());
        v.on_pulsar_resultado({
            let con = con.clone();
            move |i| con(&|_, app| app.busqueda.pulsar(app, i as usize))
        });
        v.on_elegir_chat({
            let con = con.clone();
            move |cuenta, chat| {
                con(&|_, app| {
                    app.abrir_conversacion(&cuenta, &chat);
                })
            }
        });
        v.on_silenciar_chat({
            let con = con.clone();
            move |cuenta, chat, segundos| {
                con(&|_, app| {
                    let (si, cuanto) = lista::silencio(segundos);
                    app.nucleo.silenciar(&cuenta, &chat, si, cuanto);
                })
            }
        });
        v.on_elegir_pestana({
            let con = con.clone();
            move |i| con(&|l, app| l.activar(app, i as usize))
        });
        v.on_cerrar_pestana({
            let con = con.clone();
            move |i| con(&|l, app| l.cerrar_pestana(app, i as usize))
        });
        v.on_abrir_en_ventana({
            let con = con.clone();
            move || con(&|l, app| l.sacar_a_ventana(app))
        });
        v.on_modo_clasico({
            let con = con.clone();
            move || {
                let con = con.clone();
                // Fuera del callback: cambiar de modo destruye esta ventana.
                Timer::single_shot(Duration::ZERO, move || con(&|_, app| app.cambiar_modo("clasico")));
            }
        });
        v.on_ajustes({
            let con = con.clone();
            move || con(&|_, app| app.abrir_ajustes(None))
        });
        v.on_estados({
            let con = con.clone();
            move || con(&|_, app| crate::historias::abrir(app, None))
        });
        v.on_descubrir({
            let con = con.clone();
            move |texto| con(&|_, app| crate::descubrir::abrir(app, &texto))
        });
        v.on_modulo({
            let con = con.clone();
            move |cuenta| con(&|_, app| app.pulsar_modulo(&cuenta))
        });
        v.window().on_close_requested({
            let con = con.clone();
            move || {
                con(&|_, app| app.cerrar_lista());
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    /// Botones de la barra de título. Cada `Conversacion` montada pone los suyos, así que se
    /// vuelven a poner después de montarla: cerrar la ventana lite es como cerrar la lista.
    fn poner_marco(&self, app: &Rc<App>) {
        let v = &self.ventana;
        let debil = v.as_weak();
        v.on_arrastrar(move || {
            if let Some(v) = debil.upgrade() {
                crate::arrastrar(v.window());
            }
        });
        let debil = v.as_weak();
        v.on_maximizar(move || {
            if let Some(v) = debil.upgrade() {
                crate::alternar_maximizada(v.window());
            }
        });
        let debil = v.as_weak();
        v.on_minimizar(move || {
            if let Some(v) = debil.upgrade() {
                v.window().set_minimized(true);
            }
        });
        let app = Rc::downgrade(app);
        v.on_cerrar(move || {
            if let Some(app) = app.upgrade() {
                app.cerrar_lista();
            }
        });
    }

    pub fn a_la_vista(&self) -> bool {
        self.ventana.window().is_visible()
    }

    /// Cierra la ventana sin cerrar Zumby. Las pestañas se recuerdan, pero la activa se desmonta: con
    /// la ventana cerrada no hay nada sonando ni moviéndose, y lo que llegue no cuenta como leído.
    pub fn esconder(&self, app: &App) {
        let _ = self.ventana.hide();
        if let Some(c) = self.conversacion() {
            app.parar_nota_de(&c.cuenta, &c.chat);
        }
        self.desmontar(app);
    }

    /// La enseña otra vez, con la pestaña que había.
    pub fn traer(&self, app: &Rc<App>) {
        if let Some(i) = self.activa.get() {
            self.activar(app, i);
        }
        crate::bandeja::traer(&self.ventana);
    }

    pub fn mostrar(&self) {
        self.ventana.window().set_minimized(false);
        let _ = crate::mostrar(&self.ventana);
    }

    /// Las pestañas abiertas (cuenta, chat), con la activa al final.
    pub fn abiertas(&self) -> Vec<(String, String)> {
        let pestanas = self.pestanas.borrow();
        let mut v: Vec<(String, String)> = pestanas.iter().map(|p| (p.cuenta.clone(), p.chat.clone())).collect();
        if let Some(i) = self.activa.get() {
            let activa = v.remove(i);
            v.push(activa);
        }
        v
    }

    pub fn cuantas(&self) -> usize {
        self.pestanas.borrow().len()
    }

    pub fn conversacion(&self) -> Option<Rc<Conversacion>> {
        self.conversacion.borrow().clone()
    }

    fn indice(&self, cuenta: &str, chat: &str) -> Option<usize> {
        self.pestanas.borrow().iter().position(|p| p.cuenta == cuenta && p.chat == chat)
    }

    /// Abre el chat en su pestaña (nueva o la que ya tenía) y la activa.
    pub fn abrir_pestana(&self, app: &Rc<App>, cuenta: &str, chat: &str) -> Option<Rc<Conversacion>> {
        let i = match self.indice(cuenta, chat) {
            Some(i) => i,
            None => self.anadir(app, cuenta, chat)?,
        };
        self.activar(app, i);
        self.mostrar();
        self.conversacion()
    }

    /// Añade la pestaña sin activarla. Devuelve su posición.
    fn anadir(&self, app: &App, cuenta: &str, chat: &str) -> Option<usize> {
        if let Some(i) = self.indice(cuenta, chat) {
            return Some(i);
        }
        let titulo = match app.nucleo.chat(cuenta, chat) {
            Ok(Some(r)) => crate::texto::titulo(&r.title),
            Ok(None) => return None,
            Err(e) => {
                eprintln!("[zumby] no se pudo leer el chat: {e}");
                return None;
            }
        };
        let mut pestanas = self.pestanas.borrow_mut();
        pestanas.push(Pestana { cuenta: cuenta.into(), chat: chat.into(), titulo, desde_abajo: 0.0, nuevos: 0 });
        Some(pestanas.len() - 1)
    }

    /// Desmonta la conversación activa y guarda dónde estaba.
    fn desmontar(&self, app: &App) {
        let Some(c) = self.conversacion.borrow_mut().take() else { return };
        if let Some(i) = self.activa.get()
            && let Some(p) = self.pestanas.borrow_mut().get_mut(i)
        {
            p.desde_abajo = c.desde_abajo();
        }
        c.desmontar(app);
        app.conversaciones.borrow_mut().remove(&(c.cuenta.clone(), c.chat.clone()));
        // Se suelta fuera del callback que la está quitando.
        Timer::single_shot(Duration::ZERO, move || drop(c));
    }

    /// Vuelve a poner la pestaña activa, para cambiar de idioma.
    pub fn volver_a_montar(&self, app: &Rc<App>) {
        // Cerrada no hay ninguna montada: se montará al abrirla.
        if !self.a_la_vista() {
            return;
        }
        let Some(i) = self.activa.get() else { return };
        self.desmontar(app);
        self.activar(app, i);
    }

    pub fn activar(&self, app: &Rc<App>, i: usize) {
        if self.activa.get() == Some(i) && self.conversacion.borrow().is_some() {
            return;
        }
        let (cuenta, chat, desde_abajo) = {
            let pestanas = self.pestanas.borrow();
            let Some(p) = pestanas.get(i) else { return };
            (p.cuenta.clone(), p.chat.clone(), p.desde_abajo)
        };
        self.desmontar(app);
        let resumen = match app.nucleo.chat(&cuenta, &chat) {
            Ok(Some(r)) => r,
            _ => {
                self.quitar(app, &cuenta, &chat);
                return;
            }
        };
        self.activa.set(Some(i));
        app.avisos.cerrar(&cuenta, &chat);
        let c = Conversacion::montar(app, self.ventana.clone_strong(), &cuenta, &resumen);
        self.poner_marco(app);
        c.ir_desde_abajo(app, desde_abajo);
        self.ventana.invoke_enfocar_entrada();
        app.conversaciones.borrow_mut().insert((cuenta, chat), c.clone());
        *self.conversacion.borrow_mut() = Some(c);
        if let Some(p) = self.pestanas.borrow_mut().get_mut(i) {
            p.nuevos = 0;
        }
        self.pintar_pestanas();
        self.refrescar_lista(app);
    }

    pub fn cerrar_pestana(&self, app: &Rc<App>, i: usize) {
        let Some(activa) = self.activa.get() else {
            self.quitar_indice(app, i);
            return;
        };
        if i == activa {
            self.desmontar(app);
            let p = self.pestanas.borrow_mut().remove(i);
            app.parar_nota_de(&p.cuenta, &p.chat);
            self.activa.set(None);
            let quedan = self.pestanas.borrow().len();
            if quedan == 0 {
                self.ventana.set_hay_conversacion(false);
                self.pintar_pestanas();
                self.refrescar_lista(app);
            } else {
                // La de al lado, como en un navegador.
                self.activar(app, i.min(quedan - 1));
            }
        } else {
            self.quitar_indice(app, i);
        }
    }

    /// Quita una pestaña que no es la activa.
    fn quitar_indice(&self, app: &App, i: usize) {
        if i >= self.pestanas.borrow().len() {
            return;
        }
        let p = self.pestanas.borrow_mut().remove(i);
        app.parar_nota_de(&p.cuenta, &p.chat);
        if let Some(a) = self.activa.get()
            && a > i
        {
            self.activa.set(Some(a - 1));
        }
        self.pintar_pestanas();
        self.refrescar_lista(app);
    }

    /// Cierra la pestaña de un chat, si la hay, y pasa a la de al lado.
    pub fn cerrar_chat(&self, app: &Rc<App>, cuenta: &str, chat: &str) {
        if let Some(i) = self.indice(cuenta, chat) {
            self.cerrar_pestana(app, i);
        }
    }

    /// Quita la pestaña de un chat, si la hay (p. ej. al cerrar la sesión de su cuenta).
    pub fn quitar(&self, app: &App, cuenta: &str, chat: &str) {
        let Some(i) = self.indice(cuenta, chat) else { return };
        if self.activa.get() == Some(i) {
            self.desmontar(app);
            self.activa.set(None);
            self.ventana.set_hay_conversacion(false);
        }
        self.quitar_indice(app, i);
    }

    /// La ventana lite es la activa.
    pub fn enfocada(&self) -> bool {
        self.ventana.window().with_winit_window(|w| w.has_focus()).unwrap_or(false)
    }

    pub fn tiene(&self, cuenta: &str, chat: &str) -> bool {
        self.indice(cuenta, chat).is_some()
    }

    /// «Abrir en ventana»: la pestaña activa pasa a su propia ventana (como en el modo clásico).
    fn sacar_a_ventana(&self, app: &Rc<App>) {
        let Some(i) = self.activa.get() else { return };
        let (cuenta, chat) = {
            let pestanas = self.pestanas.borrow();
            let Some(p) = pestanas.get(i) else { return };
            (p.cuenta.clone(), p.chat.clone())
        };
        self.cerrar_pestana(app, i);
        app.abrir_ventana(&cuenta, &chat);
    }

    /// Un zumbido de un chat que no es la pestaña activa: su pestaña (nueva si no estaba) se pone
    /// naranja y la ventana entera tiembla (§8).
    pub fn zumbido(&self, app: &Rc<App>, cuenta: &str, chat: &str, tipo: ChatKind) {
        if self.anadir(app, cuenta, chat).is_none() {
            return;
        }
        if !self.a_la_vista() {
            self.traer(app);
        }
        if self.activa.get().is_none() {
            let i = self.indice(cuenta, chat).unwrap_or_default();
            self.activar(app, i);
        } else {
            self.refrescar_lista(app);
        }
        if conversacion::tiembla(app, cuenta, chat, tipo) {
            conversacion::sacudir(app, &self.ventana, &self.temblor);
        }
    }

    fn pintar_pestanas(&self) {
        let pestanas = self.pestanas.borrow();
        let filas: Vec<PestanaLite> = pestanas
            .iter()
            .map(|p| PestanaLite { titulo: p.titulo.as_str().into(), nuevos: p.nuevos.min(999) as i32 })
            .collect();
        self.ventana.set_pestanas(ModelRc::new(VecModel::from(filas)));
        self.ventana.set_pestana_activa(self.activa.get().map_or(-1, |i| i as i32));
    }

    /// Las pestañas que no están delante y tienen mensajes nuevos parpadean unos segundos y se
    /// quedan en naranja. Sin un reloj continuo: así no se redibuja nada en reposo.
    fn parpadear(&self) {
        self.ventana.set_parpadeo(true);
        self.parpadeos.set(0);
        if self.parpadeo.running() {
            return;
        }
        let (v, n, reloj) = (self.ventana.as_weak(), self.parpadeos.clone(), Rc::downgrade(&self.parpadeo));
        self.parpadeo.start(TimerMode::Repeated, Duration::from_millis(500), move || {
            let Some(v) = v.upgrade() else { return };
            n.set(n.get() + 1);
            if n.get() >= PARPADEOS {
                v.set_parpadeo(true);
                if let Some(reloj) = reloj.upgrade() {
                    reloj.stop();
                }
            } else {
                v.set_parpadeo(n.get() % 2 == 0);
            }
        });
    }

    /// Vuelve a pintar la lista de chats (con la búsqueda), las pestañas con mensajes nuevos y la
    /// barra de abajo.
    pub fn refrescar_lista(&self, app: &App) {
        let chats = match app.nucleo.chats() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[zumby] no se pudo leer la lista de chats: {e}");
                return;
            }
        };
        // Mensajes nuevos en las pestañas de atrás: los no leídos de la base.
        let mut mas_nuevos = false;
        {
            let mut pestanas = self.pestanas.borrow_mut();
            for (i, p) in pestanas.iter_mut().enumerate() {
                if Some(i) == self.activa.get() {
                    continue;
                }
                let nuevos =
                    chats.iter().find(|(cuenta, c)| *cuenta == p.cuenta && c.id == p.chat).map_or(0, |(_, c)| c.unread);
                mas_nuevos |= nuevos > p.nuevos;
                p.nuevos = nuevos;
            }
        }
        self.pintar_pestanas();
        if mas_nuevos {
            self.parpadear();
        }

        let activa =
            self.activa.get().and_then(|i| self.pestanas.borrow().get(i).map(|p| (p.cuenta.clone(), p.chat.clone())));
        let presencias = app.presencias.borrow();
        let filas = filas(&chats, &self.busqueda.borrow(), &presencias, crate::ahora(), |cuenta, chat| {
            let abierta =
                self.tiene(cuenta, chat) || app.conversaciones.borrow().contains_key(&(cuenta.into(), chat.into()));
            let es_activa = activa.as_ref().is_some_and(|(a, b)| a == cuenta && b == chat);
            (abierta, es_activa)
        });
        self.ventana.set_chats_lite(ModelRc::new(VecModel::from(filas)));
        self.pintar_resumen(app);
    }

    /// "1 ventana · 3 pestañas abiertas" (más las conversaciones sacadas a su ventana).
    fn pintar_resumen(&self, app: &App) {
        let fuera = app.conversaciones.borrow().len() - usize::from(self.conversacion.borrow().is_some());
        let ventanas = 1 + fuera;
        let pestanas = self.pestanas.borrow().len();
        let ventanas = if ventanas == 1 { t!("1 ventana").to_string() } else { t!("{ventanas} ventanas") };
        let pestanas = match pestanas {
            0 => t!("ninguna pestaña abierta").to_string(),
            1 => t!("1 pestaña abierta").to_string(),
            n => t!("{n} pestañas abiertas"),
        };
        self.ventana.set_resumen_lite(format!("{ventanas} · {pestanas}").into());
    }

    pub fn poner_perfil(&self, nombre: &str, foto: slint::SharedString, estado: &str, mensaje: &str) {
        let v = &self.ventana;
        v.set_foto_perfil(foto);
        v.set_nombre_perfil(nombre.into());
        v.set_iniciales_perfil(conversacion::iniciales(nombre).into());
        let (texto, color) = match estado {
            "ausente" => (t!("Ausente"), Color::from_rgb_u8(0xe0, 0xa1, 0x00)),
            "ocupado" => (t!("Ocupado"), Color::from_rgb_u8(0xd1, 0x34, 0x38)),
            "invisible" => (t!("Sin conexión"), Color::from_rgb_u8(0x9a, 0xa6, 0xb3)),
            _ => (t!("Disponible"), Color::from_rgb_u8(0x2f, 0x9e, 0x44)),
        };
        v.set_estado_perfil(texto.into());
        v.set_color_perfil(color);
        v.set_mensaje_perfil(mensaje.into());
    }

    pub fn poner_modulos(&self, modulos: Vec<EstadoModulo>) {
        self.ventana.set_modulos(ModelRc::new(VecModel::from(modulos)));
    }
}

/// Los chats de todas las cuentas, del más reciente al más antiguo, filtrados por la búsqueda.
/// `abierta(cuenta, chat)` dice si tiene pestaña (o ventana) y si es la activa.
fn filas(
    chats: &[(String, ChatSummary)],
    busqueda: &str,
    presencias: &crate::lista::Presencias,
    ahora: i64,
    abierta: impl Fn(&str, &str) -> (bool, bool),
) -> Vec<FilaLite> {
    let buscando = crate::lista::normalizar(busqueda.trim());
    let mut visibles: Vec<&(String, ChatSummary)> = chats
        .iter()
        .filter(|(_, c)| buscando.is_empty() || crate::lista::normalizar(&c.title).contains(&buscando))
        .collect();
    visibles.sort_by_key(|(_, c)| std::cmp::Reverse(c.last_activity.unwrap_or_default()));
    visibles
        .into_iter()
        .map(|(cuenta, c)| {
            let (etiqueta, color_etiqueta) = crate::cuentas::etiqueta(cuenta);
            let (fondo, tinta) = conversacion::colores_avatar(&c.title);
            let (abierta, activa) = abierta(cuenta, &c.id);
            let estado = presencias.get(&(cuenta.clone(), c.id.clone())).copied();
            let (punto, anillo) = crate::presencia::colores(estado, ahora);
            FilaLite {
                presencia: c.kind == ChatKind::Direct,
                punto,
                anillo,
                cuenta: cuenta.to_string().into(),
                id: c.id.as_str().into(),
                titulo: crate::texto::titulo(&c.title).into(),
                preview: crate::texto::vista_previa(c.last_message.as_deref().unwrap_or_default()).into(),
                hora: c.last_activity.map(conversacion::hora_corta).unwrap_or_default().into(),
                unread: c.unread.min(i32::MAX as u32) as i32,
                etiqueta: etiqueta.into(),
                color_etiqueta,
                iniciales: conversacion::iniciales(&c.title).into(),
                foto: crate::fotos::clave(cuenta, c.photo.as_deref()),
                fondo,
                tinta,
                grupo: c.kind == ChatKind::Group,
                bot: c.kind == ChatKind::Bot,
                silenciado: c.muted,
                abierta,
                activa,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, titulo: &str, cuando: i64) -> (String, ChatSummary) {
        let c = ChatSummary {
            id: id.into(),
            title: titulo.into(),
            kind: ChatKind::Direct,
            unread: 0,
            last_message: Some("hola".into()),
            last_activity: Some(cuando),
            encryption: None,
            muted: false,
            members: None,
            read_only: false,
            not_joined: false,
            comments: false,
            photo: None,
        };
        ("fake-1".into(), c)
    }

    #[test]
    fn chats_del_mas_reciente_y_buscando() {
        let chats = vec![chat("1", "Ana García", 100), chat("2", "Marc Puig", 300), chat("3", "Mamá", 200)];
        let titulos = |f: &[FilaLite]| f.iter().map(|f| f.titulo.to_string()).collect::<Vec<_>>();
        let sin = crate::lista::Presencias::default();
        let todas = filas(&chats, "", &sin, 0, |_, chat| (chat == "3", chat == "3"));
        assert_eq!(titulos(&todas), ["Marc Puig", "Mamá", "Ana García"]);
        assert!(todas[1].activa && todas[1].abierta && !todas[0].abierta);
        // Sin mayúsculas ni acentos.
        assert_eq!(titulos(&filas(&chats, "  MAMA ", &sin, 0, |_, _| (false, false))), ["Mamá"]);
        assert!(filas(&chats, "nadie", &sin, 0, |_, _| (false, false)).is_empty());
    }
}
