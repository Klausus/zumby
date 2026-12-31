//! Una ventana de conversación (modo clásico, §5): se crea al abrir el chat y se destruye al
//! cerrarlo.
//!
//! - Pide el historial al núcleo por páginas de [`PAGINA`] mensajes: la última al abrir y las
//!   anteriores al subir hasta arriba, sin mover lo que se está viendo.
//! - Los mensajes nuevos entran por abajo. Si el usuario estaba al final, la lista baja con ellos;
//!   si estaba leyendo más arriba, no se le mueve.
//! - Zumbidos: línea traducida, temblor y sonido (§8).
//! - Multimedia: cada foto, sticker o miniatura se descarga y se decodifica cuando su fila
//!   aparece en pantalla, en un hueco ya reservado (la lista no salta). Los stickers animados
//!   dan 3 vueltas y se paran; vuelven a animarse al pasar el ratón (§5).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, PhysicalPosition, SharedString, StyledText, Timer, TimerMode,
    VecModel,
};
use zumby_core::almacen::MensajeGuardado;
use zumby_core::protocolo::{
    ChatActivity, ChatInfo, ChatKind, ChatMessage, ChatSummary, Encryption, FormattedText, LinkPreview, MediaFile,
    MessageActions, MessageContent, MessageStatus, PresenceStatus, TypingEvent,
};
use zumby_core::zumbido::es_zumbido;

use crate::sonidos::Evento;

use crate::animacion;
use crate::enlaces;
use crate::markdown::a_markdown;
use crate::medios::{Decodificada, Peticion};
use crate::video::{self, ModoVideo, Video};
use crate::{
    App, Contacto, Dudosa, Encuesta, FotoAlbum, InfoParticipante, Mensaje, Previa, Reaccion, Recursos, TipoMensaje,
    VentanaConversacion, corrector,
};
use zumby_i18n::t;

/// Mensajes por página de historial.
const PAGINA: u32 = 50;
/// Si pasa más que esto entre dos mensajes del mismo autor, se repite la cabecera.
const NUEVA_CABECERA: i64 = 5 * 60;
/// «Está escribiendo…» dura unos segundos en los demás: se repite mientras se sigue escribiendo.
const REPETIR_TECLEO: Duration = Duration::from_secs(4);
/// Sin teclear este rato, se ha dejado de escribir.
const FIN_TECLEO: Duration = Duration::from_secs(5);
/// Espera desde la última tecla antes de pasar el corrector (§5).
const RETARDO_CORRECTOR: Duration = Duration::from_millis(400);
/// Tiempo mínimo entre dos zumbidos enviados (§8).
const ESPERA_ZUMBIDO: i32 = 10;
/// Si no llega el "ha dejado de escribir", el aviso se quita solo.
/// Participantes que caben en la columna de imágenes; el resto, en "Participantes".
const EN_COLUMNA: usize = 6;
/// Grupos de hasta este tamaño muestran a sus participantes; los más grandes, solo el total.
const MAX_LISTA: usize = 50;
const ESCRIBIENDO_MAXIMO: Duration = Duration::from_secs(6);

/// Colores de nombre de los participantes de un grupo (sacados de los mockups).
const COLORES_AUTOR: &[u32] = &[0x7a2358, 0xa42a25, 0x1f6f6a, 0x8a5200, 0x5a46b0, 0x2c7a2c];
const COLOR_PROPIO: u32 = 0x1d4f91;
/// Memoria máxima de las imágenes decodificadas de una ventana (§5: caché con límite). Al
/// pasarse se sueltan las más antiguas; si su fila vuelve a verse, se decodifican otra vez.
const LIMITE_IMAGENES: usize = 32 << 20;
/// Lo que se ensancha la ventana con el vídeo dentro (§5).
const ANCHO_PANEL_VIDEO: f32 = 560.0;
/// Vueltas de un sticker animado antes de pararse (§5).
const VUELTAS_STICKER: u32 = 3;

/// Vueltas de un sticker animado: 3, o sin fin si así está en Ajustes (§5).
fn vueltas_sticker() -> u32 {
    let siempre = crate::APP.with(|a| a.borrow().as_ref().is_some_and(|app| app.prefs().stickers_siempre));
    if siempre { u32::MAX } else { VUELTAS_STICKER }
}

/// Lo que hace falta de cada fila para decidir la cabecera de la siguiente y para su multimedia.
#[derive(Clone)]
struct InfoFila {
    id: String,
    autor: String,
    /// Cómo se llama el autor (para el visor de fotos).
    nombre: String,
    /// El pie de una foto (para el visor).
    pie: String,
    fecha: i64,
    /// Línea de sistema (zumbido): la fila siguiente lleva cabecera.
    sistema: bool,
    medio: Option<Medio>,
    /// La vista previa de un enlace: su dirección y su título.
    enlace: Option<(String, String)>,
    /// Álbum de la foto o el vídeo (`juntar_album`), sus medidas y el hueco que tendría suelta.
    album: Option<String>,
    medidas: (f32, f32),
    hueco: (f32, f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum TipoMedio {
    Foto,
    Sticker,
    /// GIF o animación MP4: se reproduce sola, como un sticker.
    Animacion,
    Video,
    Voz,
    Audio,
    Documento,
    /// La imagen de la vista previa de un enlace.
    Enlace,
}

impl Medio {
    /// Una nota de voz de la que no se sabe la duración.
    fn sin_medir(&self) -> bool {
        self.tipo == TipoMedio::Voz && self.segundos == 0
    }
}

/// Un fichero del servicio: su id y, si ya está en disco, la ruta.
#[derive(Clone, Debug)]
struct Fichero {
    id: String,
    ruta: Option<PathBuf>,
}

/// La multimedia de un mensaje.
#[derive(Clone, Debug)]
struct Medio {
    tipo: TipoMedio,
    /// Lo que se dibuja en el hueco (la foto, el sticker o la miniatura del vídeo).
    imagen: Option<Fichero>,
    /// Lo que se anima en el hueco (sticker WebP, GIF o animación MP4), `animacion.rs`.
    animacion: Option<Fichero>,
    /// El fichero entero: lo que se abre o se reproduce.
    fichero: Fichero,
    /// Lo que se escribe si no hay imagen (el emoji de un sticker).
    alternativo: String,
    /// Duración que dice el mensaje (notas de voz y audios), por si el fichero no la trae.
    segundos: u32,
}

/// Para qué se espera una descarga.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Para {
    Imagen,
    /// Abrir el fichero; en un vídeo, de esta forma (o la de los ajustes).
    Abrir(Option<ModoVideo>),
    Reproducir,
    /// Abrir con la aplicación del sistema, sea lo que sea.
    Sistema,
    /// Animarlo en su hueco.
    Animar,
    /// Calcular la duración y la onda de una nota de voz que ha llegado sin ellas.
    Medir,
}

impl Para {
    /// Se ha pedido solo, al verse el mensaje: no se dice «Descargando…».
    fn callado(&self) -> bool {
        matches!(self, Para::Imagen | Para::Animar | Para::Medir)
    }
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
    /// Quién está escribiendo (id, nombre, hasta cuándo se le cree sin otro aviso).
    escritores: RefCell<Vec<(String, String, Instant)>>,
    /// Lo que hace el último que avisó (los bots: «está enviando un vídeo»).
    actividad: Cell<ChatActivity>,
    /// Imagen que se ve de cada mensaje (por id), para no decodificarla otra vez.
    imagenes: RefCell<HashMap<String, Image>>,
    /// La duración y la onda de las notas de voz que han llegado sin ellas.
    notas: RefCell<HashMap<String, (u32, Vec<u8>)>>,
    /// Mensajes cuya imagen ya se ha pedido.
    pedidas: RefCell<HashSet<String>>,
    /// Descargas en espera: fichero → (mensaje, para qué).
    pendientes: RefCell<HashMap<String, Vec<(String, Para)>>>,
    /// Las que se están animando (al soltarlas, paran).
    animaciones: RefCell<HashMap<String, animacion::Reproduccion>>,
    /// Orden en que se decodificaron y lo que ocupa cada una (bytes), para el límite.
    memoria_imagenes: RefCell<std::collections::VecDeque<(String, usize)>>,
    /// El vídeo dentro del chat.
    video: Rc<video::Integrado>,
    /// Adjuntos preparados, nota de voz que se graba y envíos en marcha.
    pub envio: crate::enviar::Envio,
    /// Presencia del contacto (chats individuales).
    presencia: Cell<Option<PresenceStatus>>,
    /// Mensaje al que se está respondiendo (lo lleva el siguiente envío).
    respuesta: RefCell<Option<String>>,
    /// Mensaje propio que se está editando.
    edicion: RefCell<Option<Edicion>>,
    /// Se ha pedido al módulo qué se puede hacer con un mensaje, para editarlo o borrarlo.
    pendiente: RefCell<Option<(String, Accion)>>,
    /// Mensaje cuyo borrado se está confirmando.
    borrando: RefCell<Option<String>>,
    /// Mensaje al que se está eligiendo una reacción.
    reaccionando: RefCell<Option<String>>,
    /// Se está subiendo por el historial hasta un mensaje citado.
    salto: RefCell<Option<Salto>>,
    /// Se está preguntando al servicio por lo nuevo (`ponerse_al_dia`).
    sincronizando: Cell<bool>,
    fin_destacado: Timer,
    /// Se ha pedido lo que va detrás de este mensaje (viendo un trozo antiguo).
    siguiendo: RefCell<Option<String>>,
    pub busqueda: crate::busqueda::EnChat,
    /// Comandos y teclado del bot.
    /// Lo propio de los canales.
    pub canal: crate::canales::Canal,
    pub bot: crate::bots::Bot,
    pub compartir: crate::compartir::Compartir,
    pub formularios: crate::formularios::Formularios,
    /// Cuándo se avisó de que estás escribiendo (`None`: no se ha avisado, o ya se ha dejado).
    tecleando: Cell<Option<Instant>>,
    fin_tecleo: Timer,
}

/// Ir a un mensaje citado o encontrado que aún no está en la lista.
struct Salto {
    destino: String,
    /// El mensaje que lo cita (para rellenar su cita, si no se tenía el original). Vacío, viene de
    /// una búsqueda.
    origen: String,
    /// Páginas que se pueden cargar todavía antes de saltar directamente a ese trozo.
    paginas: u32,
    /// Ya se ha pedido al servicio.
    pedido: bool,
}

/// Lo que esté a menos de tantas páginas se alcanza subiendo; lo demás, saltando.
const PAGINAS_SALTO: u32 = 5;

struct Edicion {
    id: String,
    /// El texto (o pie) que tenía: si no cambia, no se manda nada.
    original: String,
    /// Lo que había en el cuadro antes de editar (vuelve al terminar).
    borrador: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Accion {
    Reenviar,
    Reaccionar,
    Editar,
    Eliminar,
}

impl Conversacion {
    /// Tiene un vídeo abierto dentro (WebKit en el proceso de Zumby).
    pub fn video_abierto(&self) -> bool {
        self.video.abierto()
    }

    /// Crea la ventana con la última página del historial (modo clásico).
    pub fn abrir(
        app: &Rc<App>,
        cuenta: &str,
        chat: &ChatSummary,
        posicion: usize,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaConversacion::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        ventana.set_imagenes_izquierda(app.prefs().imagenes == "izquierda");
        let desplazamiento = 30.0 * (posicion % 8) as f32;
        ventana.window().set_position(slint::LogicalPosition::new(420.0 + desplazamiento, 80.0 + desplazamiento));
        let c = Self::montar(app, ventana, cuenta, chat);
        // Si la cierra el sistema (⌘W…), lo mismo que con la ×.
        let debil = c.ventana.as_weak();
        c.ventana.window().on_close_requested(move || {
            if let Some(v) = debil.upgrade() {
                v.invoke_cerrar();
            }
            slint::CloseRequestResponse::HideWindow
        });
        crate::mostrar(&c.ventana)?;
        c.bajar_al_final();
        c.ventana.invoke_enfocar_entrada();
        Ok(c)
    }

    /// Pone el chat en una ventana que ya existe: la suya (modo clásico) o la del modo lite, donde
    /// se monta la conversación de la pestaña activa (§5). Todo lo de otro chat se borra antes.
    pub fn montar(app: &Rc<App>, ventana: VentanaConversacion, cuenta: &str, chat: &ChatSummary) -> Rc<Self> {
        ventana.set_hay_conversacion(true);
        ventana.set_barra_formato(app.prefs().barra_formato);
        ventana.set_participantes(ModelRc::default());
        ventana.set_en_columna(ModelRc::default());
        ventana.set_mas_participantes(SharedString::new());
        ventana.set_total_participantes(SharedString::new());
        ventana.set_escribiendo(SharedString::new());
        ventana.set_dudosas(ModelRc::default());
        ventana.set_segundos_espera(0);
        ventana.set_sacudida_x(0.0);
        ventana.set_borrador(SharedString::new());
        ventana.set_adjuntos(ModelRc::default());
        ventana.set_grabando(false);
        ventana.set_estado_envio(SharedString::new());
        ventana.set_error_envio(false);
        ventana.set_arrastrando(false);
        let nombre_propio = app.nucleo.nombre_propio(cuenta).unwrap_or_else(|| t!("Yo").into());
        let (fondo, tinta) = colores_avatar(&chat.title);
        ventana.set_titulo(crate::texto::titulo(&chat.title).into());
        ventana.set_solo_lectura(false);
        let sala = crate::lista::es_sala(chat);
        ventana.set_subtitulo(if sala { t!("Sala") } else { subtitulo(chat.kind) }.into());
        ventana.set_grupo(chat.kind == ChatKind::Group);
        ventana.set_bot(chat.kind == ChatKind::Bot);
        ventana.set_con_estados(crate::historias::marca_de(app, cuenta, &chat.id));
        ventana.set_con_encuestas(false);
        crate::busqueda::EnChat::limpiar(&ventana);
        ventana.set_lejos(false);
        Self::limpiar_bot(&ventana);
        Self::limpiar_canal(&ventana, chat);
        let (pie, cifrado) = pie(&crate::nombre_cuenta(cuenta), crate::cuentas::servicio(cuenta), chat.encryption);
        ventana.set_pie(pie.into());
        ventana.set_cifrado(cifrado);
        let (etiqueta, color) = crate::etiqueta_cuenta(cuenta);
        ventana.set_etiqueta(etiqueta.into());
        ventana.set_color_etiqueta(color);
        ventana.set_enviando_como(t!("Enviando como {nombre_propio} · {}", crate::nombre_cuenta(cuenta)).into());
        ventana.set_iniciales_contacto(iniciales(&chat.title).into());
        ventana.set_fondo_contacto(fondo);
        ventana.set_tinta_contacto(tinta);
        ventana.set_iniciales_propias(iniciales(&nombre_propio).into());
        ventana.set_foto_contacto(crate::fotos::clave(cuenta, chat.photo.as_deref()));
        ventana.set_foto_propia(app.foto_propia(cuenta));
        if let Ok(Some(borrador)) = app.nucleo.borrador(cuenta, &chat.id) {
            ventana.set_borrador(borrador.into());
        }

        let modelo = Rc::new(VecModel::default());
        ventana.set_mensajes(ModelRc::from(modelo.clone()));
        // La lista conserva la posición del chat anterior (modo lite): arriba, como recién abierta,
        // para que bajar al final calcule las alturas igual que en una ventana nueva.
        ventana.invoke_poner_desplazamiento(0.0);
        let c = Rc::new(Self {
            cuenta: cuenta.into(),
            chat: chat.id.clone(),
            ventana,
            titulo: zumby_i18n::traducir(&chat.title),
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
            escritores: RefCell::default(),
            actividad: Cell::default(),
            imagenes: RefCell::default(),
            notas: RefCell::default(),
            pedidas: RefCell::default(),
            pendientes: RefCell::default(),
            animaciones: RefCell::default(),
            memoria_imagenes: RefCell::default(),
            video: Rc::default(),
            envio: Default::default(),
            presencia: Cell::new(None),
            respuesta: RefCell::new(None),
            edicion: RefCell::new(None),
            pendiente: RefCell::new(None),
            borrando: RefCell::new(None),
            reaccionando: RefCell::new(None),
            salto: RefCell::new(None),
            sincronizando: Cell::new(true),
            bot: Default::default(),
            compartir: Default::default(),
            formularios: Default::default(),
            tecleando: Cell::default(),
            fin_tecleo: Timer::default(),
            canal: Default::default(),
            fin_destacado: Timer::default(),
            siguiendo: RefCell::default(),
            busqueda: Default::default(),
        });
        c.poner_permisos(chat);
        c.poner_presencia(app.presencias.borrow().get(&(cuenta.to_string(), chat.id.clone())).copied());

        let t = Instant::now();
        match app.nucleo.historial(cuenta, &chat.id, None, PAGINA) {
            Ok(pagina) => {
                // Puede haber más en el servicio aunque la base tenga pocos (chat sin sincronizar).
                c.ventana.set_hay_anteriores(true);
                c.anadir_al_principio(app, &pagina);
                // Vacío, lo trae `ponerse_al_dia`; corto (o cortado por un hueco), lo de antes.
                if !pagina.is_empty() && pagina.len() < PAGINA as usize {
                    c.pedir_al_modulo(app);
                }
            }
            Err(e) => eprintln!("[zumby] no se pudo leer el historial: {e}"),
        }
        // Sin el nombre del chat: el registro se puede enviar a otra persona.
        eprintln!("[zumby] {cuenta}: conversación abierta en {:.1?}", t.elapsed());

        c.conectar(app);
        app.nucleo.chat_abierto(cuenta, &chat.id, true);
        // Participantes del grupo, la bio del contacto, los comandos del bot o los seguidores del
        // canal.
        app.nucleo.pedir_info(cuenta, &chat.id);
        app.nucleo.marcar_leido(cuenta, &chat.id);
        // Lo que llegó con la app cerrada (los chats más recientes ya lo tienen al sincronizar).
        app.nucleo.ponerse_al_dia(cuenta, &chat.id);
        c
    }

