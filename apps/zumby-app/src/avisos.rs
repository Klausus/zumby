//! Avisos de mensajes nuevos (CLAUDE.md §5 y §15): el aviso emergente de la esquina
//! (`Aviso.dc.html`) o la notificación del sistema.
//!
//! - Solo de mensajes en directo, de otros, en chats no silenciados y que no sean canales.
//! - Nada si la conversación está abierta y activa, ni con el estado «Ocupado».
//! - Como mucho [`MAX_AVISOS`] a la vez, apilados hacia arriba; el más nuevo, abajo. Un mensaje
//!   del mismo chat actualiza su aviso en lugar de abrir otro.
//! - Se cierran solos a los [`DURACION`], salvo con el ratón encima.
//! - En Wayland no se puede colocar una ventana en la esquina: allí, la notificación del sistema.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, LogicalPosition, Timer, TimerMode};
use zumby_core::protocolo::{ChatKind, ChatMessage, ChatSummary};
use zumby_core::zumbido::es_zumbido;

use crate::VentanaAviso;
use zumby_i18n::t;

const ANCHO: f32 = 280.0;
const ALTO: f32 = 130.0;
/// Separación entre avisos y con el borde de la pantalla.
const MARGEN: f32 = 10.0;
const MAX_AVISOS: usize = 3;
const DURACION: Duration = Duration::from_secs(7);

/// Cómo se avisa (preferencia `avisos`; se elegirá en Ajustes).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Forma {
    /// El aviso propio de la esquina (por defecto).
    Zumby,
    Sistema,
    Ninguno,
}

impl Forma {
    pub fn de(texto: &str) -> Self {
        match texto {
            "sistema" => Forma::Sistema,
            "ninguno" => Forma::Ninguno,
            _ => Forma::Zumby,
        }
    }
}

/// Lo que dice un aviso.
#[derive(Clone, Debug, PartialEq)]
pub struct Contenido {
    pub cuenta: String,
    pub chat: String,
    pub titulo: String,
    /// Nombre de la cuenta ("Telegram", "Telegram 2").
    pub nombre_cuenta: String,
    pub texto: String,
    pub grupo: bool,
    pub bot: bool,
    pub foto: slint::SharedString,
}

/// ¿Hay que avisar de este mensaje? `enfocada`: su conversación está abierta y activa.
pub fn hay_que_avisar(
    estado_propio: &str,
    chat: &ChatSummary,
    mensaje: &ChatMessage,
    en_directo: bool,
    enfocada: bool,
) -> bool {
    en_directo
        && !mensaje.outgoing
        && !enfocada
        && !chat.muted
        && chat.kind != ChatKind::Channel
        && estado_propio != "ocupado"
}

/// El texto del aviso: "Tía Rosa: ¿quién trae el postre?" en un grupo, solo el texto si no.
pub fn texto(chat: &ChatSummary, mensaje: &ChatMessage) -> String {
    let autor = crate::texto::una_linea(mensaje.sender_name.as_deref().unwrap_or(&chat.title));
    if es_zumbido(mensaje.content.text()) {
        return t!("{autor} te ha enviado un zumbido.");
    }
    let cuerpo = crate::texto::vista_previa(&crate::conversacion::descripcion(&mensaje.content));
    if chat.kind == ChatKind::Group { format!("{autor}: {cuerpo}") } else { cuerpo }
}

thread_local! {
    /// Se está creando la ventana de un aviso: el gancho de los atributos de winit la crea sin
    /// activarla, para no quitarle el foco a lo que estés haciendo.
    static CREANDO: Cell<bool> = const { Cell::new(false) };
}

/// Gancho para `BackendSelector::with_winit_window_attributes_hook`.
pub fn atributos(atributos: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    if CREANDO.with(Cell::get) {
        atributos.with_active(false).with_window_level(winit::window::WindowLevel::AlwaysOnTop)
    } else {
        atributos
    }
}

