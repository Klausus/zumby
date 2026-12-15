//! Una ventana de conversación (modo clásico, §5): se crea al abrir el chat y se destruye al
//! cerrarlo.
//!
//! - Pide el historial al núcleo por páginas de [`PAGINA`] mensajes: la última al abrir y las
//!   anteriores al subir hasta arriba, sin mover lo que se está viendo.
//! - Los mensajes nuevos entran por abajo. Si el usuario estaba al final, la lista baja con ellos;
//!   si estaba leyendo más arriba, no se le mueve.
//! - Zumbidos: línea traducida, temblor y sonido (§8).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{
    Color, ComponentHandle, Model, ModelRc, PhysicalPosition, SharedString, StyledText, Timer, TimerMode, VecModel,
};
use zumby_core::almacen::MensajeGuardado;
use zumby_core::protocolo::{ChatKind, ChatMessage, ChatSummary, FormattedText, MessageContent, TypingEvent};
use zumby_core::zumbido::es_zumbido;

use crate::markdown::a_markdown;
use crate::{App, Dudosa, Mensaje, TipoMensaje, VentanaConversacion, corrector};

/// Mensajes por página de historial.
const PAGINA: u32 = 50;
/// Si pasa más que esto entre dos mensajes del mismo autor, se repite la cabecera.
const NUEVA_CABECERA: i64 = 5 * 60;
/// Espera desde la última tecla antes de pasar el corrector (§5).
const RETARDO_CORRECTOR: Duration = Duration::from_millis(400);
/// Tiempo mínimo entre dos zumbidos enviados (§8).
const ESPERA_ZUMBIDO: i32 = 10;
/// Si no llega el "ha dejado de escribir", el aviso se quita solo.
const ESCRIBIENDO_MAXIMO: Duration = Duration::from_secs(6);

/// Colores de nombre de los participantes de un grupo (sacados de los mockups).
const COLORES_AUTOR: &[u32] = &[0x7a2358, 0xa42a25, 0x1f6f6a, 0x8a5200, 0x5a46b0, 0x2c7a2c];
const COLOR_PROPIO: u32 = 0x1d4f91;

/// Lo que hace falta de cada fila para decidir la cabecera de la siguiente.
#[derive(Clone)]
struct InfoFila {
    id: String,
    autor: String,
    fecha: i64,
    /// Línea de sistema (zumbido): la fila siguiente lleva cabecera.
    sistema: bool,
}

pub struct Conversacion {
    pub cuenta: String,
    pub chat: String,
    pub ventana: VentanaConversacion,
    titulo: String,
    tipo: ChatKind,
    nombre_propio: String,
    modelo: Rc<VecModel<Mensaje>>,
    filas: RefCell<Vec<InfoFila>>,
    cargando: Cell<bool>,
    enfocada: Cell<bool>,
    temblor: Rc<Timer>,
    espera_zumbido: Rc<Timer>,
    espera_corrector: Timer,
    escribiendo: Timer,
}