    /// El chat se ha puesto al día con `nuevos` mensajes que llegaron con la app cerrada (al
    /// final o en medio): se vuelve a leer la última página y se baja al final. Pasa justo
    /// después de abrir la conversación.
    pub fn al_dia(&self, app: &App, nuevos: usize) {
        self.sincronizando.set(false);
        if nuevos == 0 {
            return self.seguir_salto(app);
        }
        self.leer_de_nuevo(app);
        self.seguir_salto(app);
    }

    /// Se quita de la ventana (otra pestaña del modo lite): guarda el borrador y cierra el vídeo.
    pub fn desmontar(&self, app: &App) {
        self.envio.soltar(self);
        self.cancelar_respuesta();
        self.cerrar_borrado();
        self.cerrar_reacciones();
        self.cerrar_compartir();
        self.cerrar_formulario();
        self.dejar_de_escribir(app);
        self.guardar_borrador(app);
        self.cerrar_video();
        self.escribiendo.stop();
        app.nucleo.chat_abierto(&self.cuenta, &self.chat, false);
        self.animaciones.borrow_mut().clear();
    }

    /// Distancia desde el final de la lista hasta lo que se ve (para volver al mismo sitio).
    pub fn desde_abajo(&self) -> f32 {
        let v = &self.ventana;
        // De un trozo antiguo se vuelve a lo último.
        if v.get_lejos() {
            return 0.0;
        }
        (v.get_desplazamiento() - (v.get_alto_visible() - v.get_alto_contenido())).max(0.0)
    }

    /// Vuelve a una posición guardada con `desde_abajo`: carga páginas anteriores hasta tener
    /// bastante contenido y se coloca (varias veces, como `bajar_al_final`, porque la lista va
    /// ajustando las alturas estimadas).
    pub fn ir_desde_abajo(&self, app: &App, distancia: f32) {
        if distancia < 30.0 {
            self.bajar_al_final();
            return;
        }
        // Como mucho unas cuantas páginas: más arriba no vale la pena.
        for _ in 0..6 {
            let alto = self.ventana.get_alto_contenido();
            if alto >= distancia + self.ventana.get_alto_visible() * 2.0 || self.leer_anteriores(app) == 0 {
                break;
            }
        }
        for retraso in [0u64, 30, 120] {
            let v = self.ventana.as_weak();
            Timer::single_shot(Duration::from_millis(retraso), move || {
                if let Some(v) = v.upgrade() {
                    v.invoke_poner_desde_abajo(distancia);
                }
            });
        }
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
            move || con(&|c, _| crate::arrastrar(c.ventana.window()))
        });
        v.on_maximizar({
            let con = con.clone();
            move || con(&|c, _| crate::alternar_maximizada(c.ventana.window()))
        });
        v.on_minimizar({
            let con = con.clone();
            move || con(&|c, _| c.ventana.window().set_minimized(true))
        });
        v.on_cerrar({
            let con = con.clone();
            move || con(&|c, app| app.cerrar_conversacion(&c.cuenta, &c.chat))
        });
        self.conectar_bot({
            let con = con.clone();
            move |f: &dyn Fn(&Self, &Rc<App>)| con(&|c, app| f(c, app))
        });
        self.conectar_canal({
            let con = con.clone();
            move |f: &dyn Fn(&Self, &Rc<App>)| con(&|c, app| f(c, app))
        });
        v.on_necesita_medio({
            let con = con.clone();
            move |id| con(&|c, app| c.necesita_medio(app, &id))
        });
        v.on_abrir_medio({
            let con = con.clone();
            move |id| con(&|c, app| c.abrir_medio(app, &id))
        });
        v.on_reproducir({
            let con = con.clone();
            move |id| con(&|c, app| c.reproducir(app, &id))
        });
        v.global::<Recursos>().set_vlc_disponible(video::vlc().is_some());
        v.on_abrir_como({
            let con = con.clone();
            move |id, modo| {
                con(&|c, app| {
                    if modo == "sistema" {
                        c.abrir_con_sistema(app, &id);
                    } else {
                        c.abrir_medio_como(app, &id, ModoVideo::desde(&modo));
                    }
                })
            }
        });
        v.on_cerrar_video({
            let con = con.clone();
            move || con(&|c, _| c.cerrar_video())
        });
        // Sacar el vídeo del chat: se pregunta por qué segundo va y se sigue desde ahí.
        v.on_sacar_video({
            let con = con.clone();
            move |modo| {
                con(&|c, _| {
                    let v = c.ventana.as_weak();
                    let modo = modo.clone();
                    c.video.tiempo(move |segundo| {
                        let modo = modo.clone();
                        let _ = v.upgrade_in_event_loop(move |v| v.invoke_continuar_fuera(modo, segundo as f32));
                    });
                })
            }
        });
        v.on_continuar_fuera({
            let con = con.clone();
            move |modo, segundo| {
                con(&|c, _| {
                    let Some(video) = c.video.video() else { return };
                    c.cerrar_video();
                    let segundo = f64::from(segundo);
                    if modo == "vlc"
                        && let Err(e) = video::abrir_vlc(&video, segundo)
                    {
                        eprintln!("[zumby] no se pudo abrir con VLC ({e}); se abre en ventana aparte");
                    } else if modo == "vlc" {
                        return;
                    }
                    video::abrir_ventana(&video, segundo);
                })
            }
        });
        v.on_sticker_encima({
            let con = con.clone();
            move |id| con(&|c, _| c.animar(&id))
        });
        v.on_cargar_posteriores({
            let con = con.clone();
            move || con(&|c, app| c.cargar_posteriores(app))
        });
        v.on_volver_al_final({
            let con = con.clone();
            move || con(&|c, app| c.volver_al_final(app))
        });
        crate::busqueda::EnChat::conectar(self, app);
        v.on_cargar_anteriores({
            let con = con.clone();
            move || con(&|c, app| c.cargar_anteriores(app))
        });
        v.on_enviar({
            let con = con.clone();
            move |texto| {
                let texto = texto.trim().to_string();
                con(&|c, app| {
                    if c.solo_lectura() {
                        return;
                    }
                    if c.edicion.borrow().is_some() {
                        c.guardar_edicion(app, &texto);
                        return;
                    }
                    // Con adjuntos, el texto va como pie del primero.
                    if c.envio.hay_adjuntos() {
                        c.envio.enviar(c, app, &texto);
                        c.ventana.set_borrador(SharedString::new());
                        c.ventana.set_dudosas(ModelRc::default());
                        return;
                    }
                    if texto.is_empty() {
                        return;
                    }
                    let respuesta = c.tomar_respuesta();
                    app.nucleo.enviar_texto(&c.cuenta, &c.chat, crate::emoticonos::enviar(&texto), respuesta);
                    c.ventana.set_borrador(SharedString::new());
                    c.ventana.set_dudosas(ModelRc::default());
                })
            }
        });
        v.on_accion_mensaje({
            let con = con.clone();
            move |id, accion| {
                con(&|c, app| match accion.as_str() {
                    "citado" => c.ir_a_citado(app, &id),
                    "responder" => c.responder(app, &id),
                    "reaccionar" => c.pedir_acciones(app, &id, Accion::Reaccionar),
                    "comentarios" => app.nucleo.abrir_comentarios(&c.cuenta, &c.chat, &id),
                    "editar" => c.pedir_acciones(app, &id, Accion::Editar),
                    "eliminar" => c.pedir_acciones(app, &id, Accion::Eliminar),
                    "reenviar" => c.pedir_acciones(app, &id, Accion::Reenviar),
                    "cerrar-encuesta" => app.nucleo.cerrar_encuesta(&c.cuenta, &c.chat, &id),
                    "copiar" => {
                        if let Ok(Some(g)) = app.nucleo.mensaje(&c.cuenta, &c.chat, &id) {
                            c.ventana.invoke_copiar_texto(g.mensaje.content.text().into());
                        }
                    }
                    // Ya está en el portapapeles, pero con las marcas de los emoticonos propios.
                    "copiar-seleccion" => {
                        let copiado = c.ventana.invoke_leer_copiado();
                        let limpio = crate::emoticonos::deshacer(&copiado);
                        if limpio != copiado.as_str() {
                            c.ventana.invoke_copiar_texto(limpio.into());
                        }
                    }
                    otra => {
                        // Una encuesta y un contacto: «votar:2», «quitar:2», «dato:+34…».
                        let (que, con) = otra.split_once(':').unwrap_or_default();
                        match (que, con.parse()) {
                            ("votar" | "quitar", Ok(opcion)) => {
                                app.nucleo.votar(&c.cuenta, &c.chat, &id, opcion, que == "votar");
                            }
                            ("dato", _) => {
                                c.ventana.invoke_copiar_texto(con.into());
                                c.envio.avisar_un_rato(c, t!("Copiado: {con}"), Duration::from_secs(4));
                            }
                            _ => {}
                        }
                    }
                })
            }
        });
        v.on_formato({
            let con = con.clone();
            move |tipo, ancla, cursor| {
                con(&|c, _| {
                    let v = &c.ventana;
                    let limite = |i: i32| usize::try_from(i).unwrap_or(0);
                    let (texto, desde, hasta) =
                        crate::formato::aplicar(&v.get_borrador(), limite(ancla), limite(cursor), &tipo);
                    v.set_borrador(texto.as_str().into());
                    v.invoke_seleccionar_entrada(desde as i32, hasta as i32);
                    v.invoke_texto_cambiado(texto.into());
                })
            }
        });
        self.conectar_emojis();
        self.conectar_compartir(app);
        self.conectar_formularios(app);
        v.on_mostrar_barra_formato({
            let con = con.clone();
            move |ver| con(&|_, app| app.marcar_ajuste("barra_formato", ver))
        });
        v.on_reaccion({
            let con = con.clone();
            move |id, emoji, poner| con(&|c, app| app.nucleo.reaccionar(&c.cuenta, &c.chat, &id, &emoji, poner))
        });
        v.on_elegir_reaccion({
            let con = con.clone();
            move |emoji, poner| {
                con(&|c, app| {
                    if let Some(id) = c.reaccionando.borrow_mut().take() {
                        app.nucleo.reaccionar(&c.cuenta, &c.chat, &id, &emoji, poner);
                    }
                    c.ventana.set_reaccionando(false);
                })
            }
        });
        v.on_cerrar_reacciones({
            let con = con.clone();
            move || con(&|c, _| c.cerrar_reacciones())
        });
        v.on_borrar({
            let con = con.clone();
            move |para_todos| con(&|c, app| c.borrar(app, para_todos))
        });
        v.on_cerrar_borrado({
            let con = con.clone();
            move || con(&|c, _| c.cerrar_borrado())
        });
        v.on_cancelar_respuesta({
            let con = con.clone();
            move || con(&|c, _| c.cancelar_respuesta())
        });
        v.on_adjuntar({
            let con = con.clone();
            move || {
                con(&|c, app| {
                    if !c.solo_lectura() {
                        c.envio.elegir(c, app);
                    }
                })
            }
        });
        v.on_quitar_adjunto({
            let con = con.clone();
            move |i| con(&|c, _| c.envio.quitar(c, i.max(0) as usize))
        });
        v.on_grabar({
            let con = con.clone();
            move || {
                con(&|c, _| {
                    if !c.solo_lectura() {
                        c.envio.grabar(c);
                    }
                })
            }
        });
        v.on_cancelar_grabacion({
            let con = con.clone();
            move || con(&|c, _| c.envio.cancelar(c))
        });
        v.on_terminar_grabacion({
            let con = con.clone();
            move || con(&|c, app| c.envio.terminar_grabacion(c, app))
        });
        v.on_zumbido({
            let con = con.clone();
            move || {
                con(&|c, app| {
                    if c.solo_lectura() {
                        return;
                    }
                    app.nucleo.enviar_texto(&c.cuenta, &c.chat, FormattedText::plain("📳"), None);
                    // Tu propia ventana también tiembla (§8).
                    app.sonar(Evento::Zumbido);
                    temblar(&c.ventana, &c.temblor, app.temblor_contenido);
                    c.cuenta_atras(ESPERA_ZUMBIDO);
                })
            }
        });