struct Abierto {
    cuenta: String,
    chat: String,
    ventana: VentanaAviso,
    cierre: Rc<Timer>,
}

#[derive(Default)]
pub struct Avisos {
    abiertos: RefCell<Vec<Abierto>>,
}

impl Avisos {
    /// Avisos de Zumby a la vista.
    pub fn cuantos(&self) -> usize {
        self.abiertos.borrow().len()
    }

    pub fn mostrar(&self, forma: Forma, contenido: Contenido) {
        let forma = if forma == Forma::Sistema && !sistema_disponible() { Forma::Zumby } else { forma };
        match forma {
            Forma::Ninguno => {}
            // El permiso se mira cada vez: sin él, el aviso de Zumby.
            Forma::Sistema => crate::sistema::mirar_permiso(move |si| {
                let contenido = contenido.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if si {
                        notificacion_sistema(&contenido);
                    } else {
                        con_avisos(|avisos| avisos.mostrar(Forma::Zumby, contenido));
                    }
                });
            }),
            Forma::Zumby if crate::es_wayland() => notificacion_sistema(&contenido),
            Forma::Zumby => {
                if let Err(e) = self.aviso_propio(contenido) {
                    eprintln!("[zumby] no se pudo mostrar el aviso: {e}");
                }
            }
        }
    }

    fn aviso_propio(&self, contenido: Contenido) -> Result<(), slint::PlatformError> {
        // Del mismo chat: se cambia el texto del que ya está y vuelve a contar el tiempo.
        if let Some(a) =
            self.abiertos.borrow().iter().find(|a| a.cuenta == contenido.cuenta && a.chat == contenido.chat)
        {
            rellenar(&a.ventana, &contenido);
            programar_cierre(&a.cierre, &a.cuenta, &a.chat);
            return Ok(());
        }
        if self.abiertos.borrow().len() >= MAX_AVISOS {
            let (cuenta, chat) = {
                let abiertos = self.abiertos.borrow();
                (abiertos[0].cuenta.clone(), abiertos[0].chat.clone())
            };
            self.cerrar(&cuenta, &chat);
        }

        CREANDO.with(|c| c.set(true));
        let ventana = VentanaAviso::new();
        CREANDO.with(|c| c.set(false));
        let ventana = ventana?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        rellenar(&ventana, &contenido);
        let (cuenta, chat) = (contenido.cuenta.clone(), contenido.chat.clone());
        ventana.on_abrir({
            let (cuenta, chat) = (cuenta.clone(), chat.clone());
            move || {
                if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                    app.avisos.cerrar(&cuenta, &chat);
                    app.abrir_desde_aviso(&cuenta, &chat);
                }
            }
        });
        ventana.on_cerrar({
            let (cuenta, chat) = (cuenta.clone(), chat.clone());
            move || con_avisos(|avisos| avisos.cerrar(&cuenta, &chat))
        });
        let cierre = Rc::new(Timer::default());
        programar_cierre(&cierre, &cuenta, &chat);
        self.abiertos.borrow_mut().push(Abierto { cuenta, chat, ventana, cierre });
        self.recolocar();
        if let Some(a) = self.abiertos.borrow().last() {
            crate::mostrar(&a.ventana)?;
        }
        Ok(())
    }

    /// Cierra el aviso de un chat (al leerlo, al pulsarlo o al pasar su tiempo).
    pub fn cerrar(&self, cuenta: &str, chat: &str) {
        crate::sistema::quitar_notificacion(cuenta, chat);
        let quitado = {
            let mut abiertos = self.abiertos.borrow_mut();
            abiertos.iter().position(|a| a.cuenta == cuenta && a.chat == chat).map(|i| abiertos.remove(i))
        };
        if let Some(a) = quitado {
            a.cierre.stop();
            let _ = a.ventana.hide();
            self.recolocar();
        }
    }

    /// Cierra los avisos de una cuenta (al quitarla).
    pub fn cerrar_cuenta(&self, cuenta: &str) {
        let chats: Vec<String> =
            self.abiertos.borrow().iter().filter(|a| a.cuenta == cuenta).map(|a| a.chat.clone()).collect();
        for chat in chats {
            self.cerrar(cuenta, &chat);
        }
    }

    /// El más nuevo abajo, en la esquina; los anteriores, encima.
    fn recolocar(&self) {
        let abiertos = self.abiertos.borrow();
        let Some(ultimo) = abiertos.last() else { return };
        let Some((x, y, ancho, alto)) = zona_de_trabajo(ultimo.ventana.window()) else { return };
        for (i, a) in abiertos.iter().rev().enumerate() {
            let fila = i as f32;
            a.ventana.window().set_position(LogicalPosition::new(
                x + ancho - ANCHO - MARGEN,
                y + alto - (ALTO + MARGEN) * (fila + 1.0),
            ));
        }
    }
}