impl Conversacion {
    /// Crea la ventana con la última página del historial.
    pub fn abrir(
        app: &Rc<App>,
        cuenta: &str,
        chat: &ChatSummary,
        posicion: usize,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaConversacion::new()?;
        let nombre_propio = app.nucleo.nombre_propio(cuenta).unwrap_or_else(|| "Yo".into());
        let (fondo, tinta) = colores_avatar(&chat.title);
        ventana.set_titulo(crate::texto::una_linea(&chat.title).into());
        ventana.set_subtitulo(subtitulo(chat.kind).into());
        let (etiqueta, color) = crate::etiqueta_cuenta(cuenta);
        ventana.set_etiqueta(etiqueta.into());
        ventana.set_color_etiqueta(color);
        ventana.set_enviando_como(format!("Enviando como {nombre_propio} · {}", crate::nombre_cuenta(cuenta)).into());
        ventana.set_iniciales_contacto(iniciales(&chat.title).into());
        ventana.set_fondo_contacto(fondo);
        ventana.set_tinta_contacto(tinta);
        ventana.set_iniciales_propias(iniciales(&nombre_propio).into());
        if let Ok(Some(borrador)) = app.nucleo.borrador(cuenta, &chat.id) {
            ventana.set_borrador(borrador.into());
        }
        let desplazamiento = 30.0 * (posicion % 8) as f32;
        ventana.window().set_position(slint::LogicalPosition::new(420.0 + desplazamiento, 80.0 + desplazamiento));

        let modelo = Rc::new(VecModel::default());
        ventana.set_mensajes(ModelRc::from(modelo.clone()));
        let c = Rc::new(Self {
            cuenta: cuenta.into(),
            chat: chat.id.clone(),
            ventana,
            titulo: chat.title.clone(),
            tipo: chat.kind,
            nombre_propio,
            modelo,
            filas: RefCell::default(),
            cargando: Cell::new(false),
            enfocada: Cell::new(true),
            temblor: Rc::default(),
            espera_zumbido: Rc::default(),
            espera_corrector: Timer::default(),
            escribiendo: Timer::default(),
        });

        let t = Instant::now();
        match app.nucleo.historial(cuenta, &chat.id, None, PAGINA) {
            Ok(pagina) => {
                // Puede haber más en el servicio aunque la base tenga pocos (chat sin sincronizar).
                c.ventana.set_hay_anteriores(true);
                c.anadir_al_principio(&pagina);
                if pagina.len() < PAGINA as usize {
                    c.pedir_al_modulo(app);
                }
            }
            Err(e) => eprintln!("[zumby] no se pudo leer el historial: {e}"),
        }
        eprintln!("[zumby] conversación «{}» abierta en {:.1?}", chat.title, t.elapsed());

        c.conectar(app);
        c.ventana.show()?;
        c.bajar_al_final();
        c.ventana.invoke_enfocar_entrada();
        app.nucleo.marcar_leido(cuenta, &chat.id);
        Ok(c)
    }

    fn conectar(self: &Rc<Self>, app: &Rc<App>) {
        let v = &self.ventana;
        let debil = Rc::downgrade(self);
        let app_debil = Rc::downgrade(app);
        // Atajo para los callbacks: la conversación y la app, si siguen vivas.
        let con = move |f: &dyn Fn(&Rc<Self>, &Rc<App>)| {
            if let (Some(c), Some(app)) = (debil.upgrade(), app_debil.upgrade()) {
                f(&c, &app);
            }
        };
        let con = Rc::new(con);

        v.on_arrastrar({
            let con = con.clone();
            move || {
                con(&|c, _| {
                    c.ventana.window().with_winit_window(|w| {
                        let _ = w.drag_window();
                    });
                })
            }
        });
        v.on_minimizar({
            let con = con.clone();
            move || con(&|c, _| c.ventana.window().set_minimized(true))
        });
        v.on_cerrar({
            let con = con.clone();
            move || con(&|c, app| app.cerrar_conversacion(&c.cuenta, &c.chat))
        });
        v.on_enlace(|url| crate::abrir_enlace(&url));
        v.on_cargar_anteriores({
            let con = con.clone();
            move || con(&|c, app| c.cargar_anteriores(app))
        });
        v.on_enviar({
            let con = con.clone();
            move |texto| {
                let texto = texto.trim().to_string();
                con(&|c, app| {
                    if texto.is_empty() {
                        return;
                    }
                    app.nucleo.enviar_texto(&c.cuenta, &c.chat, FormattedText::plain(texto.as_str()));
                    c.ventana.set_borrador(SharedString::new());
                    c.ventana.set_dudosas(ModelRc::default());
                })
            }
        });
        v.on_zumbido({
            let con = con.clone();
            move || {
                con(&|c, app| {
                    app.nucleo.enviar_texto(&c.cuenta, &c.chat, FormattedText::plain("📳"));
                    // Tu propia ventana también tiembla (§8).
                    app.sonido.zumbido();
                    c.temblar(app.temblor_contenido);
                    c.cuenta_atras(ESPERA_ZUMBIDO);
                })
            }
        });

        // Corrector ortográfico: se lanza RETARDO_CORRECTOR después de la última tecla.
        v.on_texto_cambiado({
            let con = con.clone();
            move |_| {
                con(&|c, app| {
                    let (c2, app2) = (Rc::downgrade(c), Rc::downgrade(app));
                    c.espera_corrector.start(TimerMode::SingleShot, RETARDO_CORRECTOR, move || {
                        if let (Some(c), Some(app)) = (c2.upgrade(), app2.upgrade()) {
                            app.pedir_correccion(&c.ventana);
                        }
                    });
                })
            }
        });
        v.on_reemplazar({
            let con = con.clone();
            move |palabra, nueva| {
                con(&|c, app| {
                    let texto = corrector::reemplazar(&c.ventana.get_borrador(), &palabra, &nueva);
                    c.ventana.set_borrador(texto.as_str().into());
                    app.pedir_correccion(&c.ventana);
                })
            }
        });

        // Al recibir el foco, lo que haya llegado mientras tanto queda leído.
        v.window().on_winit_window_event({
            let con = con.clone();
            move |_, evento| {
                if let winit::event::WindowEvent::Focused(enfocada) = evento {
                    let enfocada = *enfocada;
                    con(&|c, app| {
                        c.enfocada.set(enfocada);
                        // El cursor solo está (y parpadea) en la ventana activa: con varias
                        // conversaciones abiertas, las demás no gastan CPU en reposo.
                        if enfocada {
                            c.ventana.invoke_enfocar_entrada();
                            app.nucleo.marcar_leido(&c.cuenta, &c.chat);
                        } else {
                            c.ventana.invoke_soltar_foco();
                        }
                    });
                }
                EventResult::Propagate
            }
        });
    }