        // Corrector ortográfico: se lanza RETARDO_CORRECTOR después de la última tecla.
        v.on_texto_cambiado({
            let con = con.clone();
            move |_| {
                con(&|c, app| {
                    c.he_tecleado(app);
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
                // Al cambiar el tamaño, el visor de vídeo se recoloca sobre su hueco cuando Slint
                // ya ha recalculado la disposición.
                if matches!(evento, winit::event::WindowEvent::Resized(_)) {
                    con(&|c, _| {
                        if c.video.abierto() {
                            let (v, video) = (c.ventana.as_weak(), c.video.clone());
                            Timer::single_shot(Duration::ZERO, move || {
                                if let Some(v) = v.upgrade() {
                                    video.colocar(hueco_video(&v));
                                }
                            });
                        }
                    });
                }
                if crate::perfil::anotar(evento) {
                    con(&|_, app| crate::perfil::poner_en_linea(app));
                }
                // Arrastrar ficheros a la ventana los adjunta.
                match evento {
                    winit::event::WindowEvent::HoveredFile(_) => con(&|c, _| c.ventana.set_arrastrando(true)),
                    winit::event::WindowEvent::HoveredFileCancelled => con(&|c, _| c.ventana.set_arrastrando(false)),
                    winit::event::WindowEvent::DroppedFile(ruta) => con(&|c, app| {
                        c.ventana.set_arrastrando(false);
                        if !c.solo_lectura() {
                            c.envio.anadir(c, app, ruta);
                        }
                    }),
                    _ => {}
                }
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
            let (fila, _) = self.fila(app, &guardado, anterior.as_ref());
            self.modelo.set_row_data(i, fila);
            self.juntar_el_de(i);
            if en_directo && !mensaje.outgoing && es_zumbido(mensaje.content.text()) {
                self.zumbido_recibido(app);
            }
            return;
        }
        // Viendo un trozo antiguo, lo nuevo no va detrás: ya se verá al volver a lo último.
        if self.ventana.get_lejos() {
            if mensaje.outgoing {
                self.volver_al_final(app);
            } else {
                self.ventana.set_nuevos_abajo(self.ventana.get_nuevos_abajo() + 1);
            }
            return;
        }
        let al_final = self.ventana.invoke_esta_al_final();
        let guardado = MensajeGuardado { mensaje: mensaje.clone(), borrado: false };
        let mismo_album = self.anadir_al_final(app, &guardado);
        // También si se acaba de pulsar un botón de un bot (aunque se hubiera subido a leerlo). Si
        // no, no se mueve lo que se está leyendo: sale «↓ 1 mensaje nuevo».
        if al_final || mensaje.outgoing || self.ventana.get_seguir() {
            self.bajar_al_final();
        } else if !mismo_album {
            self.ventana.set_nuevos_abajo(self.ventana.get_nuevos_abajo() + 1);
        }
        if !mensaje.outgoing {
            self.deja_de_escribir(&mensaje.sender_id);
            if self.enfocada.get() {
                app.nucleo.marcar_leido(&self.cuenta, &self.chat);
            }
        }
        if en_directo && !mensaje.outgoing && es_zumbido(mensaje.content.text()) {
            self.zumbido_recibido(app);
        }
    }

    /// Mete una fila al final. `true` si es otra foto del último álbum (no cuenta como un mensaje
    /// nuevo más).
    fn anadir_al_final(&self, app: &App, guardado: &MensajeGuardado) -> bool {
        let anterior = self.filas.borrow().last().cloned();
        let (fila, info) = self.fila(app, guardado, anterior.as_ref());
        let mismo_album = info.album.is_some() && anterior.as_ref().is_some_and(|a| a.album == info.album);
        self.filas.borrow_mut().push(info);
        self.modelo.push(fila);
        self.juntar_el_de(self.modelo.row_count() - 1);
        mismo_album
    }

    /// Terminó un envío de multimedia (bien, o con `error`).
    pub fn envio_terminado(&self, error: Option<&str>) {
        self.envio.terminado(self, error);
    }

    /// Zumbido recibido en directo: suena, la ventana se pone delante (sin quitar el foco a lo que
    /// estés haciendo) y tiembla, si se aceptan de este chat. En grupos, solo la línea salvo que
    /// en Ajustes se pida temblar también (§8).
    pub fn zumbido_recibido(&self, app: &App) {
        if tiembla(app, &self.cuenta, &self.chat, self.tipo) {
            sacudir(app, &self.ventana, &self.temblor);
        }
    }

    /// Recarga un mensaje editado o borrado desde la base.
    /// Si ya no está en la base (borrado solo para ti), se quita de la lista.
    pub fn recargar(&self, app: &App, id: &str) {
        let Some(i) = self.filas.borrow().iter().position(|f| f.id == id) else { return };
        let Ok(guardado) = app.nucleo.mensaje(&self.cuenta, &self.chat, id) else { return };
        let anterior = i.checked_sub(1).and_then(|j| self.filas.borrow().get(j).cloned());
        // El álbum en el que estaba (puede dejar de estarlo).
        let album = self.filas.borrow().get(i).and_then(|f| f.album.clone());
        let Some(guardado) = guardado else {
            self.modelo.remove(i);
            self.filas.borrow_mut().remove(i);
            // La que viene detrás puede necesitar ahora la cabecera o el separador de día.
            let siguiente = self.filas.borrow().get(i).map(|f| f.id.clone());
            if let Some(Ok(Some(g))) = siguiente.map(|s| app.nucleo.mensaje(&self.cuenta, &self.chat, &s)) {
                let (fila, info) = self.fila(app, &g, anterior.as_ref());
                self.modelo.set_row_data(i, fila);
                self.filas.borrow_mut()[i] = info;
                self.juntar_el_de(i);
            }
            if let Some(a) = album {
                self.juntar_album(&a);
            }
            return;
        };
        // Una vista previa nueva (llega después de enviar el enlace) o con otra imagen: la fila ya
        // está creada, así que la imagen se pide aquí.
        let imagen_de = |f: &InfoFila| {
            f.medio
                .as_ref()
                .filter(|m| m.tipo == TipoMedio::Enlace)
                .and_then(|m| m.imagen.as_ref())
                .map(|i| i.id.clone())
        };
        let (mut fila, info) = self.fila(app, &guardado, anterior.as_ref());
        let nueva = imagen_de(&info);
        let cambia = nueva.is_some() && nueva != self.filas.borrow().get(i).and_then(imagen_de);
        if cambia {
            self.imagenes.borrow_mut().remove(id);
            self.pedidas.borrow_mut().remove(id);
            self.memoria_imagenes.borrow_mut().retain(|(i, _)| i != id);
            fila.imagen = Image::default();
            fila.hay_imagen = false;
            fila.necesita_medio = true;
        }
        self.modelo.set_row_data(i, fila);
        self.filas.borrow_mut()[i] = info;
        if let Some(a) = album {
            self.juntar_album(&a);
        }
        self.juntar_el_de(i);
        if cambia {
            self.necesita_medio(app, id);
        }
    }

    /// La ventana está activa (no hace falta avisar de sus mensajes).
    pub fn enfocada(&self) -> bool {
        self.enfocada.get()
    }

    pub fn escribiendo(self: &Rc<Self>, evento: &TypingEvent) {
        let mut escritores = self.escritores.borrow_mut();
        escritores.retain(|(id, ..)| *id != evento.sender_id);
        if evento.typing {
            let nombre = evento.sender_name.clone().unwrap_or_else(|| self.titulo.clone());
            let nombre = crate::texto::una_linea(&nombre);
            self.actividad.set(evento.activity);
            escritores.push((evento.sender_id.clone(), nombre, Instant::now() + ESCRIBIENDO_MAXIMO));
        }
        drop(escritores);
        self.pintar_escritores();
        // Quien no vuelve a avisar en un rato deja de salir.
        if !self.escribiendo.running() {
            let debil = Rc::downgrade(self);
            self.escribiendo.start(TimerMode::Repeated, Duration::from_secs(1), move || {
                if let Some(c) = debil.upgrade() {
                    let ahora = Instant::now();
                    c.escritores.borrow_mut().retain(|(.., hasta)| *hasta > ahora);
                    c.pintar_escritores();
                }
            });
        }
    }

    /// Ha llegado un mensaje de `autor`: ya no está escribiendo.
    fn deja_de_escribir(&self, autor: &str) {
        self.escritores.borrow_mut().retain(|(id, ..)| id != autor);
        self.pintar_escritores();
    }

    fn pintar_escritores(&self) {
        let escritores = self.escritores.borrow();
        let nombres: Vec<&str> = escritores.iter().map(|(_, n, _)| n.as_str()).collect();
        self.ventana.set_escribiendo(texto_escribiendo(&nombres, self.actividad.get()).into());
        if escritores.is_empty() {
            self.escribiendo.stop();
        }
    }

    /// En un chat de solo lectura no se puede escribir, enviar zumbidos ni adjuntar.
    /// «Responder» en un mensaje: encima del cuadro de escribir sale a quién y lo siguiente que
    /// se envíe (texto, el primer adjunto o una nota de voz) va como respuesta.
    fn responder(&self, app: &App, id: &str) {
        if self.solo_lectura() {
            return;
        }
        self.cancelar_edicion();
        let (autor, texto, _) = self.cita(app, id);
        let v = &self.ventana;
        v.set_respuesta_autor(if autor.is_empty() { t!("un mensaje").into() } else { autor.into() });
        v.set_respuesta_texto(texto.into());
        v.set_respondiendo(true);
        *self.respuesta.borrow_mut() = Some(id.to_string());
        v.invoke_enfocar_entrada();
    }

    /// × o Esc encima del cuadro: deja de responder o de editar.
    pub fn cancelar_respuesta(&self) {
        self.respuesta.borrow_mut().take();
        self.ventana.set_respondiendo(false);
        self.cancelar_edicion();
    }

    /// «Editar» o «Eliminar…»: antes se pregunta al servicio si se puede (y si se puede borrar
    /// para todos). Sigue en `acciones_recibidas`.
    fn pedir_acciones(&self, app: &App, id: &str, accion: Accion) {
        if accion == Accion::Editar && self.solo_lectura() {
            return;
        }
        *self.pendiente.borrow_mut() = Some((id.to_string(), accion));
        app.nucleo.acciones(&self.cuenta, &self.chat, id);
    }

    /// Ha contestado el módulo (`Aviso::Acciones`). Si no lo sabe decir, lo de siempre: los
    /// propios se editan y se borran para todos; cualquiera, solo para ti.
    pub fn acciones_recibidas(&self, app: &App, id: &str, acciones: Result<MessageActions, String>) {
        let Some((pedido, accion)) = self.pendiente.borrow_mut().take_if(|(p, _)| p == id) else { return };
        let acciones = acciones.unwrap_or_else(|e| {
            eprintln!("[zumby] qué se puede hacer con el mensaje {pedido}: {e}");
            let propio =
                app.nucleo.mensaje(&self.cuenta, &self.chat, id).ok().flatten().is_some_and(|g| g.mensaje.outgoing);
            MessageActions {
                can_edit: propio,
                can_delete_for_me: true,
                can_delete_for_all: propio,
                can_forward: true,
                reactions: Vec::new(),
            }
        });
        match accion {
            Accion::Reaccionar => {
                // Las que ya has puesto, marcadas (y delante, si el servicio no las da).
                let puestas: Vec<String> = app
                    .nucleo
                    .mensaje(&self.cuenta, &self.chat, id)
                    .ok()
                    .flatten()
                    .map(|g| g.mensaje.reactions.into_iter().filter(|r| r.chosen).map(|r| r.emoji).collect())
                    .unwrap_or_default();
                let mut emojis: Vec<String> =
                    puestas.iter().filter(|e| !acciones.reactions.contains(e)).cloned().collect();
                emojis.extend(acciones.reactions.iter().cloned());
                let posibles: Vec<Reaccion> = emojis
                    .into_iter()
                    .map(|e| Reaccion {
                        ver: crate::texto::emoji(&e).into(),
                        mia: puestas.contains(&e),
                        cuenta: SharedString::new(),
                        emoji: e.into(),
                    })
                    .collect();
                self.ventana.set_reacciones_posibles(ModelRc::new(VecModel::from(posibles)));
                self.ventana.set_reaccionando(true);
                *self.reaccionando.borrow_mut() = Some(id.to_string());
            }
            Accion::Reenviar if acciones.can_forward => self.empezar_reenvio(app, id),
            Accion::Reenviar => {
                self.envio.avisar(self, t!("No se puede reenviar: el chat no lo permite.").into(), true);
            }
            Accion::Editar if acciones.can_edit => self.empezar_edicion(app, id),
            Accion::Editar => self.envio.avisar(self, t!("Este mensaje ya no se puede editar.").into(), true),
            Accion::Eliminar => {
                let (_, mut texto, _) = self.cita(app, id);
                let juntos = self.juntos(id).len();
                if juntos > 1 {
                    texto = t!("Las {juntos} fotos y vídeos: {texto}");
                }
                let nota = match (acciones.can_delete_for_me, acciones.can_delete_for_all) {
                    (true, true) => {
                        t!(
                            "«Solo para mí» lo quita de tu cuenta (también del móvil); «Para todos» lo borra también a los demás."
                        )
                    }
                    (false, true) => t!("Se borrará para todos los del chat."),
                    (true, false) => t!("Se quitará de tu cuenta (también del móvil); los demás lo seguirán viendo."),
                    (false, false) => {
                        t!(
                            "El servicio no deja borrarlo (en los grupos grandes y los canales, solo los administradores)."
                        )
                    }
                };
                let v = &self.ventana;
                v.set_borrado_texto(texto.into());
                v.set_borrado_nota(nota.into());
                v.set_borrado_mi(acciones.can_delete_for_me);
                v.set_borrado_todos(acciones.can_delete_for_all);
                v.set_borrando(true);
                *self.borrando.borrow_mut() = Some(id.to_string());
            }
        }
    }

    fn borrar(&self, app: &App, para_todos: bool) {
        if let Some(id) = self.borrando.borrow_mut().take() {
            app.nucleo.borrar(&self.cuenta, &self.chat, self.juntos(&id), para_todos);
        }
        self.ventana.set_borrando(false);
    }

    pub fn cerrar_reacciones(&self) {
        self.reaccionando.borrow_mut().take();
        self.ventana.set_reaccionando(false);
    }

    pub fn cerrar_borrado(&self) {
        self.borrando.borrow_mut().take();
        self.ventana.set_borrando(false);
    }

    /// Pone el texto del mensaje en el cuadro para cambiarlo; «Enviar» pasa a «Guardar».
    fn empezar_edicion(&self, app: &App, id: &str) {
        let Ok(Some(g)) = app.nucleo.mensaje(&self.cuenta, &self.chat, id) else { return };
        self.respuesta.borrow_mut().take();
        self.ventana.set_respondiendo(false);
        self.cancelar_edicion();
        let v = &self.ventana;
        // El texto con sus marcas (`*negrita*`…). Hay formatos que no se pueden escribir así
        // (media palabra en negrita): se avisa.
        let (original, igual) = g.mensaje.content.formatted().map(crate::formato::escribir).unwrap_or_default();
        let borrador = v.get_borrador().to_string();
        v.set_edicion_aviso(if igual { SharedString::new() } else { t!(" (puede cambiar el formato)").into() });
        let (_, texto, _) = self.cita(app, id);
        v.set_respuesta_texto(texto.into());
        v.set_borrador(original.as_str().into());
        v.set_dudosas(ModelRc::default());
        v.set_editando(true);
        *self.edicion.borrow_mut() = Some(Edicion { id: id.to_string(), original, borrador });
        v.invoke_enfocar_entrada();
    }

    /// Deja de editar: el cuadro vuelve a tener lo que había antes.
    fn cancelar_edicion(&self) {
        let Some(e) = self.edicion.borrow_mut().take() else { return };
        self.ventana.set_editando(false);
        self.ventana.set_borrador(e.borrador.into());
        self.ventana.set_dudosas(ModelRc::default());
    }

    /// «Guardar»: manda el texto nuevo si ha cambiado (un mensaje de texto no se queda vacío).
    fn guardar_edicion(&self, app: &App, texto: &str) {
        let Some((id, original)) = self.edicion.borrow().as_ref().map(|e| (e.id.clone(), e.original.clone())) else {
            return;
        };
        let es_texto = self.filas.borrow().iter().find(|f| f.id == id).is_some_and(|f| f.medio.is_none());
        if texto.is_empty() && es_texto {
            return;
        }
        if texto != original.trim() {
            app.nucleo.editar(&self.cuenta, &self.chat, &id, crate::emoticonos::enviar(texto));
        }
        self.cancelar_edicion();
    }

    /// Vuelve a crear todas las filas (ha cambiado cómo se muestran los emoticonos).
    pub fn recargar_todo(&self, app: &App) {
        let ids: Vec<String> = self.filas.borrow().iter().map(|f| f.id.clone()).collect();
        for id in ids {
            self.recargar(app, &id);
        }
    }

    /// Mensajes borrados solo para ti: fuera de la lista.
    pub fn quitar(&self, app: &App, ids: &[String]) {
        for id in ids {
            self.recargar(app, id);
        }
        self.comprobar_final();
    }

    /// El mensaje al que va a responder lo siguiente que se envíe (y deja de responder).
    pub fn tomar_respuesta(&self) -> Option<String> {
        let id = self.respuesta.borrow_mut().take();
        self.ventana.set_respondiendo(false);
        // Lo siguiente es enviar: el mensaje ya dice que has dejado de escribir.
        self.tecleando.set(None);
        self.fin_tecleo.stop();
        id
    }

    pub fn a_quien_responde(&self) -> Option<String> {
        self.respuesta.borrow().clone()
    }

    /// Ha cambiado el cuadro: los demás ven que estás escribiendo, si no se ha quitado en Ajustes.
    fn he_tecleado(self: &Rc<Self>, app: &Rc<App>) {
        let vacio = self.ventana.get_borrador().trim().is_empty();
        if vacio || self.edicion.borrow().is_some() || self.solo_lectura() || !app.prefs().avisar_escribiendo {
            return self.dejar_de_escribir(app);
        }
        if self.tecleando.get().is_none_or(|t| t.elapsed() > REPETIR_TECLEO) {
            self.tecleando.set(Some(Instant::now()));
            app.nucleo.escribiendo(&self.cuenta, &self.chat, true);
        }
        let (c, a) = (Rc::downgrade(self), Rc::downgrade(app));
        self.fin_tecleo.start(TimerMode::SingleShot, FIN_TECLEO, move || {
            if let (Some(c), Some(app)) = (c.upgrade(), a.upgrade()) {
                c.dejar_de_escribir(&app);
            }
        });
    }

    fn dejar_de_escribir(&self, app: &App) {
        self.fin_tecleo.stop();
        if self.tecleando.take().is_some() {
            app.nucleo.escribiendo(&self.cuenta, &self.chat, false);
        }
    }

    /// Quién escribió el mensaje `id`, un trozo en una línea y su color, para citarlo. Si no está
    /// guardado (es más antiguo que lo que se ha bajado), sin autor.
    pub fn cita(&self, app: &App, id: &str) -> (String, String, u32) {
        let Ok(Some(g)) = app.nucleo.mensaje(&self.cuenta, &self.chat, id) else {
            return (String::new(), t!("Mensaje anterior").into(), COLORES_AUTOR[0]);
        };
        let m = &g.mensaje;
        let autor = if m.outgoing {
            t!("Tú").to_string()
        } else {
            crate::texto::una_linea(&m.sender_name.as_deref().map_or_else(|| self.titulo.clone(), zumby_i18n::traducir))
        };
        let texto = if g.borrado {
            t!("Se eliminó este mensaje.").to_string()
        } else if matches!(m.content, MessageContent::Text { .. }) && es_zumbido(m.content.text()) {
            t!("📳 Zumbido").to_string()
        } else {
            descripcion(&m.content)
        };
        let texto: String = crate::texto::vista_previa(&texto).chars().take(150).collect();
        (autor, texto, self.color_de(m))
    }

    /// Color del nombre de quien escribe: el propio, el de cada participante en los grupos o el
    /// del contacto.
    fn color_de(&self, m: &ChatMessage) -> u32 {
        if m.outgoing {
            COLOR_PROPIO
        } else if self.tipo == ChatKind::Group {
            let indice = m.sender_id.bytes().map(usize::from).sum::<usize>() % COLORES_AUTOR.len();
            COLORES_AUTOR[indice]
        } else {
            COLORES_AUTOR[0]
        }
    }

    /// Mensajes propios que han pasado a entregados o leídos.
    pub fn confirmados(&self, ids: &[String], estado: MessageStatus) {
        for id in ids {
            self.cambiar_fila(id, |f| f.estado = estado.numero() as i32);
        }
    }

    pub fn solo_lectura(&self) -> bool {
        self.ventana.get_solo_lectura()
    }

    /// Si se puede escribir en el chat (al abrirlo y cuando cambia: te hacen administrador…).
    pub fn poner_permisos(&self, chat: &ChatSummary) {
        let aviso = match chat.kind {
            _ if chat.comments => {
                t!("No puedes comentar: hace falta entrar en el grupo de este canal o tener permiso.")
            }
            ChatKind::Channel if chat.not_joined => t!("Estás viendo este canal sin seguirlo."),
            _ if chat.not_joined => t!("Estás viendo este grupo sin haber entrado."),
            ChatKind::Channel => t!("Solo los administradores pueden publicar. Puedes reaccionar."),
            _ => t!("Solo los administradores pueden escribir en este grupo."),
        };
        let v = &self.ventana;
        if chat.read_only && !v.get_solo_lectura() {
            // Sin cuadro de escribir: fuera lo preparado y el foco (si no, el teclado seguiría
            // escribiendo en el cuadro oculto).
            self.envio.soltar(self);
            self.cancelar_respuesta();
            v.invoke_soltar_foco();
        }
        v.set_aviso_solo_lectura(aviso.into());
        v.set_solo_lectura(chat.read_only);
        v.set_silenciado(chat.muted);
        v.set_sin_seguir(chat.not_joined);
        v.set_foto_contacto(crate::fotos::clave(&self.cuenta, chat.photo.as_deref()));
    }

    /// Cambia la presencia del contacto (por `Aviso::Presencia`).
    pub fn poner_presencia(&self, estado: Option<PresenceStatus>) {
        self.presencia.set(if self.tipo == ChatKind::Direct { estado } else { None });
        self.refrescar_presencia();
    }

    /// Pinta la presencia: «En línea» o «Visto hace 5 min» (cambia con el tiempo: la app lo
    /// vuelve a pintar cada 30 s).
    pub fn refrescar_presencia(&self) {
        let (estado, ahora) = (self.presencia.get(), crate::ahora());
        let (relleno, anillo) = crate::presencia::colores(estado, ahora);
        let v = &self.ventana;
        v.set_presencia(crate::presencia::texto(estado, ahora).into());
        v.set_relleno_presencia(relleno);
        v.set_anillo_presencia(anillo);
        v.set_en_linea(crate::presencia::en_linea(estado, ahora));
    }

    /// Han llegado los datos del chat: participantes (en un grupo) o la bio del contacto.
    pub fn info_recibida(&self, info: &ChatInfo) {
        self.poner_teclado(info.keyboard.clone());
        self.limites_de_encuesta(info.polls.clone());
        // De unos comentarios no hay más que decir.
        if self.ventana.get_comentarios() {
            return;
        }
        if self.tipo == ChatKind::Bot {
            self.poner_bot(&info.bot.clone().unwrap_or_default(), info.description.as_deref());
            return;
        }
        if self.tipo == ChatKind::Channel {
            self.poner_canal(info);
            return;
        }
        if self.tipo == ChatKind::Direct {
            if let Some(bio) = &info.description {
                self.ventana.set_subtitulo(crate::texto::una_linea(bio).into());
            }
            return;
        }
        self.poner_bots_de_grupo(&info.group_bots);
        self.ventana.set_canal_con_enlace(info.link.is_some());
        self.ventana.set_es_tuyo(info.is_owner);
        let recibidos = info.members.len() as u32;
        let total = info.member_count.unwrap_or(recibidos).max(recibidos);
        // En un grupo grande (o si el servicio no da la lista entera) solo se muestra el total:
        // unos pocos nombres de miles no dicen nada.
        if recibidos < total || total as usize > MAX_LISTA {
            // Más de 50: una sala (grupo grande), como en la lista de contactos.
            let texto = if total > crate::lista::GRUPO_PEQUENO {
                t!("Sala · {} participantes", miles(total))
            } else {
                t!("{} participantes", miles(total))
            };
            self.ventana.set_subtitulo(texto.as_str().into());
            self.ventana.set_total_participantes(texto.into());
            return;
        }
        let otros: Vec<&str> = info.members.iter().filter(|m| !m.is_self).map(|m| m.name.as_str()).collect();
        let (subtitulo, mas) = resumen_participantes(&otros);
        self.ventana.set_subtitulo(subtitulo.into());
        let filas: Vec<InfoParticipante> = info
            .members
            .iter()
            .filter(|m| !m.is_self)
            .map(|m| {
                let nombre = crate::texto::una_linea(&m.name);
                let foto = crate::fotos::clave(&self.cuenta, m.photo.as_deref());
                let (fondo, tinta) = colores_avatar(&nombre);
                InfoParticipante { iniciales: iniciales(&nombre).into(), nombre: nombre.into(), foto, fondo, tinta }
            })
            .collect();
        let columna: Vec<InfoParticipante> = filas.iter().take(EN_COLUMNA).cloned().collect();
        self.ventana.set_en_columna(ModelRc::new(VecModel::from(columna)));
        self.ventana.set_participantes(ModelRc::new(VecModel::from(filas)));
        self.ventana.set_mas_participantes(mas.into());
    }

    /// Guarda el borrador (al cerrar la ventana).
    pub fn guardar_borrador(&self, app: &App) {
        // A medio editar, lo del cuadro es el mensaje: el borrador es lo que había antes.
        let borrador = match self.edicion.borrow().as_ref() {
            Some(e) => e.borrador.clone(),
            None => self.ventana.get_borrador().to_string(),
        };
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
                self.anadir_al_principio(app, &pagina);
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
        // Si la ventana se abrió vacía (el chat no tenía nada guardado), no hay un primer mensaje
        // desde el que leer: se lee la última página, y se baja al final.
        let vacia = self.filas.borrow().is_empty();
        let leidos = if vacia { self.leer_ultimos(app) } else { self.leer_anteriores(app) };
        // Sin mensajes nuevos delante, el chat no tiene más.
        if cuantos == 0 || leidos == 0 {
            self.ventana.set_hay_anteriores(false);
        }
        if vacia && leidos > 0 {
            self.bajar_al_final();
            if self.enfocada.get() {
                app.nucleo.marcar_leido(&self.cuenta, &self.chat);
            }
        }
        self.seguir_salto(app);
    }

    /// Pulsar una cita: a su mensaje, cargando el historial que haga falta.
    fn ir_a_citado(&self, app: &App, origen: &str) {
        let Ok(Some(g)) = app.nucleo.mensaje(&self.cuenta, &self.chat, origen) else { return };
        let Some(destino) = g.mensaje.reply_to else { return };
        self.saltar(app, destino, origen.to_string());
    }

    /// Lleva a un mensaje encontrado al buscar, cargando el historial que haga falta.
    pub fn ir_a_mensaje(&self, app: &App, id: &str) {
        self.saltar(app, id.into(), String::new());
    }

    fn saltar(&self, app: &App, destino: String, origen: String) {
        *self.salto.borrow_mut() = Some(Salto { destino, origen, paginas: PAGINAS_SALTO, pedido: false });
        self.seguir_salto(app);
    }

    /// El servicio ha contestado con lo de alrededor de un mensaje (ya está guardado).
    pub fn alrededor_recibido(&self, app: &App, id: &str, hay: bool) {
        // Se había pedido para seguir bajando desde un trozo antiguo.
        if self.siguiendo.take().is_some_and(|s| s == id) {
            self.cargando.set(false);
            if hay {
                self.leer_posteriores(app);
            }
            return;
        }
        if self.salto.borrow().as_ref().is_some_and(|s| s.destino == id && s.pedido) {
            self.seguir_salto(app);
        }
    }

    /// Cambia lo que se ve por el trozo del historial de alrededor de `id`, si está guardado.
    fn poner_alrededor(&self, app: &App, id: &str) -> bool {
        let (pagina, fin) = app.nucleo.historial_alrededor(&self.cuenta, &self.chat, id, PAGINA).unwrap_or_else(|e| {
            eprintln!("[zumby] no se pudo leer el historial: {e}");
            (Vec::new(), false)
        });
        if pagina.is_empty() {
            return false;
        }
        self.modelo.clear();
        self.filas.borrow_mut().clear();
        self.cargando.set(false);
        self.siguiendo.take();
        self.ventana.set_lejos(!fin);
        self.ventana.set_hay_anteriores(true);
        self.anadir_al_principio(app, &pagina);
        true
    }

    /// Viendo un trozo antiguo, se está llegando abajo: lo que va detrás.
    fn cargar_posteriores(&self, app: &App) {
        if !self.cargando.get() && self.ventana.get_lejos() {
            self.leer_posteriores(app);
        }
    }

    fn leer_posteriores(&self, app: &App) {
        let Some(ultimo) = self.filas.borrow().last().map(|f| f.id.clone()) else { return };
        let (pagina, corte) = match app.nucleo.posteriores(&self.cuenta, &self.chat, &ultimo, PAGINA) {
            Ok(p) => p,
            Err(e) => return eprintln!("[zumby] no se pudo leer el historial: {e}"),
        };
        for g in &pagina {
            self.anadir_al_final(app, g);
        }
        if corte && pagina.is_empty() {
            // Falta lo de en medio: del servicio.
            self.cargando.set(true);
            app.nucleo.pedir_alrededor(&self.cuenta, &self.chat, &ultimo);
            self.siguiendo.replace(Some(ultimo));
        } else if !corte && pagina.len() < PAGINA as usize {
            // Ya enlaza con lo último.
            self.ventana.set_lejos(false);
            self.ventana.set_nuevos_abajo(0);
        }
    }

    /// Deja el trozo antiguo y vuelve a lo último.
    fn volver_al_final(&self, app: &App) {
        self.salto.take();
        self.leer_de_nuevo(app);
    }

    /// Vuelve a leer la última página y baja al final.
    fn leer_de_nuevo(&self, app: &App) {
        self.modelo.clear();
        self.filas.borrow_mut().clear();
        self.siguiendo.take();
        self.cargando.set(false);
        self.ventana.set_lejos(false);
        self.ventana.set_hay_anteriores(true);
        let leidos = self.leer_ultimos(app);
        if leidos > 0 && leidos < PAGINA as usize {
            self.pedir_al_modulo(app);
        }
        self.bajar_al_final();
        if self.enfocada.get() {
            app.nucleo.marcar_leido(&self.cuenta, &self.chat);
        }
    }

    fn seguir_salto(&self, app: &App) {
        loop {
            let Some((destino, origen, paginas, pedido)) =
                self.salto.borrow().as_ref().map(|s| (s.destino.clone(), s.origen.clone(), s.paginas, s.pedido))
            else {
                return;
            };
            if self.filas.borrow().iter().any(|f| f.id == destino) {
                self.salto.borrow_mut().take();
                self.envio.avisar(self, String::new(), false);
                self.recargar(app, &origen);
                self.ensenar(&destino);
                return;
            }
            let (buscando, falta) = if origen.is_empty() {
                (t!("Buscando el mensaje…"), t!("No se encuentra ese mensaje: puede que lo hayan borrado."))
            } else {
                (t!("Buscando el mensaje original…"), t!("No se encuentra el mensaje original."))
            };
            // Puede ser de las que aún no han llegado. Sigue en `al_dia`.
            if origen.is_empty() && self.sincronizando.get() {
                return self.envio.avisar(self, buscando.into(), false);
            }
            // Cerca y guardado: se sube hasta él, sin perder el final.
            let guardado = app.nucleo.mensaje(&self.cuenta, &self.chat, &destino).ok().flatten();
            let primero = self.filas.borrow().first().map_or(0, |f| f.fecha);
            let por_encima = guardado.is_some_and(|g| g.mensaje.date <= primero);
            if por_encima && !pedido && paginas > 0 && !self.cargando.get() {
                if let Some(s) = self.salto.borrow_mut().as_mut() {
                    s.paginas = if self.leer_anteriores(app) < PAGINA as usize { 0 } else { paginas - 1 };
                }
                continue;
            }
            // Lejos: directamente a ese trozo, que puede tener que dar el servicio.
            if self.poner_alrededor(app, &destino) {
                continue;
            }
            if pedido {
                self.salto.borrow_mut().take();
                self.envio.avisar(self, falta.into(), true);
                return;
            }
            if let Some(s) = self.salto.borrow_mut().as_mut() {
                s.pedido = true;
            }
            self.envio.avisar(self, buscando.into(), false);
            app.nucleo.pedir_alrededor(&self.cuenta, &self.chat, &destino);
            return; // Sigue en `alrededor_recibido`.
        }
    }

    /// Lleva la lista hasta el mensaje `id` y lo resalta un momento.
    fn ensenar(&self, id: &str) {
        // De un álbum solo se ve la fila de la primera.
        let juntos = self.juntos(id);
        let id = juntos.first().map_or(id, String::as_str);
        // Varias veces, como `bajar_al_final`: la lista ajusta su alto estimado al crear las filas.
        for retraso in [0u64, 40, 120, 250] {
            let (v, id) = (self.ventana.as_weak(), id.to_string());
            Timer::single_shot(Duration::from_millis(retraso), move || {
                let Some(v) = v.upgrade() else { return };
                // Se busca cada vez: mientras tanto pueden entrar filas por delante.
                if let Some(i) = v.get_mensajes().iter().position(|m| m.id == id.as_str()) {
                    v.invoke_ir_a_fila(i as i32);
                }
            });
        }
        self.cambiar_fila(id, |f| f.destacado = true);
        let v = self.ventana.as_weak();
        self.fin_destacado.start(TimerMode::SingleShot, Duration::from_millis(1800), move || {
            let Some(v) = v.upgrade() else { return };
            let mensajes = v.get_mensajes();
            // También si se saltó a otro antes de que se apagara el anterior.
            for i in 0..mensajes.row_count() {
                if let Some(mut m) = mensajes.row_data(i).filter(|m| m.destacado) {
                    m.destacado = false;
                    mensajes.set_row_data(i, m);
                }
            }
        });
    }

    /// Lee de la base la última página del chat (en una ventana vacía).
    fn leer_ultimos(&self, app: &App) -> usize {
        match app.nucleo.historial(&self.cuenta, &self.chat, None, PAGINA) {
            Ok(pagina) => {
                self.anadir_al_principio(app, &pagina);
                pagina.len()
            }
            Err(e) => {
                eprintln!("[zumby] no se pudo leer el historial: {e}");
                0
            }
        }
    }

    /// Mete una página (en orden cronológico) delante de lo que ya hay.
    fn anadir_al_principio(&self, app: &App, pagina: &[MensajeGuardado]) {
        let mut nuevas = Vec::with_capacity(pagina.len());
        let mut infos = Vec::with_capacity(pagina.len());
        for g in pagina {
            let (fila, info) = self.fila(app, g, infos.last());
            nuevas.push(fila);
            infos.push(info);
        }
        // La que era la primera puede dejar de necesitar cabecera y separador de día.
        if let (Some(ultima), Some(primera)) = (infos.last(), self.filas.borrow().first())
            && let Some(mut fila) = self.modelo.row_data(0)
        {
            if fila.tipo == TipoMensaje::Texto {
                fila.cabecera = lleva_cabecera(Some(ultima), primera);
            }
            fila.dia = separador(Some(ultima), primera.fecha).into();
            self.modelo.set_row_data(0, fila);
        }
        for (i, fila) in nuevas.into_iter().enumerate() {
            self.modelo.insert(i, fila);
        }
        let mut albumes: Vec<String> = infos.iter().filter_map(|f| f.album.clone()).collect();
        albumes.dedup();
        self.filas.borrow_mut().splice(0..0, infos);
        for a in albumes {
            self.juntar_album(&a);
        }
    }

    /// Convierte un mensaje guardado en una fila de la lista.
    fn fila(&self, app: &App, g: &MensajeGuardado, anterior: Option<&InfoFila>) -> (Mensaje, InfoFila) {
        let m = &g.mensaje;
        let autor = if m.outgoing {
            self.nombre_propio.clone()
        } else {
            m.sender_name.as_deref().map_or_else(|| self.titulo.clone(), zumby_i18n::traducir)
        };
        let autor = crate::texto::una_linea(&autor);
        let texto = m.content.text();
        let zumbido = !g.borrado && matches!(m.content, MessageContent::Text { .. }) && es_zumbido(texto);
        let mut info = InfoFila {
            id: m.id.clone(),
            autor: m.sender_id.clone(),
            nombre: autor.clone(),
            pie: String::new(),
            fecha: m.date,
            sistema: zumbido,
            medio: None,
            enlace: None,
            album: None,
            medidas: (0.0, 0.0),
            hueco: (0.0, 0.0),
        };
        let mut multimedia = Multimedia::default();
        let mut previa = Previa::default();
        let (mut encuesta, mut contacto) = (Encuesta::default(), Contacto::default());
        let (tipo, cuerpo, solo_emojis) = if g.borrado {
            let linea = if m.outgoing { t!("Has eliminado este mensaje.") } else { t!("Se eliminó este mensaje.") };
            (TipoMensaje::Aviso, StyledText::from_plain_text(linea), false)
        } else if zumbido {
            let linea = if m.outgoing {
                t!("Has enviado un zumbido.").to_string()
            } else {
                t!("{autor} te ha enviado un zumbido.")
            };
            (TipoMensaje::Sistema, StyledText::from_plain_text(&linea), false)
        } else {
            match &m.content {
                MessageContent::Text { text, preview } => {
                    if let Some(p) = preview {
                        (previa, info.medio, multimedia) = vista_previa(p);
                        info.enlace = Some((p.url.clone(), previa.titulo.to_string()));
                    }
                    // Los arreglos de texto van tras el markdown: no deben mover los desplazamientos
                    // de las entidades.
                    let text = &crate::emoticonos::mostrar(text);
                    let md = crate::texto::para_mostrar(&a_markdown(text));
                    let cuerpo = StyledText::from_markdown(&md).unwrap_or_else(|e| {
                        // El texto del mensaje, solo al desarrollar: nunca en el registro.
                        if crate::sistema::DISTRIBUIDA {
                            eprintln!("[zumby] un mensaje no se ha podido mostrar con su formato");
                        } else {
                            eprintln!("[zumby] markdown no válido ({e}): {md}");
                        }
                        StyledText::from_plain_text(&text.text)
                    });
                    (TipoMensaje::Texto, cuerpo, es_solo_emojis(&text.text))
                }
                MessageContent::Poll(p) => {
                    encuesta = crate::encuestas::de(p);
                    (TipoMensaje::Encuesta, StyledText::default(), false)
                }
                MessageContent::Contact { name, organization, phones, emails } => {
                    contacto = crate::encuestas::contacto(name, organization.as_deref(), phones, emails);
                    (TipoMensaje::Contacto, StyledText::default(), false)
                }
                MessageContent::Unsupported { .. } => {
                    (TipoMensaje::Aviso, StyledText::from_plain_text(&descripcion(&m.content)), false)
                }
                otro => {
                    if let MessageContent::Photo { caption, .. } = otro {
                        info.pie = caption.text.clone();
                    }
                    let (tipo, medio, mut datos) = multimedia_de(otro);
                    // En un canal, las fotos llenan la tarjeta.
                    if let (ChatKind::Channel, MessageContent::Photo { file, .. }) = (self.tipo, otro) {
                        (datos.ancho, datos.alto) = encajar(file, ANCHO_PUBLICACION, 340.0, (240.0, 180.0));
                    }
                    if let MessageContent::Photo { file, .. } | MessageContent::Video { file, .. } = otro
                        && matches!(medio.tipo, TipoMedio::Foto | TipoMedio::Video)
                    {
                        info.album.clone_from(&m.album);
                        info.medidas = (file.width.unwrap_or(0) as f32, file.height.unwrap_or(0) as f32);
                        info.hueco = (datos.ancho, datos.alto);
                    }
                    let mut medio = medio;
                    if medio.sin_medir()
                        && let Some((segundos, valores)) = self.notas.borrow().get(&m.id)
                    {
                        medio.segundos = *segundos;
                        datos.duracion = duracion(*segundos);
                        datos.onda = onda(Some(valores));
                    }
                    info.medio = Some(medio);
                    multimedia = datos;
                    (tipo, StyledText::default(), false)
                }
            }
        };
        // La imagen, si ya se decodificó (al recargar la fila no se pierde).
        let imagen = self.imagenes.borrow().get(&m.id).cloned();
        let cabecera = !zumbido && lleva_cabecera(anterior, &info);
        if g.borrado {
            info.sistema = false;
        }
        let color = self.color_de(m);
        let (respuesta_autor, respuesta_texto, respuesta_color) = match &m.reply_to {
            Some(id) if !g.borrado && !zumbido => self.cita(app, id),
            _ => Default::default(),
        };
        let fila = Mensaje {
            autor: autor.into(),
            color_autor: Color::from_argb_encoded(0xff00_0000 | color),
            propio: m.outgoing,
            hora: hora(m.date).into(),
            cabecera,
            dia: separador(anterior, m.date).into(),
            tipo,
            cuerpo,
            solo_emojis,
            editado: m.edit_date.is_some() && !g.borrado,
            reenviado: if m.forwarded && !g.borrado { reenviado(m.forwarded_from.as_deref()) } else { String::new() }
                .into(),
            id: m.id.as_str().into(),
            necesita_medio: info
                .medio
                .as_ref()
                .is_some_and(|m| m.imagen.is_some() || m.animacion.is_some() || m.sin_medir())
                && imagen.is_none(),
            hay_imagen: imagen.is_some(),
            imagen: imagen.unwrap_or_default(),
            ancho_medio: multimedia.ancho,
            alto_medio: multimedia.alto,
            redondo: multimedia.redondo,
            duracion: multimedia.duracion.into(),
            hay_pie: multimedia.pie.is_some(),
            pie: multimedia.pie.unwrap_or_default(),
            estado_medio: multimedia.estado.into(),
            onda: ModelRc::new(VecModel::from(multimedia.onda)),
            sonando: false,
            progreso: 0.0,
            nombre_fichero: multimedia.nombre.into(),
            respuesta: m.reply_to.is_some() && !g.borrado && !zumbido,
            respuesta_autor: respuesta_autor.into(),
            respuesta_texto: respuesta_texto.into(),
            respuesta_color: Color::from_argb_encoded(0xff00_0000 | respuesta_color),
            estado: if m.outgoing && !g.borrado { m.status.map_or(0, |e| e.numero() as i32) } else { 0 },
            borrado: g.borrado,
            destacado: false,
            oculto: false,
            album: ModelRc::default(),
            alto_album: 0.0,
            pie_album: StyledText::default(),
            hay_pie_album: false,
            comentarios: crate::canales::comentarios(m.comments).into(),
            vistas: m.views.map(crate::canales::compacto).unwrap_or_default().into(),
            previa,
            encuesta,
            contacto,
            botones: crate::bots::filas(if g.borrado { &[] } else { &m.buttons }),
            reacciones: ModelRc::new(VecModel::from(
                m.reactions
                    .iter()
                    .filter(|_| !g.borrado)
                    .map(|r| Reaccion {
                        emoji: r.emoji.as_str().into(),
                        ver: crate::texto::emoji(&r.emoji).into(),
                        cuenta: crate::canales::compacto(r.count).into(),
                        mia: r.chosen,
                    })
                    .collect::<Vec<_>>(),
            )),
        };
        (fila, info)
    }

    // ───────────────────────────── Multimedia ─────────────────────────────

    fn medio(&self, id: &str) -> Option<Medio> {
        self.filas.borrow().iter().find(|f| f.id == id).and_then(|f| f.medio.clone())
    }

    /// Cambia la fila del mensaje `id` (si sigue en la lista).
    pub fn cambiar_fila(&self, id: &str, cambio: impl FnOnce(&mut Mensaje)) {
        let Some(i) = self.filas.borrow().iter().position(|f| f.id == id) else { return };
        if let Some(mut fila) = self.modelo.row_data(i) {
            cambio(&mut fila);
            // Si va en un álbum, también su foto del mosaico (que está en la fila de la primera).
            let album = self.filas.borrow()[i].album.clone();
            if let Some(primera) =
                album.and_then(|a| self.filas.borrow().iter().position(|f| f.album.as_ref() == Some(&a)))
                && let Some(guia) = self.modelo.row_data(primera)
                && let Some(j) = guia.album.iter().position(|f| f.id == id)
                && let Some(antes) = guia.album.row_data(j)
            {
                guia.album.set_row_data(j, foto_de(&fila, antes.x, antes.y, antes.ancho, antes.alto));
            }
            self.modelo.set_row_data(i, fila);
        }
    }

    fn juntar_el_de(&self, i: usize) {
        let album = self.filas.borrow().get(i).and_then(|f| f.album.clone());
        if let Some(a) = album {
            self.juntar_album(&a);
        }
    }

    /// Junta las fotos y vídeos cargados de un álbum en un mosaico: va en la fila de la primera, y
    /// las demás no se ven. Se repite cada vez que entra, cambia o se quita una.
    fn juntar_album(&self, album: &str) {
        let suyas: Vec<(usize, InfoFila)> = {
            let filas = self.filas.borrow();
            filas
                .iter()
                .enumerate()
                .filter(|(_, f)| f.album.as_deref() == Some(album))
                .map(|(i, f)| (i, f.clone()))
                .collect()
        };
        let mut datos: Vec<Mensaje> = suyas.iter().filter_map(|(i, _)| self.modelo.row_data(*i)).collect();
        if datos.is_empty() || datos.len() != suyas.len() {
            return;
        }
        if let ([(i, info)], [fila]) = (suyas.as_slice(), datos.as_mut_slice()) {
            // Una sola: un mensaje normal.
            if fila.oculto || fila.album.row_count() > 0 {
                (fila.ancho_medio, fila.alto_medio) = info.hueco;
                fila.oculto = false;
                fila.album = ModelRc::default();
                self.modelo.set_row_data(*i, fila.clone());
            }
            return;
        }
        let ancho = if self.tipo == ChatKind::Channel { ANCHO_PUBLICACION } else { ANCHO_ALBUM };
        let medidas: Vec<(f32, f32)> = suyas.iter().map(|(_, f)| f.medidas).collect();
        let (huecos, alto) = crate::albumes::mosaico(&medidas, ancho);
        for ((fila, (_, info)), h) in datos.iter_mut().zip(&suyas).zip(&huecos) {
            (fila.ancho_medio, fila.alto_medio) = crate::albumes::que_llene(info.medidas, h);
            fila.oculto = true;
            fila.album = ModelRc::default();
        }
        let fotos: Vec<FotoAlbum> =
            datos.iter().zip(&huecos).map(|(f, h)| foto_de(f, h.x, h.y, h.ancho, h.alto)).collect();
        // El pie suele ir en la primera, pero puede ir en otra.
        let pie = datos.iter().find(|f| f.hay_pie).map(|f| f.pie.clone());
        let guia = &mut datos[0];
        guia.oculto = false;
        guia.album = ModelRc::new(VecModel::from(fotos));
        guia.alto_album = alto;
        guia.hay_pie_album = pie.is_some();
        guia.pie_album = pie.unwrap_or_default();
        for ((i, _), fila) in suyas.iter().zip(datos) {
            self.modelo.set_row_data(*i, fila);
        }
    }

    /// Los mensajes que se ven juntos con `id`: los de su álbum, o solo él.
    pub fn juntos(&self, id: &str) -> Vec<String> {
        let filas = self.filas.borrow();
        let album = filas.iter().find(|f| f.id == id).and_then(|f| f.album.clone());
        match album {
            Some(a) => filas.iter().filter(|f| f.album.as_ref() == Some(&a)).map(|f| f.id.clone()).collect(),
            None => vec![id.to_string()],
        }
    }

    /// La fila del mensaje se ve y le falta su imagen.
    fn necesita_medio(&self, app: &App, id: &str) {
        if self.imagenes.borrow().contains_key(id) || !self.pedidas.borrow_mut().insert(id.to_string()) {
            return;
        }
        let Some(medio) = self.medio(id) else { return };
        let sin_medir = medio.sin_medir();
        // La imagen fija (la miniatura) mientras llega lo que se anima.
        if let Some(imagen) = medio.imagen {
            match imagen.ruta {
                Some(ruta) => self.decodificar(app, id, ruta),
                None => self.esperar(app, &imagen.id, id, Para::Imagen),
            }
        }
        // Al verse por primera vez se anima sola (§5).
        if let Some(anima) = medio.animacion {
            match anima.ruta {
                Some(ruta) => self.empezar_animacion(id, ruta, vueltas_sticker()),
                None => self.esperar(app, &anima.id, id, Para::Animar),
            }
        }
        if sin_medir {
            match medio.fichero.ruta {
                Some(ruta) => self.medir_nota(id, ruta),
                None => self.esperar(app, &medio.fichero.id, id, Para::Medir),
            }
        }
    }

    fn medir_nota(&self, id: &str, ruta: PathBuf) {
        let (cuenta, chat, id) = (self.cuenta.clone(), self.chat.clone(), id.to_string());
        std::thread::spawn(move || match crate::sonido::medir_nota(&ruta) {
            Ok((segundos, onda)) => {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                        app.nota_medida(&cuenta, &chat, &id, segundos, onda);
                    }
                });
            }
            Err(e) => eprintln!("[zumby] no se pudo leer la nota de voz {}: {e}", ruta.display()),
        });
    }