fn con_avisos(f: impl FnOnce(&Avisos)) {
    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
        f(&app.avisos);
    }
}

fn rellenar(v: &VentanaAviso, c: &Contenido) {
    let titulo = crate::texto::una_linea(&c.titulo);
    let (fondo, tinta) = crate::conversacion::colores_avatar(&titulo);
    v.set_iniciales(crate::conversacion::iniciales(&titulo).into());
    v.set_fondo(fondo);
    v.set_tinta(tinta);
    v.set_titulo(titulo.into());
    v.set_cuenta(c.nombre_cuenta.as_str().into());
    v.set_texto(c.texto.as_str().into());
    v.set_grupo(c.grupo);
    v.set_bot(c.bot);
    v.set_foto(c.foto.clone());
}

/// Cierra el aviso pasado su tiempo; con el ratón encima, espera un poco más.
fn programar_cierre(cierre: &Rc<Timer>, cuenta: &str, chat: &str) {
    let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
    let debil = Rc::downgrade(cierre);
    cierre.start(TimerMode::SingleShot, DURACION, move || {
        con_avisos(|avisos| {
            let encima = avisos
                .abiertos
                .borrow()
                .iter()
                .find(|a| a.cuenta == cuenta && a.chat == chat)
                .is_some_and(|a| a.ventana.get_encima());
            match debil.upgrade() {
                Some(cierre) if encima => programar_cierre(&cierre, &cuenta, &chat),
                _ => avisos.cerrar(&cuenta, &chat),
            }
        });
    });
}

/// La parte de la pantalla que no tapan el Dock ni la barra de tareas, en puntos lógicos y con
/// el origen arriba a la izquierda: (x, y, ancho, alto).
pub fn zona_de_trabajo(ventana: &slint::Window) -> Option<(f32, f32, f32, f32)> {
    #[cfg(target_os = "macos")]
    if let Some(zona) = zona_macos() {
        return Some(zona);
    }
    // Sin la zona de trabajo exacta (TODO: SPI_GETWORKAREA en Windows; _NET_WORKAREA en X11),
    // la pantalla principal menos un margen para la barra de tareas.
    const BARRA: f32 = 56.0;
    ventana.with_winit_window(|w| {
        let monitor = w.primary_monitor().or_else(|| w.current_monitor())?;
        let escala = monitor.scale_factor() as f32;
        let posicion = monitor.position();
        let tamano = monitor.size();
        Some((
            posicion.x as f32 / escala,
            posicion.y as f32 / escala,
            tamano.width as f32 / escala,
            tamano.height as f32 / escala - BARRA,
        ))
    })?
}

#[cfg(target_os = "macos")]
fn zona_macos() -> Option<(f32, f32, f32, f32)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let mtm = MainThreadMarker::new()?;
    // La pantalla principal (la de la barra de menús) da el origen de coordenadas.
    let pantallas = NSScreen::screens(mtm);
    let principal = pantallas.firstObject()?;
    let pantalla = NSScreen::mainScreen(mtm)?;
    let total = principal.frame();
    let visible = pantalla.visibleFrame();
    // AppKit mide desde abajo; winit, desde arriba.
    let y = total.size.height - (visible.origin.y + visible.size.height);
    Some((visible.origin.x as f32, y as f32, visible.size.width as f32, visible.size.height as f32))
}