    /// Mete un mensaje nuevo (enviado o recibido) al final. Si ya estaba, lo actualiza.
    pub fn mensaje_nuevo(&self, app: &App, mensaje: &ChatMessage, en_directo: bool) {
        if let Some(i) = self.filas.borrow().iter().position(|f| f.id == mensaje.id) {
            let anterior = i.checked_sub(1).and_then(|j| self.filas.borrow().get(j).cloned());
            let guardado = MensajeGuardado { mensaje: mensaje.clone(), borrado: false };
            let (fila, _) = self.fila(&guardado, anterior.as_ref());
            self.modelo.set_row_data(i, fila);
            return;
        }
        let al_final = self.ventana.invoke_esta_al_final();
        let guardado = MensajeGuardado { mensaje: mensaje.clone(), borrado: false };
        let anterior = self.filas.borrow().last().cloned();
        let (fila, info) = self.fila(&guardado, anterior.as_ref());
        self.filas.borrow_mut().push(info);
        self.modelo.push(fila);
        if al_final || mensaje.outgoing {
            self.bajar_al_final();
        }
        if !mensaje.outgoing {
            self.dejar_de_escribir();
            if self.enfocada.get() {
                app.nucleo.marcar_leido(&self.cuenta, &self.chat);
            }
        }
        // Zumbido recibido en directo: tiembla y suena. En grupos, solo la línea (§8).
        if en_directo && !mensaje.outgoing && es_zumbido(mensaje.content.text()) && self.tipo == ChatKind::Direct {
            app.sonido.zumbido();
            self.temblar(app.temblor_contenido);
            self.ventana.window().with_winit_window(|w| {
                w.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            });
        }
    }

    /// Recarga un mensaje editado o borrado desde la base.
    pub fn recargar(&self, app: &App, id: &str) {
        let Some(i) = self.filas.borrow().iter().position(|f| f.id == id) else { return };
        // La página que acaba en ese mensaje: se pide el siguiente como referencia.
        let siguiente = self.filas.borrow().get(i + 1).map(|f| f.id.clone());
        let Ok(pagina) = app.nucleo.historial(&self.cuenta, &self.chat, siguiente.as_deref(), 1) else { return };
        let Some(guardado) = pagina.into_iter().last().filter(|g| g.mensaje.id == id) else { return };
        let anterior = i.checked_sub(1).and_then(|j| self.filas.borrow().get(j).cloned());
        let (fila, _) = self.fila(&guardado, anterior.as_ref());
        self.modelo.set_row_data(i, fila);
    }

    pub fn escribiendo(self: &Rc<Self>, evento: &TypingEvent) {
        if !evento.typing {
            self.dejar_de_escribir();
            return;
        }
        let nombre = evento.sender_name.clone().unwrap_or_else(|| self.titulo.clone());
        // TODO(i18n): con Fluent (§9).
        self.ventana.set_escribiendo(format!("{nombre} está escribiendo un mensaje...").into());
        let debil = Rc::downgrade(self);
        self.escribiendo.start(TimerMode::SingleShot, ESCRIBIENDO_MAXIMO, move || {
            if let Some(c) = debil.upgrade() {
                c.dejar_de_escribir();
            }
        });
    }

    fn dejar_de_escribir(&self) {
        self.escribiendo.stop();
        self.ventana.set_escribiendo(SharedString::new());
    }