    pub fn nota_medida(&self, id: &str, segundos: u32, valores: Vec<u8>) {
        if let Some(m) = self.filas.borrow_mut().iter_mut().find(|f| f.id == id).and_then(|f| f.medio.as_mut()) {
            m.segundos = segundos;
        }
        self.cambiar_fila(id, |f| {
            f.duracion = duracion(segundos).into();
            f.onda = ModelRc::new(VecModel::from(onda(Some(&valores))));
            f.necesita_medio = false;
        });
        self.notas.borrow_mut().insert(id.to_string(), (segundos, valores));
    }

    fn esperar(&self, app: &App, fichero: &str, id: &str, para: Para) {
        let mut pendientes = self.pendientes.borrow_mut();
        let lista = pendientes.entry(fichero.to_string()).or_default();
        if !lista.iter().any(|(i, p)| i == id && *p == para) {
            lista.push((id.to_string(), para));
        }
        drop(pendientes);
        if !para.callado() {
            self.cambiar_fila(id, |f| f.estado_medio = t!("Descargando…").into());
        }
        app.nucleo.descargar(&self.cuenta, fichero);
    }

    /// El lado mayor del hueco del mensaje, en píxeles de la pantalla.
    fn lado(&self, id: &str) -> u32 {
        let fila = self.filas.borrow().iter().position(|f| f.id == id).and_then(|i| self.modelo.row_data(i));
        let lado = fila.map_or(320.0, |f| f.ancho_medio.max(f.alto_medio));
        (lado * self.ventana.window().scale_factor()).ceil() as u32
    }