/// ¿Se pueden usar las notificaciones del sistema? En macOS, solo desde la app instalada
/// (`Zumby.app`, con su identificador).
pub fn sistema_disponible() -> bool {
    !cfg!(target_os = "macos") || crate::sistema::en_paquete()
}

fn notificacion_sistema(c: &Contenido) {
    let titulo = format!("{} · {}", crate::texto::una_linea(&c.titulo), c.nombre_cuenta);
    let texto = crate::emoticonos::deshacer(&c.texto);
    #[cfg(target_os = "macos")]
    crate::sistema::notificar(&c.cuenta, &c.chat, &titulo, &texto);
    // En un hilo: enviarla puede tardar.
    #[cfg(not(target_os = "macos"))]
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.summary(&titulo).body(&texto).appname("Zumby");
        if let Err(e) = n.show() {
            eprintln!("[zumby] no se pudo mostrar la notificación: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zumby_core::protocolo::{FormattedText, MessageContent};

    fn chat(kind: ChatKind) -> ChatSummary {
        ChatSummary {
            id: "1".into(),
            title: "Familia".into(),
            kind,
            unread: 0,
            last_message: None,
            last_activity: None,
            encryption: None,
            muted: false,
            members: None,
            read_only: false,
            not_joined: false,
            comments: false,
            photo: None,
        }
    }

    fn mensaje(texto: &str) -> ChatMessage {
        ChatMessage {
            id: "m".into(),
            chat_id: "1".into(),
            sender_id: "rosa".into(),
            sender_name: Some("Tía Rosa".into()),
            outgoing: false,
            date: 0,
            edit_date: None,
            reply_to: None,
            forwarded: false,
            forwarded_from: None,
            status: None,
            reactions: Vec::new(),
            views: None,
            comments: None,
            album: None,
            buttons: Vec::new(),
            content: MessageContent::plain_text(FormattedText::plain(texto)),
        }
    }

    #[test]
    fn cuando_se_avisa() {
        let grupo = chat(ChatKind::Group);
        let m = mensaje("hola");
        assert!(hay_que_avisar("disponible", &grupo, &m, true, false));
        // Del historial, con la conversación activa, ocupado, silenciado, canal o propio: no.
        assert!(!hay_que_avisar("disponible", &grupo, &m, false, false));
        assert!(!hay_que_avisar("disponible", &grupo, &m, true, true));
        assert!(!hay_que_avisar("ocupado", &grupo, &m, true, false));
        assert!(hay_que_avisar("ausente", &grupo, &m, true, false));
        let mut silenciado = grupo.clone();
        silenciado.muted = true;
        assert!(!hay_que_avisar("disponible", &silenciado, &m, true, false));
        assert!(!hay_que_avisar("disponible", &chat(ChatKind::Channel), &m, true, false));
        let mut propio = m.clone();
        propio.outgoing = true;
        assert!(!hay_que_avisar("disponible", &grupo, &propio, true, false));
    }

    #[test]
    fn textos() {
        let m = mensaje("¿quién trae el postre?\nYo llevo el vino");
        assert_eq!(texto(&chat(ChatKind::Group), &m), "Tía Rosa: ¿quién trae el postre? Yo llevo el vino");
        assert_eq!(texto(&chat(ChatKind::Direct), &m), "¿quién trae el postre? Yo llevo el vino");
        assert_eq!(texto(&chat(ChatKind::Direct), &mensaje("📳")), "Tía Rosa te ha enviado un zumbido.");
        assert_eq!(Forma::de("sistema"), Forma::Sistema);
        assert_eq!(Forma::de(""), Forma::Zumby);
    }
}