    /// Guarda el borrador (al cerrar la ventana).
    pub fn guardar_borrador(&self, app: &App) {
        let borrador = self.ventana.get_borrador();
        if let Err(e) = app.nucleo.guardar_borrador(&self.cuenta, &self.chat, Some(borrador.as_str())) {
            eprintln!("[zumby] no se pudo guardar el borrador: {e}");
        }
    }

    /// Carga la página anterior al primer mensaje, sin mover lo que se está viendo. Si la base
    /// no tiene bastantes, pide más al módulo (llegan con `anteriores_recibidos`).
    fn cargar_anteriores(&self, app: &App) {
        if self.cargando.get() || !self.ventana.get_hay_anteriores() {
            return;
        }
        let leidos = self.leer_anteriores(app);
        if leidos < PAGINA as usize {
            self.pedir_al_modulo(app);
        }
    }

    /// Mete delante la página de la base anterior al primer mensaje. Devuelve cuántos había.
    fn leer_anteriores(&self, app: &App) -> usize {
        let primero = self.filas.borrow().first().map(|f| f.id.clone());
        let Some(primero) = primero else { return 0 };
        match app.nucleo.historial(&self.cuenta, &self.chat, Some(&primero), PAGINA) {
            Ok(pagina) => {
                self.anadir_al_principio(&pagina);
                pagina.len()
            }
            Err(e) => {
                eprintln!("[zumby] no se pudo leer el historial: {e}");
                0
            }
        }
    }

    fn pedir_al_modulo(&self, app: &App) {
        self.cargando.set(true);
        let primero = self.filas.borrow().first().map(|f| f.id.clone());
        app.nucleo.pedir_anteriores(&self.cuenta, &self.chat, primero);
    }

    /// Han llegado (y se han guardado) `cuantos` mensajes antiguos del módulo.
    pub fn anteriores_recibidos(&self, app: &App, cuantos: usize) {
        self.cargando.set(false);
        // Sin mensajes nuevos delante, el chat no tiene más.
        if cuantos == 0 || self.leer_anteriores(app) == 0 {
            self.ventana.set_hay_anteriores(false);
        }
    }

    /// Mete una página (en orden cronológico) delante de lo que ya hay.
    fn anadir_al_principio(&self, pagina: &[MensajeGuardado]) {
        let mut nuevas = Vec::with_capacity(pagina.len());
        let mut infos = Vec::with_capacity(pagina.len());
        for g in pagina {
            let (fila, info) = self.fila(g, infos.last());
            nuevas.push(fila);
            infos.push(info);
        }
        // La que era la primera puede dejar de necesitar cabecera.
        if let (Some(ultima), Some(primera)) = (infos.last(), self.filas.borrow().first())
            && let Some(mut fila) = self.modelo.row_data(0)
            && fila.tipo == TipoMensaje::Texto
        {
            fila.cabecera = lleva_cabecera(Some(ultima), primera);
            self.modelo.set_row_data(0, fila);
        }
        for (i, fila) in nuevas.into_iter().enumerate() {
            self.modelo.insert(i, fila);
        }
        self.filas.borrow_mut().splice(0..0, infos);
    }