    fn decodificar(&self, app: &App, id: &str, ruta: PathBuf) {
        let lado = self.lado(id);
        let peticion = Peticion { cuenta: self.cuenta.clone(), chat: self.chat.clone(), id: id.into(), ruta, lado };
        let _ = app.imagenes.send(peticion);
    }

    /// Empieza a animar el mensaje `id` (sustituye a la que hubiera). Los fotogramas llegan a
    /// [`Conversacion::evento_animacion`].
    fn empezar_animacion(&self, id: &str, ruta: PathBuf, vueltas: u32) {
        if self.ventana.window().is_minimized() {
            return;
        }
        let (cuenta, chat, ident) = (self.cuenta.clone(), self.chat.clone(), id.to_string());
        let reproduccion = animacion::reproducir(ruta, self.lado(id), vueltas, move |evento| {
            let (cuenta, chat, id) = (cuenta.clone(), chat.clone(), ident.clone());
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                    app.evento_animacion(&cuenta, &chat, &id, evento);
                }
            });
        });
        self.animaciones.borrow_mut().insert(id.to_string(), reproduccion);
    }

    /// Un fotograma de una animación, o su final.
    pub fn evento_animacion(&self, id: &str, evento: animacion::Evento) {
        if !self.animaciones.borrow().contains_key(id) {
            return; // Ya se paró: lo que quedaba en camino no se pinta.
        }
        match evento {
            animacion::Evento::Fotograma(buffer) => {
                // Minimizada no se dibuja nada (§5): se para; al volver, con el ratón otra vez.
                if self.ventana.window().is_minimized() {
                    self.animaciones.borrow_mut().remove(id);
                }
                let imagen = Image::from_rgba8(buffer);
                self.cambiar_fila(id, |f| {
                    f.imagen = imagen;
                    f.hay_imagen = true;
                    f.necesita_medio = false;
                    f.estado_medio = SharedString::new();
                });
            }
            animacion::Evento::Fin(primero) => {
                self.animaciones.borrow_mut().remove(id);
                match primero {
                    // Se queda en el primer fotograma, que cuenta para el límite de memoria.
                    Some(buffer) => {
                        let bytes = buffer.as_bytes().len();
                        let imagen = Image::from_rgba8(buffer);
                        self.imagenes.borrow_mut().insert(id.to_string(), imagen.clone());
                        self.cambiar_fila(id, |f| {
                            f.imagen = imagen;
                            f.hay_imagen = true;
                        });
                        let mut memoria = self.memoria_imagenes.borrow_mut();
                        memoria.retain(|(i, _)| i != id);
                        memoria.push_back((id.to_string(), bytes));
                        drop(memoria);
                        self.respetar_limite();
                    }
                    // No se pudo: el emoji del sticker o un aviso, si no hay ni miniatura.
                    None => {
                        let alternativo = self.medio(id).map(|m| m.alternativo).filter(|a| !a.is_empty());
                        let estado = alternativo.unwrap_or_else(|| t!("No se puede mostrar").into());
                        self.cambiar_fila(id, |f| {
                            if !f.hay_imagen {
                                f.estado_medio = estado.into();
                            }
                        });
                    }
                }
            }
        }
    }

    /// Ha terminado una descarga de esta cuenta. Si no era de esta ventana, no hace nada.
    pub fn descargado(&self, app: &App, fichero: &str, ruta: &Result<PathBuf, String>) {
        self.miniatura_descargada(app, fichero, ruta);
        let Some(esperando) = self.pendientes.borrow_mut().remove(fichero) else { return };
        // Se apunta la ruta para no volver a pedirla.
        if let Ok(r) = ruta {
            for f in self.filas.borrow_mut().iter_mut() {
                let Some(m) = f.medio.as_mut() else { continue };
                for fich in m.imagen.iter_mut().chain(m.animacion.iter_mut()).chain(std::iter::once(&mut m.fichero)) {
                    if fich.id == fichero {
                        fich.ruta = Some(r.clone());
                    }
                }
            }
        }
        for (id, para) in esperando {
            let Ok(r) = ruta else {
                self.cambiar_fila(&id, |f| f.estado_medio = t!("No se pudo descargar").into());
                continue;
            };
            if !para.callado() {
                self.cambiar_fila(&id, |f| f.estado_medio = SharedString::new());
            }
            match para {
                Para::Imagen => self.decodificar(app, &id, r.clone()),
                Para::Animar => self.empezar_animacion(&id, r.clone(), vueltas_sticker()),
                Para::Medir => self.medir_nota(&id, r.clone()),
                Para::Abrir(modo) => self.abrir_fichero(&id, r, modo),
                Para::Sistema => {
                    if let Err(e) = crate::abrir_con_sistema(r) {
                        eprintln!("[zumby] no se pudo abrir {}: {e}", r.display());
                    }
                }
                Para::Reproducir => {
                    let segundos = self.medio(&id).map_or(0, |m| m.segundos);
                    app.alternar_nota(&self.cuenta, &self.chat, &id, r, segundos);
                }
            }
        }
    }

    /// La imagen del mensaje ya está decodificada.
    pub fn imagen_lista(&self, id: &str, imagen: Option<Decodificada>) {
        if let Some(resto) = id.strip_prefix(crate::bots::MINIATURA) {
            self.miniatura_encontrada(resto, imagen);
            return;
        }
        // La miniatura de un adjunto.
        if id.starts_with("adjunto:") {
            self.envio.miniatura(self, id, imagen);
            return;
        }
        let Some(imagen) = imagen else {
            let alternativo = self.medio(id).map(|m| m.alternativo).filter(|a| !a.is_empty());
            let estado = alternativo.unwrap_or_else(|| t!("No se puede mostrar").into());
            self.cambiar_fila(id, |f| {
                f.estado_medio = estado.into();
                f.necesita_medio = false;
            });
            return;
        };
        let Decodificada::Fija(buffer) = imagen;
        let bytes = buffer.as_bytes().len();
        let primera = Image::from_rgba8(buffer);
        // Si ya se está animando, la miniatura no pisa los fotogramas.
        if self.animaciones.borrow().contains_key(id) {
            return;
        }
        self.imagenes.borrow_mut().insert(id.to_string(), primera.clone());
        self.cambiar_fila(id, |f| {
            f.imagen = primera;
            f.hay_imagen = true;
            f.necesita_medio = false;
        });
        self.memoria_imagenes.borrow_mut().push_back((id.to_string(), bytes));
        self.respetar_limite();
    }

    /// Suelta las imágenes más antiguas mientras se pase de [`LIMITE_IMAGENES`].
    fn respetar_limite(&self) {
        loop {
            let mut memoria = self.memoria_imagenes.borrow_mut();
            let total: usize = memoria.iter().map(|(_, b)| b).sum();
            // La última (la que acaba de llegar) se queda siempre.
            if total <= LIMITE_IMAGENES || memoria.len() <= 1 {
                return;
            }
            let Some((id, _)) = memoria.pop_front() else { return };
            drop(memoria);
            self.imagenes.borrow_mut().remove(&id);
            self.animaciones.borrow_mut().remove(&id);
            self.pedidas.borrow_mut().remove(&id);
            self.cambiar_fila(&id, |f| {
                f.imagen = Image::default();
                f.hay_imagen = false;
                f.necesita_medio = true;
            });
        }
    }

    /// El ratón pasa por una animación parada (o se pulsa): otras 3 vueltas.
    fn animar(&self, id: &str) {
        if self.animaciones.borrow().contains_key(id) {
            return;
        }
        if let Some(ruta) = self.medio(id).and_then(|m| m.animacion).and_then(|a| a.ruta) {
            self.empezar_animacion(id, ruta, vueltas_sticker());
        }
    }

    /// Cambia el ajuste «Animar los stickers siempre» con la ventana abierta: las que ya se han
    /// visto empiezan (sin fin) o, al quitarlo, terminan la vuelta que dan.
    pub fn stickers_siempre(&self, siempre: bool) {
        let animables: Vec<(String, PathBuf)> = self
            .filas
            .borrow()
            .iter()
            .filter_map(|f| Some((f.id.clone(), f.medio.as_ref()?.animacion.as_ref()?.ruta.clone()?)))
            .collect();
        for (id, ruta) in animables {
            let animandose = self.animaciones.borrow().contains_key(&id);
            if siempre || animandose {
                self.empezar_animacion(&id, ruta, if siempre { u32::MAX } else { 1 });
            }
        }
    }

    /// Pulsar una foto, un vídeo o un documento: se descarga entero (si falta) y se abre.
    fn abrir_medio(&self, app: &App, id: &str) {
        self.abrir_medio_como(app, id, None);
    }

    /// Abre el fichero del mensaje; si es un vídeo, de la forma `modo` (o la de los ajustes).
    fn abrir_medio_como(&self, app: &App, id: &str, modo: Option<ModoVideo>) {
        // La tarjeta de un enlace: YouTube se ve en Zumby; lo demás, en el navegador.
        let enlace = self.filas.borrow().iter().find(|f| f.id == id).and_then(|f| f.enlace.clone());
        if let Some((url, titulo)) = enlace {
            match enlaces::youtube(&url) {
                Some(yt) => self.abrir_video(
                    &Video::YouTube { id: yt.id, titulo },
                    f64::from(yt.desde),
                    modo.unwrap_or_else(video::modo_por_defecto),
                ),
                None => self.abrir_web(app, &url),
            }
            return;
        }
        let Some(medio) = self.medio(id) else { return };
        match medio.tipo {
            // Pulsar un sticker o una animación la vuelve a animar (§5); con el menú del clic
            // derecho, una animación se abre como un vídeo.
            TipoMedio::Sticker => self.animar(id),
            TipoMedio::Animacion if modo.is_none() => self.animar(id),
            TipoMedio::Voz | TipoMedio::Audio => self.reproducir(app, id),
            TipoMedio::Foto => self.abrir_visor(app, id),
            _ => match &medio.fichero.ruta {
                Some(ruta) => self.abrir_fichero(id, ruta, modo),
                None => self.esperar(app, &medio.fichero.id, id, Para::Abrir(modo)),
            },
        }
    }

    /// Abre la foto `id` en el visor, con las demás fotos cargadas de la conversación para pasar
    /// de una a otra.
    fn abrir_visor(&self, app: &App, id: &str) {
        let hoy = Local::now().date_naive();
        let mut indice = 0;
        let fotos: Vec<crate::visor::Foto> = self
            .filas
            .borrow()
            .iter()
            .filter(|f| f.medio.as_ref().is_some_and(|m| m.tipo == TipoMedio::Foto))
            .enumerate()
            .map(|(i, f)| {
                if f.id == id {
                    indice = i;
                }
                let fichero = &f.medio.as_ref().expect("filtrada").fichero;
                crate::visor::Foto {
                    fichero: fichero.id.clone(),
                    ruta: fichero.ruta.clone(),
                    autor: f.nombre.clone(),
                    cuando: t!("{} a las {}", nombre_dia(f.fecha, hoy), hora(f.fecha)),
                    pie: f.pie.clone(),
                    fecha: f.fecha,
                }
            })
            .collect();
        crate::visor::abrir(app, &self.cuenta, fotos, indice);
    }

    /// Abre el fichero con la aplicación del sistema, sea del tipo que sea (el «Abrir» de un audio).
    fn abrir_con_sistema(&self, app: &App, id: &str) {
        let Some(medio) = self.medio(id) else { return };
        match &medio.fichero.ruta {
            Some(ruta) => {
                if let Err(e) = crate::abrir_con_sistema(ruta) {
                    eprintln!("[zumby] no se pudo abrir {}: {e}", ruta.display());
                }
            }
            None => self.esperar(app, &medio.fichero.id, id, Para::Sistema),
        }
    }

    fn abrir_fichero(&self, id: &str, ruta: &Path, modo: Option<ModoVideo>) {
        let video = self.medio(id).is_some_and(|m| {
            m.tipo == TipoMedio::Video || (m.tipo == TipoMedio::Animacion && crate::fotograma::es_video(ruta))
        });
        if video {
            self.abrir_video(&Video::Fichero(ruta.to_path_buf()), 0.0, modo.unwrap_or_else(video::modo_por_defecto));
        } else if let Err(e) = crate::abrir_con_sistema(ruta) {
            eprintln!("[zumby] no se pudo abrir {}: {e}", ruta.display());
        }
    }

    fn abrir_video(&self, video: &Video, desde: f64, modo: ModoVideo) {
        let modo = if cfg!(target_os = "linux") && modo == ModoVideo::Integrado { ModoVideo::Ventana } else { modo };
        let error = match modo {
            // Linux: las vistas hijas de WebKitGTK solo van en X11 y necesitan el bucle de GTK.
            ModoVideo::Ventana => {
                video::abrir_ventana(video, desde);
                None
            }
            ModoVideo::Integrado => {
                let v = &self.ventana;
                v.set_titulo_video(crate::texto::una_linea(&video.titulo()).into());
                if !v.get_video_integrado() {
                    v.set_video_integrado(true);
                    ensanchar(v, ANCHO_PANEL_VIDEO);
                }
                // Se crea cuando Slint ya ha dispuesto el panel (su hueco tiene medidas).
                let (debil, integrado, video) = (v.as_weak(), self.video.clone(), video.clone());
                Timer::single_shot(Duration::from_millis(50), move || {
                    let Some(v) = debil.upgrade() else { return };
                    if let Err(e) = integrado.abrir(v.window(), &video, desde, hueco_video(&v)) {
                        eprintln!("[zumby] no se pudo meter el vídeo en el chat ({e}); se abre en ventana aparte");
                        integrado.cerrar();
                        v.set_video_integrado(false);
                        ensanchar(&v, -ANCHO_PANEL_VIDEO);
                        video::abrir_ventana(&video, desde);
                    }
                });
                None
            }
            ModoVideo::Vlc => video::abrir_vlc(video, desde).err(),
            ModoVideo::Navegador => video::abrir_navegador(video, desde).err(),
        };
        if let Some(e) = error {
            eprintln!("[zumby] no se pudo abrir el vídeo con {modo:?} ({e}); se abre en ventana aparte");
            video::abrir_ventana(video, desde);
        }
    }

    /// Cierra el vídeo de dentro del chat y la ventana vuelve a su ancho.
    pub fn cerrar_video(&self) {
        self.video.cerrar();
        if self.ventana.get_video_integrado() {
            self.ventana.set_video_integrado(false);
            ensanchar(&self.ventana, -ANCHO_PANEL_VIDEO);
        }
    }

    fn reproducir(&self, app: &App, id: &str) {
        let Some(medio) = self.medio(id) else { return };
        match &medio.fichero.ruta {
            Some(ruta) => app.alternar_nota(&self.cuenta, &self.chat, id, ruta, medio.segundos),
            None => self.esperar(app, &medio.fichero.id, id, Para::Reproducir),
        }
    }

    /// Pinta cómo va la nota de voz `id`.
    pub fn estado_nota(&self, id: &str, sonando: bool, progreso: f32) {
        self.cambiar_fila(id, |f| {
            f.sonando = sonando;
            f.progreso = progreso;
        });
    }

    /// Tras quitar o encoger mensajes, lo que se ve puede haber quedado abajo del todo: entonces
    /// la lista vuelve a seguir el final. (Cuando ya se ha dibujado con su alto nuevo.)
    fn comprobar_final(&self) {
        let v = self.ventana.as_weak();
        Timer::single_shot(Duration::from_millis(60), move || {
            if let Some(v) = v.upgrade() {
                v.invoke_comprobar_final();
            }
        });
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

/// ¿Tiembla la ventana con un zumbido de este chat? Si no, solo se ve la línea (§8): según de
/// quién se aceptan y, en los grupos, si se ha pedido temblar también en ellos.
pub fn tiembla(app: &App, cuenta: &str, chat: &str, tipo: ChatKind) -> bool {
    let p = app.prefs();
    p.acepta_zumbido(cuenta, chat) && (tipo == ChatKind::Direct || (tipo == ChatKind::Group && p.zumbido_grupos))
}

/// Zumbido: suena, la ventana se pone delante (sin quitar el foco a lo que estés haciendo) y
/// tiembla (§8).
pub fn sacudir(app: &App, ventana: &VentanaConversacion, temblor: &Rc<Timer>) {
    app.sonar(Evento::Zumbido);
    let w = ventana.window();
    w.set_minimized(false);
    // Encima de todo mientras tiembla, y luego otra vez normal: se ve sin robar el foco.
    w.with_winit_window(|w| {
        w.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
        w.request_user_attention(Some(winit::window::UserAttentionType::Informational));
    });
    let debil = ventana.as_weak();
    Timer::single_shot(Duration::from_millis(1500), move || {
        if let Some(v) = debil.upgrade() {
            v.window().with_winit_window(|w| w.set_window_level(winit::window::WindowLevel::Normal));
        }
    });
    temblar(ventana, temblor, app.temblor_contenido);
}

/// Para la lista del modo lite: "12:41" hoy, "ayer" o "14/12".
pub fn hora_corta(fecha: i64) -> String {
    let Some(dia) = dia_de(fecha) else { return String::new() };
    let hoy = Local::now().date_naive();
    if dia == hoy {
        hora(fecha)
    } else if hoy.pred_opt() == Some(dia) {
        t!("ayer").into()
    } else {
        Local.timestamp_opt(fecha, 0).single().map(|t| t.format("%d/%m").to_string()).unwrap_or_default()
    }
}

/// La ventana tiembla unos 500 ms (§8). Con `contenido`, se desplaza el contenido dentro de la
/// ventana, que es lo que se hace en Wayland.
pub fn temblar(ventana: &VentanaConversacion, temblor: &Rc<Timer>, contenido: bool) {
    if temblor.running() {
        return;
    }
    let inicio = Instant::now();
    let origen = ventana.window().position();
    let v = ventana.as_weak();
    let timer = Rc::downgrade(temblor);
    temblor.start(TimerMode::Repeated, Duration::from_millis(16), move || {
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
            v.window()
                .set_position(PhysicalPosition::new(origen.x + (dx * escala) as i32, origen.y + (dy * escala) as i32));
        }
    });
}