    /// Convierte un mensaje guardado en una fila de la lista.
    fn fila(&self, g: &MensajeGuardado, anterior: Option<&InfoFila>) -> (Mensaje, InfoFila) {
        let m = &g.mensaje;
        let autor = if m.outgoing {
            self.nombre_propio.clone()
        } else {
            m.sender_name.clone().unwrap_or_else(|| self.titulo.clone())
        };
        let autor = crate::texto::una_linea(&autor);
        let texto = m.content.text();
        let zumbido = !g.borrado && matches!(m.content, MessageContent::Text { .. }) && es_zumbido(texto);
        let mut info = InfoFila { id: m.id.clone(), autor: m.sender_id.clone(), fecha: m.date, sistema: zumbido };

        // TODO(i18n): las líneas se traducirán con Fluent (§9).
        let (tipo, cuerpo, solo_emojis) = if g.borrado {
            (TipoMensaje::Aviso, StyledText::from_plain_text("Se eliminó este mensaje."), false)
        } else if zumbido {
            let linea = if m.outgoing {
                "Has enviado un zumbido.".to_string()
            } else {
                format!("{autor} te ha enviado un zumbido.")
            };
            (TipoMensaje::Sistema, StyledText::from_plain_text(&linea), false)
        } else {
            match &m.content {
                MessageContent::Text { text } => {
                    // Los arreglos de texto van tras el markdown: no deben mover los desplazamientos
                    // de las entidades.
                    let md = crate::texto::para_mostrar(&a_markdown(text));
                    let cuerpo = StyledText::from_markdown(&md).unwrap_or_else(|e| {
                        eprintln!("[zumby] markdown no válido ({e}): {md}");
                        StyledText::from_plain_text(&text.text)
                    });
                    (TipoMensaje::Texto, cuerpo, es_solo_emojis(&text.text))
                }
                otro => (TipoMensaje::Aviso, StyledText::from_plain_text(&descripcion(otro)), false),
            }
        };
        let cabecera = !zumbido && lleva_cabecera(anterior, &info);
        if g.borrado {
            info.sistema = false;
        }
        let color = if m.outgoing {
            COLOR_PROPIO
        } else if self.tipo == ChatKind::Group {
            let indice = m.sender_id.bytes().map(usize::from).sum::<usize>() % COLORES_AUTOR.len();
            COLORES_AUTOR[indice]
        } else {
            COLORES_AUTOR[0]
        };
        let fila = Mensaje {
            autor: autor.into(),
            color_autor: Color::from_argb_encoded(0xff00_0000 | color),
            propio: m.outgoing,
            hora: hora(m.date).into(),
            cabecera,
            tipo,
            cuerpo,
            solo_emojis,
            editado: m.edit_date.is_some() && !g.borrado,
        };
        (fila, info)
    }

    /// Baja al final. Se repite unas veces porque la lista virtual va ajustando su altura
    /// estimada a medida que crea filas.
    fn bajar_al_final(&self) {
        for retraso in [0u64, 30, 120] {
            let v = self.ventana.as_weak();
            Timer::single_shot(Duration::from_millis(retraso), move || {
                if let Some(v) = v.upgrade() {
                    v.invoke_ir_al_final();
                }
            });
        }
    }

    /// Cuenta atrás del botón Zumbido (límite de uno cada pocos segundos, §8).
    fn cuenta_atras(&self, segundos: i32) {
        self.ventana.set_segundos_espera(segundos);
        let v = self.ventana.as_weak();
        let timer = Rc::downgrade(&self.espera_zumbido);
        self.espera_zumbido.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            let (Some(v), Some(timer)) = (v.upgrade(), timer.upgrade()) else { return };
            let quedan = (v.get_segundos_espera() - 1).max(0);
            v.set_segundos_espera(quedan);
            if quedan == 0 {
                timer.stop();
            }
        });
    }

    /// La ventana tiembla unos 500 ms (§8). Con `contenido`, se desplaza el contenido dentro de la
    /// ventana, que es lo que se hace en Wayland.
    fn temblar(&self, contenido: bool) {
        if self.temblor.running() {
            return;
        }
        let inicio = Instant::now();
        let origen = self.ventana.window().position();
        let v = self.ventana.as_weak();
        let timer = Rc::downgrade(&self.temblor);
        self.temblor.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            let (Some(v), Some(timer)) = (v.upgrade(), timer.upgrade()) else { return };
            let ms = inicio.elapsed().as_secs_f32() * 1000.0;
            if ms >= 500.0 {
                if contenido {
                    v.set_sacudida_x(0.0);
                } else {
                    v.window().set_position(origen);
                }
                timer.stop();
                return;
            }
            let fuerza = 1.0 - ms / 500.0;
            let dx = (ms / 18.0).sin() * 9.0 * fuerza;
            let dy = (ms / 23.0).cos() * 4.0 * fuerza;
            if contenido {
                v.set_sacudida_x(dx);
            } else {
                let escala = v.window().scale_factor();
                v.window().set_position(PhysicalPosition::new(
                    origen.x + (dx * escala) as i32,
                    origen.y + (dy * escala) as i32,
                ));
            }
        });
    }

    /// Pone las palabras dudosas del corrector (si el texto no ha cambiado mientras tanto).
    pub fn poner_dudosas(ventana: &VentanaConversacion, dudosas: Vec<corrector::Dudosa>) {
        let filas: Vec<Dudosa> = dudosas
            .into_iter()
            .map(|d| Dudosa {
                palabra: d.palabra.into(),
                sugerencias: ModelRc::new(VecModel::from(
                    d.sugerencias.into_iter().map(SharedString::from).collect::<Vec<_>>(),
                )),
            })
            .collect();
        ventana.set_dudosas(ModelRc::new(VecModel::from(filas)));
    }
}