fn hueco_video(v: &VentanaConversacion) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(v.get_hueco_x(), v.get_hueco_y()).into(),
        size: wry::dpi::LogicalSize::new(v.get_hueco_ancho().max(1.0), v.get_hueco_alto().max(1.0)).into(),
    }
}

fn ensanchar(v: &VentanaConversacion, cuanto: f32) {
    let tamano = v.window().size().to_logical(v.window().scale_factor());
    v.window().set_size(slint::LogicalSize::new(tamano.width + cuanto, tamano.height));
}

fn lleva_cabecera(anterior: Option<&InfoFila>, actual: &InfoFila) -> bool {
    match anterior {
        None => true,
        Some(a) => {
            a.sistema
                || a.autor != actual.autor
                || actual.fecha - a.fecha > NUEVA_CABECERA
                || dia_de(a.fecha) != dia_de(actual.fecha)
        }
    }
}

fn dia_de(fecha: i64) -> Option<chrono::NaiveDate> {
    Local.timestamp_opt(fecha, 0).single().map(|t| t.date_naive())
}

/// Texto del separador si el mensaje es el primero de su día (o el primero cargado).
fn separador(anterior: Option<&InfoFila>, fecha: i64) -> String {
    match anterior {
        Some(a) if dia_de(a.fecha) == dia_de(fecha) => String::new(),
        _ => nombre_dia(fecha, Local::now().date_naive()),
    }
}

/// "14 de diciembre" o, de otro año, "14 de diciembre de 2025".
pub fn fecha_corta(fecha: i64) -> String {
    use chrono::Datelike;
    let (Some(dia), hoy) = (dia_de(fecha), Local::now().date_naive()) else { return String::new() };
    let mes = mes(dia);
    if dia.year() == hoy.year() { t!("{} de {mes}", dia.day()) } else { t!("{} de {mes} de {}", dia.day(), dia.year()) }
}
fn mes(dia: chrono::NaiveDate) -> &'static str {
    use chrono::Datelike;
    [
        t!("enero"),
        t!("febrero"),
        t!("marzo"),
        t!("abril"),
        t!("mayo"),
        t!("junio"),
        t!("julio"),
        t!("agosto"),
        t!("septiembre"),
        t!("octubre"),
        t!("noviembre"),
        t!("diciembre"),
    ][dia.month0() as usize]
}

/// "Hoy", "Ayer", "lunes, 14 de diciembre" o, de otro año, "14 de diciembre de 2025".
fn nombre_dia(fecha: i64, hoy: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let dias = [t!("lunes"), t!("martes"), t!("miércoles"), t!("jueves"), t!("viernes"), t!("sábado"), t!("domingo")];
    let Some(dia) = dia_de(fecha) else { return String::new() };
    let mes = mes(dia);
    if dia == hoy {
        t!("Hoy").into()
    } else if hoy.pred_opt() == Some(dia) {
        t!("Ayer").into()
    } else if dia.year() == hoy.year() {
        t!("{}, {} de {mes}", dias[dia.weekday().num_days_from_monday() as usize], dia.day())
    } else {
        t!("{} de {mes} de {}", dia.day(), dia.year())
    }
}

/// "12:41" (el día va en el separador).
fn hora(fecha: i64) -> String {
    Local.timestamp_opt(fecha, 0).single().map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

/// "Ana está escribiendo un mensaje...", "Ana y Pau están escribiendo..." o "Ana, Pau y 2 más…".
fn texto_escribiendo(nombres: &[&str], actividad: ChatActivity) -> String {
    match nombres {
        [] => String::new(),
        [uno] => {
            let que = match actividad {
                ChatActivity::Typing => t!("escribiendo un mensaje"),
                ChatActivity::RecordingVoice => t!("grabando una nota de voz"),
                ChatActivity::RecordingVideo => t!("grabando un vídeo"),
                ChatActivity::SendingPhoto => t!("enviando una foto"),
                ChatActivity::SendingVideo => t!("enviando un vídeo"),
                ChatActivity::SendingVoice => t!("enviando un audio"),
                ChatActivity::SendingFile => t!("enviando un archivo"),
                ChatActivity::ChoosingSticker => t!("eligiendo un sticker"),
            };
            t!("{uno} está {que}...")
        }
        [a, b] => t!("{a} y {b} están escribiendo..."),
        [a, b, resto @ ..] => t!("{a}, {b} y {} más están escribiendo...", resto.len()),
    }
}

/// Subtítulo de un grupo pequeño con todos sus participantes (`otros`: todos menos tú):
/// "6 participantes · Laura, Pedro, Sergio, Marta y 1 más", y la línea "y 2 más" de la columna
/// de imágenes (que muestra 6).
fn resumen_participantes(otros: &[&str]) -> (String, String) {
    const EN_SUBTITULO: usize = 4;
    let primeros: Vec<&str> =
        otros.iter().take(EN_SUBTITULO).map(|n| n.split_whitespace().next().unwrap_or(n)).collect();
    let mut subtitulo =
        if otros.is_empty() { t!("1 participante").to_string() } else { t!("{} participantes", otros.len() + 1) };
    if !primeros.is_empty() {
        subtitulo.push_str(" · ");
        subtitulo.push_str(&primeros.join(", "));
        if otros.len() > primeros.len() {
            subtitulo.push_str(&t!(" y {} más", otros.len() - primeros.len()));
        }
    }
    let mas = if otros.len() > EN_COLUMNA { t!("y {} más", otros.len() - EN_COLUMNA) } else { String::new() };
    (subtitulo, mas)
}

/// "2071", "25.227" (en español, el punto de miles a partir de cinco cifras).
fn miles(n: u32) -> String {
    let cifras = n.to_string();
    if cifras.len() < 5 {
        return cifras;
    }
    let mut texto = String::new();
    for (i, c) in cifras.chars().enumerate() {
        if i > 0 && (cifras.len() - i).is_multiple_of(3) {
            texto.push_str(zumby_i18n::punto_de_miles());
        }
        texto.push(c);
    }
    texto
}

/// Pie de la conversación y su candado (0: no se sabe; 1: de extremo a extremo; 2: hasta el
/// servidor). Saber si un chat va cifrado de extremo a extremo importa en cualquier servicio.
fn pie(cuenta: &str, servicio: &str, cifrado: Option<Encryption>) -> (String, i32) {
    match cifrado {
        Some(Encryption::EndToEnd) => (t!("Vía {cuenta} · cifrado de extremo a extremo"), 1),
        Some(Encryption::ClientServer) => {
            (t!("Vía {cuenta} · sin cifrado de extremo a extremo: {servicio} puede leer los mensajes"), 2)
        }
        None => (t!("Vía {cuenta}"), 0),
    }
}

fn subtitulo(tipo: ChatKind) -> &'static str {
    match tipo {
        ChatKind::Direct => "",
        ChatKind::Group => t!("Grupo"),
        ChatKind::Channel => t!("Canal"),
        ChatKind::Bot => t!("Bot"),
    }
}

/// Lo que se muestra de un contenido que aún no se dibuja (la multimedia llega en la fase 5).
/// Lo que la fila necesita de un mensaje con multimedia.
#[derive(Default)]
struct Multimedia {
    ancho: f32,
    alto: f32,
    redondo: bool,
    duracion: String,
    pie: Option<StyledText>,
    estado: String,
    onda: Vec<i32>,
    nombre: String,
}

/// Animaciones (GIF, MP4 sin sonido): hasta este tamaño se descargan y se animan en su hueco;
/// más grandes, se tratan como un vídeo.
const MAX_ANIMACION: u64 = 20 << 20;

/// Vídeos sin miniatura: hasta este tamaño se descargan para sacar un fotograma.
const MAX_VIDEO_PARA_MINIATURA: u64 = 20 << 20;

/// Ancho de las fotos de un canal: el de dentro de su tarjeta (`FilaMensaje`).
const ANCHO_PUBLICACION: f32 = 456.0;

/// Ancho del mosaico de un álbum en los demás chats.
const ANCHO_ALBUM: f32 = 340.0;

/// La foto de un mosaico, con lo que tiene ahora la fila de su mensaje.
fn foto_de(f: &Mensaje, x: f32, y: f32, ancho: f32, alto: f32) -> FotoAlbum {
    FotoAlbum {
        id: f.id.clone(),
        x,
        y,
        ancho,
        alto,
        imagen: f.imagen.clone(),
        hay_imagen: f.hay_imagen,
        necesita_medio: f.necesita_medio,
        video: f.tipo == TipoMensaje::Video,
        duracion: f.duracion.clone(),
        estado: f.estado_medio.clone(),
    }
}

/// Barras de la onda de una nota de voz.
const BARRAS_ONDA: usize = 32;