fn lleva_cabecera(anterior: Option<&InfoFila>, actual: &InfoFila) -> bool {
    match anterior {
        None => true,
        Some(a) => a.sistema || a.autor != actual.autor || actual.fecha - a.fecha > NUEVA_CABECERA,
    }
}

/// "12:41" si es de hoy, "ayer 12:41" o "14/12 12:41".
fn hora(fecha: i64) -> String {
    let Some(t) = Local.timestamp_opt(fecha, 0).single() else { return String::new() };
    let hoy = Local::now().date_naive();
    let dia = t.date_naive();
    // TODO(i18n): formato de fecha según el idioma (§9).
    if dia == hoy {
        t.format("%H:%M").to_string()
    } else if hoy.pred_opt() == Some(dia) {
        t.format("ayer %H:%M").to_string()
    } else {
        t.format("%d/%m %H:%M").to_string()
    }
}

fn subtitulo(tipo: ChatKind) -> &'static str {
    match tipo {
        ChatKind::Direct => "",
        ChatKind::Group => "Grupo",
        ChatKind::Channel => "Canal",
        ChatKind::Bot => "Bot",
    }
}

/// Lo que se muestra de un contenido que aún no se dibuja (la multimedia llega en la fase 5).
fn descripcion(contenido: &MessageContent) -> String {
    let (icono, nombre) = match contenido {
        MessageContent::Photo { .. } => ("📷", "Foto"),
        MessageContent::Video { .. } => ("🎬", "Vídeo"),
        MessageContent::Voice { .. } => ("🎤", "Nota de voz"),
        MessageContent::Audio { .. } => ("🎵", "Audio"),
        MessageContent::Document { .. } => ("📄", "Documento"),
        MessageContent::Sticker { .. } => ("🏷️", "Sticker"),
        MessageContent::Unsupported { description } => return format!("Mensaje no compatible: {description}"),
        MessageContent::Text { text } => return text.text.clone(),
    };
    let pie = contenido.text();
    if pie.is_empty() { format!("{icono} {nombre}") } else { format!("{icono} {nombre}: {pie}") }
}

/// Iniciales para el avatar: la primera letra de las dos primeras palabras.
pub fn iniciales(nombre: &str) -> String {
    nombre
        .split_whitespace()
        .filter_map(|p| p.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Colores del avatar (fondo, tinta), siempre los mismos para el mismo nombre.
pub fn colores_avatar(nombre: &str) -> (Color, Color) {
    const PARES: &[(u32, u32)] = &[
        (0xc9b6f0, 0x3f2a78),
        (0xcfe2f7, 0x1a4a7a),
        (0xf7d9c4, 0x7a3d12),
        (0xc8ead2, 0x1f5c33),
        (0xf3c7d3, 0x7a2340),
        (0xf5e3a8, 0x6b5200),
    ];
    let (fondo, tinta) = PARES[nombre.bytes().map(usize::from).sum::<usize>() % PARES.len()];
    (Color::from_argb_encoded(0xff00_0000 | fondo), Color::from_argb_encoded(0xff00_0000 | tinta))
}

/// Aproximación: de 1 a 3 "caracteres visibles", todos fuera de ASCII y sin letras. La versión
/// real usará la segmentación en grafemas y los datos de emojis (§10).
fn es_solo_emojis(texto: &str) -> bool {
    let visibles: Vec<char> = texto
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(*c, '\u{FE0F}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}'))
        .collect();
    (1..=3).contains(&visibles.len()) && visibles.iter().all(|c| !c.is_ascii() && !c.is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iniciales_y_cabeceras() {
        assert_eq!(iniciales("Ana García"), "AG");
        assert_eq!(iniciales("Mamá"), "M");
        assert_eq!(iniciales("Equipo Backend de Zumby"), "EB");
        let fila = |autor: &str, fecha| InfoFila { id: String::new(), autor: autor.into(), fecha, sistema: false };
        assert!(lleva_cabecera(None, &fila("ana", 0)));
        assert!(!lleva_cabecera(Some(&fila("ana", 0)), &fila("ana", 60)));
        assert!(lleva_cabecera(Some(&fila("ana", 0)), &fila("yo", 60)));
        assert!(lleva_cabecera(Some(&fila("ana", 0)), &fila("ana", 3600)));
    }
}