fn multimedia_de(contenido: &MessageContent) -> (TipoMensaje, Medio, Multimedia) {
    let fichero = |f: &MediaFile| Fichero { id: f.id.clone(), ruta: f.path.as_ref().map(PathBuf::from) };
    // La miniatura: ya descargada (ruta) o por descargar (id).
    let miniatura = |f: &MediaFile| match (&f.thumbnail, &f.thumbnail_id) {
        (Some(ruta), _) => Some(Fichero { id: String::new(), ruta: Some(PathBuf::from(ruta)) }),
        (None, Some(id)) => Some(Fichero { id: id.clone(), ruta: None }),
        _ => None,
    };
    let pie = |t: &FormattedText| {
        (!t.text.trim().is_empty()).then(|| {
            let t = &crate::emoticonos::mostrar(t);
            let md = crate::texto::para_mostrar(&a_markdown(t));
            StyledText::from_markdown(&md).unwrap_or_else(|_| StyledText::from_plain_text(&t.text))
        })
    };
    let mut datos = Multimedia::default();
    let (tipo, medio) = match contenido {
        MessageContent::Photo { file, caption } => {
            (datos.ancho, datos.alto) = encajar(file, 320.0, 260.0, (240.0, 180.0));
            datos.pie = pie(caption);
            let medio = Medio {
                tipo: TipoMedio::Foto,
                imagen: Some(fichero(file)),
                animacion: None,
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: 0,
            };
            (TipoMensaje::Foto, medio)
        }
        // Una animación (GIF de Telegram) se anima en su hueco si pesa poco; si no, es un vídeo.
        MessageContent::Video { file, caption, animation: true, .. }
            if file.size.is_none_or(|t| t <= MAX_ANIMACION) =>
        {
            (datos.ancho, datos.alto) = encajar(file, 320.0, 260.0, (256.0, 144.0));
            datos.pie = pie(caption);
            let medio = Medio {
                tipo: TipoMedio::Animacion,
                imagen: miniatura(file),
                animacion: Some(fichero(file)),
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: 0,
            };
            (TipoMensaje::Animacion, medio)
        }
        MessageContent::Video { file, caption, duration, round, .. } => {
            (datos.ancho, datos.alto) =
                if *round { (200.0, 200.0) } else { encajar(file, 320.0, 260.0, (256.0, 144.0)) };
            datos.redondo = *round;
            datos.duracion = duracion(*duration);
            datos.pie = pie(caption);
            // Sin miniatura, el fotograma se saca del propio vídeo si pesa poco (hay que bajarlo).
            let pequeno = file.size.is_some_and(|t| t <= MAX_VIDEO_PARA_MINIATURA) || file.path.is_some();
            let medio = Medio {
                tipo: TipoMedio::Video,
                imagen: miniatura(file).or_else(|| pequeno.then(|| fichero(file))),
                animacion: None,
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: 0,
            };
            (TipoMensaje::Video, medio)
        }
        MessageContent::Sticker { file, emoji } => {
            (datos.ancho, datos.alto) = encajar(file, 140.0, 140.0, (140.0, 140.0));
            let alternativo = emoji.clone().unwrap_or_else(|| "🏷️".into());
            // WebP, TGS y WebM se animan (un WebP fijo, se ve); del TGS y el WebM, la miniatura
            // mientras se descarga. El WebM necesita ffmpeg (`webm.rs`): sin él, la imagen fija.
            let webp = matches!(file.mime.as_deref(), None | Some("image/webp"));
            let tgs = file.mime.as_deref() == Some("application/x-tgsticker");
            let webm = file.mime.as_deref() == Some("video/webm") && crate::webm::ffmpeg().is_some();
            let imagen = if webp { None } else { miniatura(file) };
            if !webp && !tgs && !webm && imagen.is_none() {
                datos.estado = alternativo.clone();
            }
            let medio = Medio {
                tipo: TipoMedio::Sticker,
                imagen,
                animacion: (webp || tgs || webm).then(|| fichero(file)),
                fichero: fichero(file),
                alternativo,
                segundos: 0,
            };
            (TipoMensaje::Sticker, medio)
        }
        MessageContent::Voice { file, duration } => {
            datos.duracion = duracion(*duration);
            datos.onda = onda(file.waveform.as_deref());
            let medio = Medio {
                tipo: TipoMedio::Voz,
                imagen: None,
                animacion: None,
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: *duration,
            };
            (TipoMensaje::Voz, medio)
        }
        MessageContent::Audio { file, duration, title, caption } => {
            datos.nombre = title.clone().or_else(|| file.file_name.clone()).unwrap_or_else(|| t!("Audio").into());
            datos.duracion = duracion(*duration);
            datos.pie = pie(caption);
            let medio = Medio {
                tipo: TipoMedio::Audio,
                imagen: None,
                animacion: None,
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: *duration,
            };
            (TipoMensaje::Audio, medio)
        }
        MessageContent::Document { file, caption } => {
            datos.nombre = file.file_name.clone().unwrap_or_else(|| t!("Documento").into());
            datos.duracion = file.size.map(tamano).unwrap_or_default();
            datos.pie = pie(caption);
            // Un GIF que llega como fichero se anima como los demás.
            if es_gif(file) && file.size.is_none_or(|t| t <= MAX_ANIMACION) {
                (datos.ancho, datos.alto) = encajar(file, 320.0, 260.0, (240.0, 180.0));
                datos.nombre = String::new();
                datos.duracion = String::new();
                let medio = Medio {
                    tipo: TipoMedio::Animacion,
                    imagen: None,
                    animacion: Some(fichero(file)),
                    fichero: fichero(file),
                    alternativo: String::new(),
                    segundos: 0,
                };
                return (TipoMensaje::Animacion, medio, datos);
            }
            let audio = es_audio(file);
            let medio = Medio {
                tipo: if audio { TipoMedio::Audio } else { TipoMedio::Documento },
                imagen: None,
                animacion: None,
                fichero: fichero(file),
                alternativo: String::new(),
                segundos: 0,
            };
            (if audio { TipoMensaje::Audio } else { TipoMensaje::Documento }, medio)
        }
        MessageContent::Text { .. }
        | MessageContent::Poll(_)
        | MessageContent::Contact { .. }
        | MessageContent::Unsupported { .. } => {
            unreachable!("multimedia_de solo recibe multimedia")
        }
    };
    (tipo, medio, datos)
}

/// La tarjeta de un enlace, su imagen (si la hay) y el hueco para ella.
fn vista_previa(p: &LinkPreview) -> (Previa, Option<Medio>, Multimedia) {
    let corta = |t: &Option<String>, maximo: usize| -> String {
        let t = crate::texto::una_linea(t.as_deref().unwrap_or(""));
        if t.chars().count() > maximo { t.chars().take(maximo).chain(['…']).collect() } else { t }
    };
    let youtube = enlaces::youtube(&p.url).is_some();
    let mut sitio = corta(&p.site_name, 60);
    if sitio.is_empty() {
        sitio = enlaces::dominio(&p.url).to_string();
    }
    if youtube {
        sitio.push_str(t!(" · se carga al pulsar"));
    } else if p.video {
        sitio.push_str(t!(" · se abre en el navegador"));
    }
    let mut datos = Multimedia::default();
    if p.duration > 0 {
        datos.duracion = duracion(p.duration);
    }
    let grande = p.large && p.image.is_some();
    let medio = p.image.as_ref().map(|f| {
        (datos.ancho, datos.alto) = if grande {
            encajar(f, 320.0, 260.0, (320.0, 180.0))
        } else {
            // El hueco es de 64×64 y la imagen lo llena: 64 px es su lado corto.
            let proporcion = match (f.width, f.height) {
                (Some(a), Some(b)) if a > 0 && b > 0 => (a as f32 / b as f32).clamp(1.0 / 3.0, 3.0),
                _ => 16.0 / 9.0,
            };
            (64.0 * proporcion.max(1.0), 64.0 / proporcion.min(1.0))
        };
        let fichero = Fichero { id: f.id.clone(), ruta: f.path.as_ref().map(PathBuf::from) };
        Medio {
            tipo: TipoMedio::Enlace,
            imagen: Some(fichero.clone()),
            animacion: None,
            fichero,
            alternativo: String::new(),
            segundos: 0,
        }
    });
    let previa = Previa {
        hay: true,
        sitio: sitio.into(),
        titulo: corta(&p.title, 160).into(),
        texto: corta(&p.description, 240).into(),
        con_imagen: medio.is_some(),
        grande,
        video: p.video || youtube,
        youtube,
    };
    (previa, medio, datos)
}

/// Tamaño del hueco: las medidas del fichero encajadas en `max_ancho`×`max_alto` (o `defecto`
/// si no se conocen).
fn encajar(f: &MediaFile, max_ancho: f32, max_alto: f32, defecto: (f32, f32)) -> (f32, f32) {
    let (Some(ancho), Some(alto)) = (f.width, f.height) else { return defecto };
    if ancho == 0 || alto == 0 {
        return defecto;
    }
    let (ancho, alto) = (ancho as f32, alto as f32);
    let escala = (max_ancho / ancho).min(max_alto / alto).min(1.0);
    ((ancho * escala).round().max(48.0), (alto * escala).round().max(48.0))
}

/// "0:12", "3:05", "1:02:00".
/// Vacía si no se sabe (Signal no la manda).
fn duracion(segundos: u32) -> String {
    if segundos == 0 {
        return String::new();
    }
    let (h, m, s) = (segundos / 3600, segundos / 60 % 60, segundos % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Si un documento es un GIF (por su tipo o su extensión).
fn es_gif(file: &MediaFile) -> bool {
    let nombre = file.file_name.as_deref().or(file.path.as_deref()).unwrap_or("");
    file.mime.as_deref() == Some("image/gif") || nombre.to_lowercase().ends_with(".gif")
}

/// Si un documento es un audio que se puede reproducir (por su tipo o su extensión).
fn es_audio(file: &MediaFile) -> bool {
    let mime = file.mime.as_deref().unwrap_or("");
    let nombre = file.file_name.as_deref().or(file.path.as_deref()).unwrap_or("");
    let extension = Path::new(nombre).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    (mime.starts_with("audio/") && mime != "audio/midi")
        || crate::enviar::EXTENSIONES_AUDIO.contains(&extension.as_str())
}

/// "340 KB", "2,4 MB".
pub fn tamano(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)).replace('.', zumby_i18n::coma()),
        b => format!("{} KB", b.div_ceil(1024)),
    }
}

/// La onda del servicio (valores de 0 a 31) reducida a [`BARRAS_ONDA`] barras, en píxeles de
/// alto (de 2 a 24). Sin onda, una plana.
fn onda(valores: Option<&[u8]>) -> Vec<i32> {
    let Some(valores) = valores.filter(|v| !v.is_empty()) else { return vec![6; BARRAS_ONDA] };
    (0..BARRAS_ONDA)
        .map(|i| {
            let desde = i * valores.len() / BARRAS_ONDA;
            let hasta = ((i + 1) * valores.len() / BARRAS_ONDA).max(desde + 1).min(valores.len());
            let maximo = valores[desde..hasta].iter().copied().max().unwrap_or(0);
            2 + i32::from(maximo) * 22 / 31
        })
        .collect()
}

/// «Reenviado de Ana», encima del mensaje.
fn reenviado(de: Option<&str>) -> String {
    match de.map(crate::texto::una_linea).filter(|n| !n.is_empty()) {
        Some(nombre) => t!("Reenviado de {nombre}"),
        None => t!("Reenviado").into(),
    }
}

pub fn descripcion(contenido: &MessageContent) -> String {
    let (icono, nombre) = match contenido {
        MessageContent::Photo { .. } => ("📷", t!("Foto")),
        MessageContent::Video { animation: true, .. } => ("🎞️", "GIF"),
        MessageContent::Video { .. } => ("🎬", t!("Vídeo")),
        MessageContent::Voice { .. } => ("🎤", t!("Nota de voz")),
        MessageContent::Audio { .. } => ("🎵", t!("Audio")),
        MessageContent::Document { .. } => ("📄", t!("Documento")),
        MessageContent::Sticker { .. } => ("🏷️", t!("Sticker")),
        MessageContent::Poll(_) => ("📊", t!("Encuesta")),
        MessageContent::Contact { .. } => ("👤", t!("Contacto")),
        MessageContent::Unsupported { description } => return t!("Mensaje no compatible: {e}", e = description),
        MessageContent::Text { text, .. } => return text.text.clone(),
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
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(*c, '\u{FE0F}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
        })
        .collect();
    (1..=3).contains(&visibles.len()) && visibles.iter().all(|c| !c.is_ascii() && !c.is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huecos_duraciones_y_ondas() {
        let f = |w, h| MediaFile { width: Some(w), height: Some(h), ..MediaFile::default() };
        // Se encaja sin agrandar y manteniendo la proporción.
        assert_eq!(encajar(&f(1280, 720), 320.0, 260.0, (1.0, 1.0)), (320.0, 180.0));
        assert_eq!(encajar(&f(720, 1280), 320.0, 260.0, (1.0, 1.0)), (146.0, 260.0));
        assert_eq!(encajar(&f(100, 80), 320.0, 260.0, (1.0, 1.0)), (100.0, 80.0));
        assert_eq!(encajar(&MediaFile::default(), 320.0, 260.0, (256.0, 144.0)), (256.0, 144.0));
        assert_eq!(duracion(3), "0:03");
        assert_eq!(duracion(185), "3:05");
        assert_eq!(duracion(3720), "1:02:00");
        assert_eq!(tamano(245_760), "240 KB");
        assert_eq!(tamano(2_516_582), "2,4 MB");
        let o = onda(Some(&[0, 31, 31, 0]));
        assert_eq!(o.len(), BARRAS_ONDA);
        assert_eq!((o[0], *o.iter().max().unwrap()), (2, 24));
        assert_eq!(onda(None), vec![6; BARRAS_ONDA]);
    }

    #[test]
    fn vistas_previas_de_enlaces() {
        let imagen = |w, h| Some(MediaFile { width: Some(w), height: Some(h), ..MediaFile::default() });
        let p = LinkPreview {
            url: "https://www.ejemplo.dev/a".into(),
            title: Some("Un\ntítulo".into()),
            description: Some("x".repeat(500)),
            image: imagen(1280, 640),
            ..LinkPreview::default()
        };
        // Pequeña: el lado corto llena los 64 px.
        let (v, medio, datos) = vista_previa(&p);
        assert_eq!((v.sitio.as_str(), v.titulo.as_str()), ("ejemplo.dev", "Un título"));
        assert_eq!(v.texto.chars().count(), 241);
        assert!(!v.grande && !v.video && medio.is_some());
        assert_eq!((datos.ancho, datos.alto), (128.0, 64.0));

        let yt = LinkPreview {
            url: "https://youtu.be/M7lc1UVf-VE".into(),
            site_name: Some("YouTube".into()),
            large: true,
            duration: 728,
            ..p.clone()
        };
        let (v, _, datos) = vista_previa(&yt);
        assert!(v.youtube && v.video && v.grande);
        assert_eq!((v.sitio.as_str(), datos.duracion.as_str()), ("YouTube · se carga al pulsar", "12:08"));
        assert_eq!((datos.ancho, datos.alto), (320.0, 160.0));

        // Sin imagen no puede ir en grande.
        let (v, medio, _) = vista_previa(&LinkPreview { image: None, ..yt });
        assert!(!v.grande && !v.con_imagen && medio.is_none());
    }

    #[test]
    fn dias_escritores_y_participantes() {
        let hoy = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let a_las =
            |d: chrono::NaiveDate| Local.from_local_datetime(&d.and_hms_opt(12, 0, 0).unwrap()).unwrap().timestamp();
        assert_eq!(nombre_dia(a_las(hoy), hoy), "Hoy");
        assert_eq!(nombre_dia(a_las(hoy.pred_opt().unwrap()), hoy), "Ayer");
        assert_eq!(
            nombre_dia(a_las(chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap()), hoy),
            "lunes, 14 de diciembre"
        );
        assert_eq!(nombre_dia(a_las(chrono::NaiveDate::from_ymd_opt(2025, 3, 2).unwrap()), hoy), "2 de marzo de 2025");

        assert_eq!(texto_escribiendo(&[], ChatActivity::Typing), "");
        assert_eq!(texto_escribiendo(&["Ana"], ChatActivity::Typing), "Ana está escribiendo un mensaje...");
        assert_eq!(texto_escribiendo(&["Bot"], ChatActivity::SendingVideo), "Bot está enviando un vídeo...");
        assert_eq!(texto_escribiendo(&["Laura", "Pedro"], ChatActivity::Typing), "Laura y Pedro están escribiendo...");
        assert_eq!(texto_escribiendo(&["A", "B", "C", "D"], ChatActivity::Typing), "A, B y 2 más están escribiendo...");

        // Como en el mockup: 6 participantes (tú incluido), se nombran 4.
        let otros = ["Laura Martín", "Pedro Sanz", "Sergio Vidal", "Marta Ruiz", "Eva Gil"];
        assert_eq!(
            resumen_participantes(&otros),
            ("6 participantes · Laura, Pedro, Sergio, Marta y 1 más".into(), String::new())
        );
        let diez = ["A", "B", "C", "D", "E", "F", "G", "H", "I"];
        assert_eq!(resumen_participantes(&diez), ("10 participantes · A, B, C, D y 5 más".into(), "y 3 más".into()));
        assert_eq!(resumen_participantes(&[]).0, "1 participante");

        assert_eq!(miles(2071), "2071");
        assert_eq!(miles(25227), "25.227");
        assert_eq!(miles(1234567), "1.234.567");

        assert_eq!(pie("Telegram", "Telegram", Some(Encryption::EndToEnd)).1, 1);
        assert_eq!(
            pie("Telegram 2", "Telegram", Some(Encryption::ClientServer)).0,
            "Vía Telegram 2 · sin cifrado de extremo a extremo: Telegram puede leer los mensajes"
        );
        assert_eq!(pie("Telegram", "Telegram", None), ("Vía Telegram".into(), 0));
    }

    #[test]
    fn iniciales_y_cabeceras() {
        assert_eq!(iniciales("Ana García"), "AG");
        assert_eq!(iniciales("Mamá"), "M");
        assert_eq!(iniciales("Equipo Backend de Zumby"), "EB");
        let fila = |autor: &str, fecha| InfoFila {
            id: String::new(),
            autor: autor.into(),
            nombre: String::new(),
            pie: String::new(),
            fecha,
            sistema: false,
            medio: None,
            enlace: None,
            album: None,
            medidas: (0.0, 0.0),
            hueco: (0.0, 0.0),
        };
        assert!(lleva_cabecera(None, &fila("ana", 0)));
        assert!(!lleva_cabecera(Some(&fila("ana", 0)), &fila("ana", 60)));
        assert!(lleva_cabecera(Some(&fila("ana", 0)), &fila("yo", 60)));
        assert!(lleva_cabecera(Some(&fila("ana", 0)), &fila("ana", 3600)));
    }
}
