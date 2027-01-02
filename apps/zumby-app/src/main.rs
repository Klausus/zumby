//! `zumby-app`: la interfaz nativa (Slint).
//!
//! Arranca el núcleo con las cuentas de `<datos>/cuentas.json` (al desarrollar, por defecto la de
//! pruebas, `zumby-mod-fake`), muestra la lista de chats y abre una ventana de conversación por
//! chat (modo clásico, §5) con doble clic. El botón de la persona añade una cuenta de Telegram
//! y abre la ventana del QR; el de los deslizadores abre Ajustes.
//!
//! Uso: `cargo run --release -p zumby-app -- [opciones]`
//!   --render cpu|gpu      cpu: renderizador por software (menos RAM)
//!                         gpu: aceleración gráfica con OpenGL (más RAM, menos CPU)
//!                         (por defecto, el de Ajustes › Rendimiento)
//!   --datos RUTA          carpeta de datos (por defecto, datos-dev/app en el repositorio o
//!                         la carpeta de datos del sistema)
//!   --llavero             guarda la clave de cifrado en el llavero del sistema también al
//!                         desarrollar (por defecto, al desarrollar va en un fichero de la carpeta
//!                         de datos: con firma ad hoc, macOS pediría permiso tras cada compilación)
//!   --mensajes-cada S     el módulo de pruebas manda un mensaje cada S s (0: nunca; 45 por defecto)
//!   --abrir CHATS         abre esas conversaciones al arrancar (p. ej. 1 o 1,2,3,4,5)
//!   --captura RUTA.png    guarda una captura de la conversación abierta con --abrir y sale
//!   --subir               (con --captura) sube cerca del principio y carga la página anterior; guarda
//!                         también RUTA-antes.png para comparar
//!   --enviar TEXTO        (con --abrir) envía TEXTO al abrir; la captura se hace a los 6 s
//!   --adjuntar RUTAS      (con --abrir) prepara esos ficheros (separados por comas) para enviar;
//!                         con --enviar, los envía con TEXTO como pie
//!   --simular-grabacion   (con --abrir) pone la interfaz en «grabando» sin abrir el micrófono
//!   --espera MS           (con --captura) espera MS milisegundos antes de capturar (por defecto, 1 s)
//!   --alto PX             (con --abrir) alto de la ventana de conversación, para capturar más
//!   --pulsar ID           (con --abrir) pulsa el mensaje ID (reproduce la nota, abre el vídeo…)
//!   --responder ID        (con --abrir) como «Responder» en el mensaje ID (con --enviar, lo envía)
//!   --accion canal:QUE    (con --abrir 7) «silenciar», «compartir», «dejar» (el diálogo) o «dejar-ya» (también en un grupo)
//!   --estados CHAT        abre los estados de CHAT de la primera cuenta que los tenga («», solo la ventana).
//!                         Con `--accion estados:siguiente|pausar|reaccionar|responder`; con --captura, la guarda
//!                         También `publicar=RUTA` (y `publicar-ya`), `mio`, `quien`, `mas`, `eliminar`, `eliminar-ya` y `ocultar`
//!   --pestana N           pestaña de la lista (0 contactos, 1 estados, 2 canales)
//!   --descubrir TEXTO     abre «Descubrir canales» y busca TEXTO («», los recomendados). Con
//!                         `--accion descubrir:ver` abre el primero, y con `descubrir:seguir` lo
//!                         sigue (`descubrir:ver-y-seguir`, las dos cosas); con `descubrir:publicaciones`,
//!                         busca en las publicaciones (`descubrir:ver-publicacion`, y abre la primera); con --captura, la guarda (y la del canal, `RUTA-canal.png`)
//!   --accion perfil:TEXTO cambia el mensaje personal, también en los servicios
//!   --accion lista:QUE    «imagenes» (en lugar de iconos), «abrir=CUENTA/CHAT» (a los 3 s) o «silenciar=CUENTA/CHAT» (o CHAT:SEGUNDOS), separados por «+»; con --captura-lista
//!   --accion buscar:TEXTO+QUE  busca en los mensajes desde la lista; después, cada 1,2 s, «servicio»
//!                         (pregunta también al servicio), «abrir» o «abrir-servicio» (el primero)
//!   --accion en-chat:TEXTO+QUE  (con --abrir) lo mismo en la conversación: «anterior», «siguiente»,
//!                         «servicio», «bajar» (la rueda, hasta lo último) o «final»
//!   --accion formulario:QUE  (con --abrir) «encuesta», «contacto» o, para enviarlos, «encuesta-ya» y «contacto-ya»
//!   --accion ID:QUE       (con --abrir) «editar», «eliminar» o «citado» (ir al mensaje al que
//!                         responde) en el mensaje ID (o «ultimo»); con --enviar, guarda
//!                         la edición; con --borrar todos|mi, confirma el borrado; con
//!                         --reaccion EMOJI (y «reaccionar»), elige esa reacción
//!   --formato TIPO        (con --abrir) escribe un texto, selecciona una palabra y pulsa ese botón
//!                         de la barra de formato («negrita», «enlace»…)
//!   --emojis TEXTO        (con --abrir) abre el selector de emojis y busca TEXTO («», sin buscar)
//!   --escribir TEXTO      (con --abrir) deja TEXTO en el cuadro, sin enviarlo («/», los comandos)
//!   --boton ID:F:C        (con --abrir) pulsa el botón de la fila F y columna C del mensaje ID
//!                         (o «ultimo»); con @MS detrás, a los MS milisegundos. Con
//!                         «encontrado» como ID, envía el resultado F de la búsqueda, y
//!                         con «elegir», se mueve a él. Varios, separados por comas
//!   --maximizar           (con --abrir) maximiza la conversación y la restaura, y dice su
//!                         posición y tamaño en cada paso
//!   --rueda N             (con --abrir) mueve la rueda del ratón N veces hacia arriba sobre la
//!                         lista (como el usuario, cada 40 ms) y dice dónde se queda
//!   --captura-lista RUTA.png  guarda una captura de la lista de chats (o de la ventana lite) a los
//!                         8 s y sale
//!   --anadir-telegram     como pulsar «+ Telegram»; con --captura, guarda la ventana del QR a los 8 s
//!   --anadir SERVICIO     igual, con otro servicio (telegram, signal o pruebas)
//!   --vincular-numero TEL (con --anadir) pasa a «Usar número» y, si TEL no está vacío, lo manda
//!   --salir-tras S        sale a los S segundos (para medir)
//!
//!   --modo lite|clasico   arranca en ese modo de ventanas (sin guardarlo)
//!   --ajustes N           abre Ajustes en la sección N (0 General … 5 Privacidad); con
//!                         --captura, la guarda a los 3 s y sale
//!
//! `SLINT_BACKEND` tiene prioridad sobre `--render`. `ZUMBY_RECURSOS` indica dónde están la
//! fuente de emojis y el diccionario (por defecto, `datos-dev/descargas` en el repositorio).
use zumby_i18n::t;

slint::include_modules!();

mod actualizar;
mod ajustes;
mod albumes;
mod animacion;
mod avisos;
mod bandeja;
mod bienvenida;
mod bots;
mod busqueda;
mod canales;
mod compartir;
mod conversacion;
mod corrector;
mod cuentas;
mod descubrir;
mod emojis;
mod emoticonos;
mod encuestas;
mod enlaces;
mod enviar;
mod estado_texto;
mod formato;
mod formularios;
mod fotograma;
mod fotos;
mod fuente_emojis;
mod grabar;
mod historias;
mod importar_paquete;
mod lista;
mod lite;
mod lottie;
mod markdown;
mod medios;
mod miniapps;
mod paquetes;
mod perfil;
mod presencia;
mod procesos;
mod publicar;
mod sistema;
mod sonido;
mod sonidos;
#[cfg(target_os = "macos")]
mod sustituir;
mod texto;
mod video;
mod vincular;
mod visor;
mod webm;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::{Color, ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use zumby_core::clave::Clave;
use zumby_core::nucleo::{Aviso, EstadoLogin, Nucleo};
use zumby_core::protocolo::{ChatKind, ChatMessage, HistorySyncEvent};
use zumby_core::supervisor::EstadoCuenta;

use conversacion::Conversacion;
use cuentas::{CuentaGuardada, Servicio};
use vincular::Vinculacion;

/// La cuenta de pruebas (la que usan las opciones de prueba: --abrir, --enviar…).
const CUENTA_PRUEBAS: &str = "fake-1";

struct Opciones {
    /// Si no se da, el de las preferencias.
    render_gpu: Option<bool>,
    datos: Option<PathBuf>,
    llavero: bool,
    mensajes_cada: u64,
    abrir: Option<String>,
    alto: Option<f32>,
    pulsar: Option<String>,
    responder: Option<String>,
    accion: Option<String>,
    formato: Option<String>,
    emojis: Option<String>,
    escribir: Option<String>,
    boton: Option<String>,
    /// Importa un paquete de emojis al arrancar, sin el diálogo.
    importar_paquete: Option<PathBuf>,
    borrar: Option<String>,
    reaccion: Option<String>,
    rueda: Option<u32>,
    maximizar: bool,
    captura: Option<PathBuf>,
    espera: Option<u64>,
    modo: Option<String>,
    idioma: Option<String>,
    adjuntar: Option<String>,
    simular_grabacion: bool,
    subir: bool,
    anadir: Option<Servicio>,
    vincular_numero: Option<String>,
    captura_lista: Option<PathBuf>,
    /// Una captura de cada ventana abierta, en esa carpeta (tras `--espera`), y sale.
    capturas: Option<PathBuf>,
    botones_mac: Option<bool>,
    enviar: Option<String>,
    salir_tras: Option<u64>,
    /// "zumby", "sistema" o "ninguno" (para probar; se elegirá en Ajustes).
    avisos: Option<String>,
    ajustes: Option<i32>,
    descubrir: Option<String>,
    pestana: Option<i32>,
    estados: Option<String>,
}

fn opciones() -> Opciones {
    let mut o = Opciones {
        render_gpu: None,
        datos: None,
        llavero: false,
        mensajes_cada: 45,
        abrir: None,
        alto: None,
        pulsar: None,
        responder: None,
        accion: None,
        formato: None,
        importar_paquete: None,
        emojis: None,
        escribir: None,
        boton: None,
        borrar: None,
        reaccion: None,
        rueda: None,
        maximizar: false,
        captura: None,
        espera: None,
        modo: None,
        idioma: None,
        adjuntar: None,
        simular_grabacion: false,
        subir: false,
        anadir: None,
        vincular_numero: None,
        captura_lista: None,
        capturas: None,
        botones_mac: None,
        enviar: None,
        salir_tras: None,
        avisos: None,
        ajustes: None,
        descubrir: None,
        pestana: None,
        estados: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--render" => o.render_gpu = Some(args.next().as_deref() == Some("gpu")),
            "--datos" => o.datos = args.next().map(PathBuf::from),
            "--llavero" => o.llavero = true,
            "--mensajes-cada" => o.mensajes_cada = args.next().and_then(|s| s.parse().ok()).unwrap_or(45),
            "--abrir" => o.abrir = args.next(),
            "--adjuntar" => o.adjuntar = args.next(),
            "--simular-grabacion" => o.simular_grabacion = true,
            "--alto" => o.alto = args.next().and_then(|a| a.parse().ok()),
            "--pulsar" => o.pulsar = args.next(),
            "--responder" => o.responder = args.next(),
            "--accion" => o.accion = args.next(),
            "--formato" => o.formato = args.next(),
            "--emojis" => o.emojis = args.next(),
            "--escribir" => o.escribir = args.next(),
            "--boton" => o.boton = args.next(),
            "--importar-paquete" => o.importar_paquete = args.next().map(PathBuf::from),
            "--borrar" => o.borrar = args.next(),
            "--reaccion" => o.reaccion = args.next(),
            "--rueda" => o.rueda = args.next().and_then(|n| n.parse().ok()),
            "--maximizar" => o.maximizar = true,
            "--captura" => o.captura = args.next().map(PathBuf::from),
            "--espera" => o.espera = args.next().and_then(|s| s.parse().ok()),
            "--subir" => o.subir = true,
            "--anadir-telegram" => o.anadir = Some(Servicio::Telegram),
            "--anadir" => {
                o.anadir = args.next().and_then(|s| Servicio::de_clave(&s)).or(Some(Servicio::Telegram));
            }
            "--vincular-numero" => o.vincular_numero = args.next(),
            "--captura-lista" => o.captura_lista = args.next().map(PathBuf::from),
            "--capturas" => o.capturas = args.next().map(PathBuf::from),
            "--botones" => o.botones_mac = Some(args.next().as_deref() == Some("mac")),
            "--enviar" => o.enviar = args.next(),
            "--avisos" => o.avisos = args.next(),
            "--modo" => o.modo = args.next(),
            "--idioma" => o.idioma = args.next(),
            "--ajustes" => o.ajustes = args.next().and_then(|s| s.parse().ok()),
            "--pestana" => o.pestana = args.next().and_then(|n| n.parse().ok()),
            "--estados" => o.estados = args.next(),
            "--descubrir" => o.descubrir = args.next(),
            "--salir-tras" => o.salir_tras = args.next().and_then(|s| s.parse().ok()),
            // Sin arrancar: con una opción mal escrita se abriría con los datos de siempre.
            otro => {
                eprintln!("[zumby] opción desconocida: {otro}");
                std::process::exit(2);
            }
        }
    }
    o
}

/// El estado de la app. Vive en el hilo de la interfaz.
pub struct App {
    /// «Reiniciar y actualizar»: la app de ahora y la nueva. Se cambian al cerrar (`sustituir.rs`).
    relevo: RefCell<Option<(PathBuf, PathBuf)>>,
    pub nucleo: Nucleo,
    principal: MainWindow,
    conversaciones: RefCell<HashMap<(String, String), Rc<Conversacion>>>,
    /// Ventanas abiertas en total (para escalonarlas).
    abiertas: Cell<usize>,
    corrector: mpsc::Sender<PeticionCorrector>,
    pub sonido: sonido::Sonido,
    /// En Wayland no se puede mover la ventana: tiembla el contenido (§8).
    pub temblor_contenido: bool,
    /// Cómo está cada cuenta (barra de módulos y resumen del perfil).
    estados: RefCell<HashMap<String, EstadoVisible>>,
    /// Por dónde va el historial que manda el móvil al vincular: (cuenta, texto).
    historial_movil: RefCell<Option<(String, String)>>,
    reloj_historial: Timer,
    pub miniapps: miniapps::MiniApps,
    pub busqueda: busqueda::Busqueda,
    /// Nombre propio en cada cuenta (llega al vincular).
    nombres: RefCell<HashMap<String, String>>,
    /// Tu foto en cada cuenta que la tiene (id de fichero).
    fotos_propias: RefCell<HashMap<String, String>>,
    prefs: RefCell<lista::Preferencias>,
    vista: RefCell<lista::Vista>,
    filas: Rc<VecModel<FilaLista>>,
    /// Espera para guardar el mensaje personal mientras se escribe.
    guardar_prefs: Timer,
    /// Se ha tocado y aún no se ha mandado a los servicios (`perfil.rs`).
    mensaje_pendiente: Cell<bool>,
    /// El de cada cuenta antes de cambiarlo.
    sobre_mi_antes: RefCell<BTreeMap<String, String>>,
    datos: PathBuf,
    mensajes_cada: u64,
    guardadas: RefCell<Vec<CuentaGuardada>>,
    /// Ventanas del QR abiertas, por cuenta.
    vinculaciones: RefCell<HashMap<String, Rc<Vinculacion>>>,
    /// La bienvenida, mientras está abierta (no hay ninguna otra ventana).
    bienvenida: RefCell<Option<VentanaBienvenida>>,
    /// Hilo que decodifica las imágenes de los mensajes.
    pub imagenes: mpsc::Sender<medios::Peticion>,
    /// Nota de voz que suena: (cuenta, chat, mensaje). El reloj pinta su progreso.
    nota: RefCell<Option<(String, String, String)>>,
    reloj_nota: Timer,
    /// Avisos de mensajes nuevos en la esquina.
    pub avisos: avisos::Avisos,
    /// Forma de avisar elegida con `--avisos` (si no, la de las preferencias).
    forma_avisos: Option<avisos::Forma>,
    /// La ventana de Ajustes, si está abierta.
    ajustes: RefCell<Option<Rc<ajustes::Ajustes>>>,
    paquetes: RefCell<paquetes::Paquetes>,
    importando_paquete: Cell<bool>,
    /// El renderizado con el que ha arrancado ("cpu" o "gpu"): cambiarlo pide reiniciar.
    render_actual: String,
    /// La clave de cifrado está en un fichero (al desarrollar) y no en el llavero.
    clave_en_fichero: bool,
    /// Datos de desarrollo (`datos-dev`): se ofrece el módulo de pruebas al añadir cuentas.
    desarrollo: bool,
    /// La ventana del modo lite, si es el modo elegido (§5).
    lite: RefCell<Option<Rc<lite::Lite>>>,
    /// El visor de fotos, si está abierto.
    pub visor: RefCell<Option<Rc<visor::Visor>>>,
    /// La ventana de buscar canales, si está abierta.
    pub descubrir: RefCell<Option<Rc<descubrir::Descubrir>>>,
    pub historias: historias::Historias,
    /// Presencia de los contactos (no se guarda: llega de los módulos al conectar).
    pub presencias: RefCell<lista::Presencias>,
    /// Junta los avisos de presencia (al conectar llegan cientos) en un solo repintado de la lista.
    repintar_lista: Timer,
    /// Cada 30 s: los «en línea» caducan y el «Visto hace 5 min» cambia.
    reloj_presencia: Timer,
    /// El icono de la barra de menús, si está puesto.
    bandeja: RefCell<Option<IconoBandeja>>,
    /// El número del Dock que se ha puesto (sin leer).
    contador: Cell<u64>,
    /// Chats en línea la última vez que se pintó la lista (para repintarla solo si cambian).
    en_linea_pintados: RefCell<std::collections::HashSet<(String, String)>>,
}

/// En Wayland las apps no pueden colocar ni mover sus ventanas (§8, §15).
pub fn es_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

thread_local! {
    /// Los avisos del núcleo llegan desde otro hilo y se atienden aquí, en el de la interfaz.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Cómo se ve cada cuenta en la barra de módulos.
#[derive(Clone, Debug, PartialEq)]
enum EstadoVisible {
    Conectando,
    Conectada,
    SinVincular,
    Reconectando(String),
    /// Detenida tras demasiados fallos.
    Pausada(String),
    /// En pausa porque lo ha pedido el usuario (o su servicio está desactivado).
    EnPausa,
    Parada,
}
fn texto_historial(estado: &HistorySyncEvent) -> String {
    let mensajes = |n: u32| if n == 1 { t!("1 mensaje").to_string() } else { t!("{n} mensajes") };
    match estado {
        HistorySyncEvent::Waiting => t!("el móvil prepara el historial…").into(),
        HistorySyncEvent::Downloading { percent: Some(n) } => t!("bajando el historial… {n} %"),
        HistorySyncEvent::Downloading { percent: None } => t!("bajando el historial…").into(),
        HistorySyncEvent::Importing { messages: 0 } => t!("guardando el historial…").into(),
        HistorySyncEvent::Importing { messages } => t!("guardando el historial… {}", mensajes(*messages)),
        HistorySyncEvent::Done { messages: 0 } => t!("el historial ya estaba al día").into(),
        HistorySyncEvent::Done { messages } => t!("historial listo, {}", mensajes(*messages)),
        HistorySyncEvent::Declined => t!("el móvil no manda el historial").into(),
        HistorySyncEvent::Failed { reason } => t!("no llegó el historial ({e})", e = reason),
    }
}

/// Los callbacks de la lista de contactos.
fn conectar_principal(app: &Rc<App>) {
    let p = &app.principal;
    p.set_filas(ModelRc::from(app.filas.clone()));
    let con = {
        let debil = Rc::downgrade(app);
        move |f: &dyn Fn(&Rc<App>)| {
            if let Some(app) = debil.upgrade() {
                f(&app);
            }
        }
    };
    let con = Rc::new(con);
    p.on_arrastrar({
        let con = con.clone();
        move || con(&|app| arrastrar(app.principal.window()))
    });
    p.on_minimizar({
        let con = con.clone();
        move || con(&|app| app.principal.window().set_minimized(true))
    });
    p.on_maximizar({
        let con = con.clone();
        move || con(&|app| alternar_maximizada(app.principal.window()))
    });
    p.on_cerrar({
        let con = con.clone();
        move || con(&|app| app.cerrar_lista())
    });
    p.window().on_close_requested({
        let con = con.clone();
        move || {
            con(&|app| app.cerrar_lista());
            slint::CloseRequestResponse::HideWindow
        }
    });
    p.on_abrir({
        let con = con.clone();
        move |cuenta, chat| {
            con(&|app| {
                app.seleccionar(&cuenta, &chat);
                app.abrir_conversacion(&cuenta, &chat);
            })
        }
    });
    p.on_seleccionar({
        let con = con.clone();
        move |cuenta, chat| con(&|app| app.seleccionar(&cuenta, &chat))
    });
    p.on_cambiar_pestana({
        let con = con.clone();
        move |pestana| {
            con(&|app| {
                app.vista.borrow_mut().pestana = pestana;
                app.principal.set_pestana(pestana);
                app.refrescar_chats();
                app.busqueda.pintar(app);
            })
        }
    });
    p.on_buscar({
        let con = con.clone();
        move |texto| {
            con(&|app| {
                app.vista.borrow_mut().busqueda = texto.to_string();
                app.refrescar_chats();
                app.busqueda.cambia(app, &texto);
            })
        }
    });
    p.set_resultados(app.busqueda.modelo());
    p.on_pulsar_resultado({
        let con = con.clone();
        move |i| con(&|app| app.busqueda.pulsar(app, i as usize))
    });
    p.on_filtrar({
        let con = con.clone();
        move |cuenta| {
            con(&|app| {
                app.vista.borrow_mut().filtro = (!cuenta.is_empty()).then(|| cuenta.to_string());
                app.refrescar_chats();
                app.busqueda.pintar(app);
            })
        }
    });
    p.on_plegar({
        let con = con.clone();
        move |seccion| {
            con(&|app| {
                app.prefs.borrow_mut().alternar_plegada(&seccion);
                app.guardar_preferencias();
                app.refrescar_chats();
            })
        }
    });
    p.on_favorito({
        let con = con.clone();
        move |cuenta, chat| {
            con(&|app| {
                app.prefs.borrow_mut().alternar_favorito(&cuenta, &chat);
                app.guardar_preferencias();
                app.refrescar_chats();
            })
        }
    });
    p.on_silenciar({
        let con = con.clone();
        move |cuenta, chat, segundos| {
            con(&|app| {
                let (si, cuanto) = lista::silencio(segundos);
                app.nucleo.silenciar(&cuenta, &chat, si, cuanto);
            })
        }
    });
    p.on_cambiar_estado({
        let con = con.clone();
        move |estado| con(&|app| app.poner_estado(&estado))
    });
    p.on_mensaje_personal_editado({
        let con = con.clone();
        move |texto| {
            con(&|app| {
                app.prefs.borrow_mut().mensaje_personal = texto.to_string();
                app.mensaje_pendiente.set(true);
                app.guardar_prefs.start(TimerMode::SingleShot, Duration::from_millis(800), || {
                    if let Some(app) = APP.with(|a| a.borrow().clone()) {
                        app.guardar_preferencias();
                    }
                });
            })
        }
    });
    p.on_mensaje_personal_escrito({
        let con = con.clone();
        move || con(&|app| perfil::mensaje_escrito(app))
    });
    p.window().on_winit_window_event({
        let con = con.clone();
        move |_, evento| {
            if perfil::anotar(evento) {
                con(&|app| perfil::poner_en_linea(app));
            }
            slint::winit_030::EventResult::Propagate
        }
    });
    p.on_anadir_cuenta({
        let con = con.clone();
        move || con(&|app| app.anadir_cuenta(Servicio::Telegram))
    });
    p.on_ajustes({
        let con = con.clone();
        move || con(&|app| app.abrir_ajustes(None))
    });
    p.on_publicar_estado({
        let con = con.clone();
        move || con(&|app| historias::publicar(app))
    });
    p.on_abrir_estado({
        let con = con.clone();
        move |cuenta, chat| con(&|app| historias::abrir(app, Some((&cuenta, &chat))))
    });
    p.on_plegar_estados({
        let con = con.clone();
        move || con(&|app| historias::plegar(app))
    });
    p.on_descubrir({
        let con = con.clone();
        move |texto| con(&|app| descubrir::abrir(app, &texto))
    });
    p.on_modulo({
        let con = con.clone();
        move |cuenta| con(&|app| app.pulsar_modulo(&cuenta))
    });
    p.on_modo_lite({
        let con = con.clone();
        move || con(&|app| app.cambiar_modo("lite"))
    });
}

/// La de esta app. En las pruebas de las actualizaciones se elige al compilar.
pub const VERSION: &str = match option_env!("ZUMBY_VERSION_PRUEBA") {
    Some(v) if cfg!(feature = "actualizar-pruebas") => v,
    _ => env!("CARGO_PKG_VERSION"),
};

/// Una sola copia de la app por carpeta de datos: dos a la vez usarían la misma sesión de cada
/// servicio y se quitarían la conexión la una a la otra. El bloqueo dura lo que el fichero abierto
/// (también se suelta si la app se cae). Si no se puede crear el fichero, se sigue sin él.
fn reservar(datos: &Path) -> Option<Option<std::fs::File>> {
    let _ = std::fs::create_dir_all(datos);
    let Ok(f) = std::fs::File::create(datos.join("abierta.lock")) else { return Some(None) };
    match f.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => None,
        _ => Some(Some(f)),
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    #[cfg(target_os = "macos")]
    if sustituir::atender_orden() {
        return Ok(());
    }
    if sistema::DISTRIBUIDA && sistema::en_paquete() {
        sistema::registrar_en_fichero();
    }
    let op = opciones();
    let (datos, desarrollo) = match &op.datos {
        Some(d) => (d.clone(), true),
        None => carpeta_datos(),
    };
    eprintln!("[zumby] datos en {}", datos.display());
    let Some(unica) = reservar(&datos) else {
        eprintln!("[zumby] ya hay otra copia de Zumby abierta con esos datos");
        std::process::exit(1);
    };
    let prefs = lista::Preferencias::cargar(&datos);
    emoticonos::ajustar(&prefs);
    paquetes::BOTONES_MAC.set(op.botones_mac.unwrap_or_else(|| prefs.botones_mac()));
    let idioma = op.idioma.clone().unwrap_or_else(|| prefs.idioma.clone());
    zumby_i18n::poner(idioma_elegido(&idioma));

    // Renderizado elegido por el usuario (§2). Se decide antes de crear ninguna ventana.
    let gpu = op.render_gpu.unwrap_or(prefs.render == "gpu");
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let renderizador = if gpu { "femtovg" } else { "software" };
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name(renderizador.into())
            .with_winit_window_attributes_hook(avisos::atributos)
            .select()?;
    }

    let recursos = carpeta_recursos();
    let paquetes = paquetes::Paquetes::cargar(&datos, &recursos);
    paquetes.aplicar(&prefs);
    let corrector = hilo_corrector(recursos.clone());

    // La clave que cifra las bases (§3): del llavero, salvo al desarrollar.
    let clave = if desarrollo && !op.llavero {
        Clave::de_fichero(&datos.join("clave-dev"))
    } else {
        Clave::del_llavero(&datos, VERSION)
    }
    .map_err(|e| t!("no se pudo obtener la clave de cifrado: {e}"))?;
    let guardadas = cuentas::cargar(&datos, desarrollo);
    let descripciones = guardadas
        .iter()
        .map(|c| {
            let desactivado = prefs.servicios_desactivados.contains(c.servicio.clave());
            cuentas::descripcion(c, &carpeta_binarios(), op.mensajes_cada, desactivado)
        })
        .collect();
    let nucleo = Nucleo::arrancar(&datos, &clave, descripciones, |aviso| {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.atender(aviso);
            }
        });
    })?;

    // Una versión que cambia las bases y se cae, para probar la vuelta atrás.
    #[cfg(feature = "actualizar-pruebas")]
    if option_env!("ZUMBY_ROMPER_PRUEBA").is_some() {
        for c in std::fs::read_dir(datos.join("cuentas"))?.flatten() {
            let base = c.path().join("zumby.sqlite");
            zumby_core::almacen::Almacen::abrir(&base, &clave)?.como_de_otra_version(99)?;
        }
        eprintln!("[zumby] rota a propósito");
        std::process::exit(3);
    }

    let principal = MainWindow::new()?;
    // Al crear la primera ventana, Slint se pone en el idioma del sistema.
    poner_idioma(&idioma);
    paquetes::vestir(&principal);
    fotos::vestir(&principal);
    actualizar::vestir(&principal);
    let app = Rc::new(App {
        nucleo,
        principal,
        conversaciones: RefCell::default(),
        abiertas: Cell::new(0),
        corrector,
        sonido: sonido::Sonido::nuevo(),
        temblor_contenido: es_wayland(),
        estados: RefCell::default(),
        historial_movil: RefCell::default(),
        mensaje_pendiente: Cell::new(false),
        fotos_propias: RefCell::default(),
        sobre_mi_antes: RefCell::default(),
        miniapps: miniapps::MiniApps::default(),
        busqueda: busqueda::Busqueda::default(),
        reloj_historial: Timer::default(),
        nombres: RefCell::default(),
        prefs: RefCell::new(prefs),
        paquetes: RefCell::new(paquetes),
        importando_paquete: Cell::new(false),
        vista: RefCell::default(),
        filas: Rc::new(VecModel::default()),
        guardar_prefs: Timer::default(),
        datos: datos.clone(),
        mensajes_cada: op.mensajes_cada,
        guardadas: RefCell::new(guardadas),
        vinculaciones: RefCell::default(),
        bienvenida: RefCell::default(),
        imagenes: {
            webm::usar_cache(datos.join("cache").join("stickers"));
            medios::hilo(datos.join("cache").join("fotogramas"))
        },
        nota: RefCell::default(),
        reloj_nota: Timer::default(),
        avisos: avisos::Avisos::default(),
        forma_avisos: op.avisos.as_deref().map(avisos::Forma::de),
        ajustes: RefCell::default(),
        render_actual: if gpu { "gpu" } else { "cpu" }.into(),
        clave_en_fichero: desarrollo && !op.llavero,
        desarrollo,
        lite: RefCell::default(),
        visor: RefCell::default(),
        descubrir: RefCell::default(),
        historias: Default::default(),
        presencias: RefCell::default(),
        repintar_lista: Timer::default(),
        reloj_presencia: Timer::default(),
        en_linea_pintados: RefCell::default(),
        bandeja: RefCell::default(),
        contador: Cell::new(0),
        relevo: RefCell::default(),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.vigilar_presencia();
    app.principal.set_imagenes_lista(app.prefs().imagenes_lista);
    for que in op.accion.iter().filter_map(|a| a.strip_prefix("lista:")).flat_map(|a| a.split('+')) {
        if que == "imagenes" {
            app.principal.set_imagenes_lista(true);
        } else if let Some((clave, valor)) = que.strip_prefix("elegir=").and_then(|c| c.split_once(':')) {
            // Una opción de Ajustes, con las ventanas ya abiertas.
            let (app, clave, valor) = (app.clone(), clave.to_string(), valor.to_string());
            Timer::single_shot(Duration::from_secs(4), move || app.elegir_ajuste(&clave, &valor));
        } else if let Some((x, y)) = que.strip_prefix("clic=").and_then(|c| c.split_once(',')) {
            // Un clic de verdad en ese punto de la lista (el ratón se queda ahí).
            let position = slint::LogicalPosition::new(x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
            let (p, button) = (app.principal.as_weak(), slint::platform::PointerEventButton::Left);
            Timer::single_shot(Duration::from_secs(5), move || {
                use slint::platform::WindowEvent as E;
                let Some(p) = p.upgrade() else { return };
                p.window().dispatch_event(E::PointerMoved { position });
                p.window().dispatch_event(E::PointerPressed { position, button });
                p.window().dispatch_event(E::PointerReleased { position, button });
            });
        } else if let Some((cuenta, chat)) = que.strip_prefix("abrir=").and_then(|c| c.split_once('/')) {
            // Como al pulsarlo en la lista, con la app ya en marcha.
            let (app, cuenta, chat, alto) = (app.clone(), cuenta.to_string(), chat.to_string(), op.alto);
            Timer::single_shot(Duration::from_secs(3), move || {
                let c = app.abrir_conversacion(&cuenta, &chat);
                if let (Some(c), Some(alto), None) = (c, alto, app.lite()) {
                    c.ventana.window().set_size(slint::LogicalSize::new(660.0, alto));
                }
            });
        } else if let Some((cuenta, chat)) = que.strip_prefix("silenciar=").and_then(|c| c.split_once('/')) {
            let (chat, segundos) = chat.split_once(':').unwrap_or((chat, "-1"));
            let segundos = segundos.parse().unwrap_or(-1);
            let (p, cuenta, chat) = (app.principal.as_weak(), cuenta.to_string(), chat.to_string());
            Timer::single_shot(Duration::from_secs(4), move || {
                if let Some(p) = p.upgrade() {
                    p.invoke_silenciar(cuenta.into(), chat.into(), segundos);
                }
            });
        }
    }
    if let Some(idioma) = op.accion.as_deref().and_then(|a| a.strip_prefix("idioma:")).map(str::to_string) {
        let app = app.clone();
        Timer::single_shot(Duration::from_secs(3), move || app.cambiar_idioma(&idioma));
    }
    if let Some(texto) = op.accion.as_deref().and_then(|a| a.strip_prefix("perfil:")).map(str::to_string) {
        let app = app.clone();
        Timer::single_shot(Duration::from_secs(3), move || {
            app.prefs.borrow_mut().mensaje_personal = texto;
            app.refrescar_perfil();
            perfil::mandar_mensaje(&app);
        });
    }
    if let Some(fase) = op.accion.as_deref().and_then(|a| a.strip_prefix("actualizar:")) {
        actualizar::probar(fase);
    }
    if let Some(ruta) = op.importar_paquete.clone() {
        app.importar_paquete(ruta);
    }

    conectar_principal(&app);
    // Para que al pulsar una notificación de antes se abra su chat.
    if app.prefs().avisos == "sistema" {
        preparar_notificaciones();
    }
    if let Some(que) = op.accion.as_deref().and_then(|a| a.strip_prefix("buscar:")) {
        busqueda::probar(&app, que);
    }
    app.principal.window().set_position(slint::LogicalPosition::new(40.0, 60.0));
    app.refrescar_perfil();
    app.refrescar_modulos();
    app.refrescar_chats();
    let modo = op.modo.clone().unwrap_or_else(|| app.prefs().modo.clone());
    if app.guardadas.borrow().is_empty() {
        bienvenida::abrir(&app)?;
        for (i, que) in
            op.accion.iter().filter_map(|a| a.strip_prefix("bienvenida:")).flat_map(|a| a.split(',')).enumerate()
        {
            let (app, que) = (app.clone(), que.to_string());
            Timer::single_shot(Duration::from_millis(1000 * (i as u64 + 1)), move || bienvenida::probar(&app, &que));
        }
    } else {
        app.mostrar_lista(&modo)?;
        app.abrir_al_iniciar_la_primera_vez();
    }

    actualizar::empezar(&app);
    // Con el bucle en marcha: al arrancar, macOS pone los suyos.
    Timer::single_shot(Duration::ZERO, sistema::atender_a_macos);
    if let Some(que) = op.accion.as_deref().and_then(|a| a.strip_prefix("bandeja:")) {
        bandeja::probar(&app, que);
    }

    // Para probar sin ratón: abrir un chat y, si se pide, actuar, capturarlo y salir.
    let _automatico = op.abrir.clone().map(|chat| {
        let debil = Rc::downgrade(&app);
        let (captura, subir, enviar, espera) = (op.captura.clone(), op.subir, op.enviar.clone(), op.espera);
        let (alto, pulsar, adjuntar, simular) = (op.alto, op.pulsar.clone(), op.adjuntar.clone(), op.simular_grabacion);
        let (rueda, maximizar, responder) = (op.rueda, op.maximizar, op.responder.clone());
        let (accion, borrar, reaccion) = (op.accion.clone(), op.borrar.clone(), op.reaccion.clone());
        let (formato, emojis) = (op.formato.clone(), op.emojis.clone());
        let (escribir, boton) = (op.escribir.clone(), op.boton.clone());
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1500), move || {
            let Some(app) = debil.upgrade() else { return };
            let mut ids = chat.split(',');
            let chat = ids.next().unwrap_or_default().to_string();
            for otro in ids {
                app.abrir_conversacion(CUENTA_PRUEBAS, otro);
            }
            let Some(c) = app.abrir_conversacion(CUENTA_PRUEBAS, &chat) else { return };
            for ruta in adjuntar.iter().flat_map(|r| r.split(',')) {
                c.envio.anadir(&c, &app, Path::new(ruta));
            }
            if simular {
                c.ventana.set_grabando(true);
                c.ventana.set_tiempo_grabacion("0:07".into());
                c.ventana.set_nivel_grabacion(0.35);
            }
            if let Some(tipo) = &formato {
                let v = &c.ventana;
                v.set_borrador("¿Qué tal el camión de mañana?".into());
                let (desde, palabra) = (v.get_borrador().find("camión").unwrap_or(0), "camión".len());
                v.invoke_seleccionar_entrada(desde as i32, (desde + palabra) as i32);
                v.invoke_dar_formato(tipo.as_str().into());
            }
            if let Some(busqueda) = &emojis {
                let v = &c.ventana;
                v.invoke_abrir_emojis();
                v.set_busqueda_emoji(busqueda.as_str().into());
                v.invoke_cambiar_emojis();
            }
            if let Some(texto) = &escribir {
                c.ventana.set_borrador(texto.as_str().into());
                c.ventana.invoke_texto_cambiado(texto.as_str().into());
            }
            for b in boton.iter().flat_map(|b| b.split(',')) {
                let partes: Vec<&str> = b.splitn(3, ':').collect();
                let [id, fila, columna] = partes[..] else { continue };
                // La columna puede llevar un retraso en ms: `ultimo:0:0@2500`.
                let (columna, ms) = columna.split_once('@').unwrap_or((columna, "0"));
                let (fila, columna) = (fila.parse().unwrap_or(-1), columna.parse().unwrap_or(-1));
                let (c, app, id) = (Rc::downgrade(&c), debil.clone(), id.to_string());
                Timer::single_shot(Duration::from_millis(ms.parse().unwrap_or(0)), move || {
                    let (Some(c), Some(app)) = (c.upgrade(), app.upgrade()) else { return };
                    if id == "elegir" {
                        return c.ventana.set_encontrado_elegido(fila);
                    }
                    if id == "encontrado" {
                        return c.ventana.invoke_enviar_encontrado(fila);
                    }
                    let ultimo = c.ventana.get_mensajes().iter().last().map(|m| m.id.to_string());
                    let id = if id == "ultimo" { ultimo.unwrap_or_default() } else { id };
                    c.pulsar_boton(&app, &id, fila, columna);
                });
            }
            if let Some(id) = &responder {
                c.ventana.invoke_accion_mensaje(id.as_str().into(), "responder".into());
            }
            if let Some(que) = accion.as_deref().and_then(|a| a.strip_prefix("en-chat:")) {
                busqueda::probar_en_chat(&c, que);
            } else if let Some(que) = accion.as_deref().and_then(|a| a.strip_prefix("formulario:")) {
                c.probar_formulario(&app, que);
            } else if let Some((id, que)) = accion.as_deref().and_then(|a| a.split_once(':')) {
                let ultimo = c.ventana.get_mensajes().iter().last().map(|m| m.id.to_string()).unwrap_or_default();
                let id = if id == "ultimo" { ultimo.as_str() } else { id };
                if id == "ventana" {
                    // `cerrar`, a los 3,5 s (con `--pulsar`: lo que suene se tiene que parar).
                    let v = c.ventana.as_weak();
                    Timer::single_shot(Duration::from_millis(3500), move || {
                        if let Some(v) = v.upgrade() {
                            v.invoke_cerrar();
                        }
                    });
                } else if id == "miniapp" {
                    // `menu` o `tecla` (la del bot de pruebas); con `-ya`, dice que sí a la pregunta.
                    let (v, ya, tecla) = (c.ventana.as_weak(), que.ends_with("-ya"), que.starts_with("tecla"));
                    if tecla {
                        c.ventana.invoke_enviar_comando("/panel".into());
                    }
                    Timer::single_shot(Duration::from_millis(if tecla { 2000 } else { 800 }), move || {
                        let Some(v) = v.upgrade() else { return };
                        if tecla {
                            v.invoke_pulsar_tecla("Abrir el panel".into());
                        } else {
                            v.invoke_abrir_app();
                        }
                        if ya {
                            Timer::single_shot(Duration::from_millis(500), move || v.invoke_cerrar_dialogo_bot(true));
                        }
                    });
                } else if id == "canal" {
                    // Cuando el módulo ha contestado con los datos del canal.
                    let (v, que) = (c.ventana.as_weak(), que.to_string());
                    Timer::single_shot(Duration::from_millis(1500), move || {
                        let Some(v) = v.upgrade() else { return };
                        match que.as_str() {
                            "silenciar" => v.invoke_silenciar(-1),
                            "compartir" => v.invoke_compartir_canal(),
                            "dejar" => v.set_dejando_canal(true),
                            _ => v.invoke_dejar_canal(true),
                        }
                    });
                } else if let Some(destinos) = que.strip_prefix("reenviar-a-") {
                    // Marca esos chats («2+5») y pulsa «Reenviar», cuando el módulo dice que se puede.
                    c.ventana.invoke_accion_mensaje(id.into(), "reenviar".into());
                    let (v, destinos) = (c.ventana.as_weak(), destinos.to_string());
                    Timer::single_shot(Duration::from_millis(700), move || {
                        let Some(v) = v.upgrade() else { return };
                        destinos.split('+').for_each(|d| v.invoke_elegir_destino(d.into()));
                        v.invoke_reenviar();
                    });
                } else if que == "citado" {
                    // Cuando la lista ya ha bajado al final.
                    let (v, id) = (c.ventana.as_weak(), id.to_string());
                    Timer::single_shot(Duration::from_millis(900), move || {
                        if let Some(v) = v.upgrade() {
                            v.invoke_accion_mensaje(id.into(), "citado".into());
                        }
                    });
                } else {
                    c.ventana.invoke_accion_mensaje(id.into(), que.into());
                }
                // Lo que sigue, cuando ha contestado el módulo.
                let (v, enviar, borrar, reaccion) =
                    (c.ventana.as_weak(), enviar.clone(), borrar.clone(), reaccion.clone());
                Timer::single_shot(Duration::from_millis(700), move || {
                    let Some(v) = v.upgrade() else { return };
                    if let Some(texto) = &enviar {
                        v.invoke_enviar(texto.as_str().into());
                    }
                    if let Some(b) = &borrar {
                        v.invoke_borrar(b == "todos");
                    }
                    if let Some(r) = &reaccion {
                        v.invoke_elegir_reaccion(r.as_str().into(), true);
                    }
                });
            } else if let Some(texto) = &enviar {
                c.ventana.invoke_enviar(texto.as_str().into());
            }
            if let Some(alto) = alto {
                c.ventana.window().set_size(slint::LogicalSize::new(660.0, alto));
            }
            if let Some(pasos) = rueda {
                probar_rueda(c.ventana.as_weak(), pasos);
            }
            if maximizar {
                probar_maximizar(c.ventana.as_weak());
            }
            if let Some(id) = pulsar.clone() {
                let v = c.ventana.as_weak();
                Timer::single_shot(Duration::from_millis(500), move || {
                    if let Some(v) = v.upgrade() {
                        v.invoke_abrir_medio(id.into());
                    }
                });
            }
            let Some(ruta) = captura.clone() else { return };
            let antes =
                ruta.with_file_name(format!("{}-antes.png", ruta.file_stem().unwrap_or_default().to_string_lossy()));
            let espera = espera.unwrap_or(if enviar.is_some() || pulsar.is_some() { 2500 } else { 1000 });
            let (debil, chat) = (Rc::downgrade(&app), chat.clone());
            Timer::single_shot(Duration::from_millis(espera), move || {
                let Some(app) = debil.upgrade() else { return };
                if subir {
                    let Some(c) = app.conversaciones.borrow().get(&(CUENTA_PRUEBAS.to_string(), chat.clone())).cloned()
                    else {
                        return;
                    };
                    // Como el usuario al subir: a una pantalla y media del principio.
                    c.ventana.invoke_poner_desplazamiento(-1.5 * c.ventana.get_alto_visible());
                    let (debil, chat, ruta) = (Rc::downgrade(&app), chat.clone(), ruta.clone());
                    Timer::single_shot(Duration::from_millis(300), move || {
                        let Some(app) = debil.upgrade() else { return };
                        app.capturar(&chat, &antes);
                        if let Some(c) = app.conversaciones.borrow().get(&(CUENTA_PRUEBAS.to_string(), chat.clone())) {
                            c.ventana.invoke_cargar_anteriores();
                        }
                        let (debil, chat) = (Rc::downgrade(&app), chat.clone());
                        Timer::single_shot(Duration::from_millis(500), move || {
                            if let Some(app) = debil.upgrade() {
                                app.capturar(&chat, &ruta);
                            }
                            let _ = slint::quit_event_loop();
                        });
                    });
                } else {
                    app.capturar(&chat, &ruta);
                    // Los comentarios abiertos con `--accion ID:comentarios`.
                    let hilo = app.conversaciones.borrow().keys().find(|(_, c)| c.contains('#')).cloned();
                    if let Some((_, hilo)) = hilo {
                        let nombre =
                            format!("{}-comentarios.png", ruta.file_stem().unwrap_or_default().to_string_lossy());
                        app.capturar(&hilo, &ruta.with_file_name(nombre));
                    }
                    let _ = slint::quit_event_loop();
                }
            });
        });
        t
    });
    let _lista = op.captura_lista.clone().map(|ruta| {
        let debil = Rc::downgrade(&app);
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_secs(8), move || {
            if let Some(app) = debil.upgrade() {
                // En el modo lite, su ventana.
                match app.lite() {
                    _ if app.bienvenida.borrow().is_some() => {
                        if let Some(w) = app.bienvenida.borrow().as_ref() {
                            guardar_captura(w.window(), &ruta);
                        }
                    }
                    Some(l) => guardar_captura(l.ventana.window(), &ruta),
                    None => guardar_captura(app.principal.window(), &ruta),
                }
            }
            let _ = slint::quit_event_loop();
        });
        t
    });
    if let Some(carpeta) = op.capturas.clone() {
        let app = app.clone();
        Timer::single_shot(Duration::from_millis(op.espera.unwrap_or(7000)), move || {
            app.capturar_todas(&carpeta);
            let _ = slint::quit_event_loop();
        });
    }
    let _vincular = op.anadir.map(|servicio| {
        let debil = Rc::downgrade(&app);
        let captura = op.captura.clone();
        let numero = op.vincular_numero.clone();
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1000), move || {
            let Some(app) = debil.upgrade() else { return };
            app.anadir_cuenta(servicio);
            if let Some(numero) = numero.clone() {
                let debil = Rc::downgrade(&app);
                Timer::single_shot(Duration::from_secs(5), move || {
                    let Some(app) = debil.upgrade() else { return };
                    if let Some(v) = app.vinculaciones.borrow().values().next() {
                        v.ventana.invoke_usar_numero();
                        if !numero.is_empty() {
                            v.ventana.invoke_enviar_numero(numero.as_str().into());
                        }
                    }
                });
            }
            let Some(ruta) = captura.clone() else { return };
            let debil = Rc::downgrade(&app);
            Timer::single_shot(Duration::from_secs(12), move || {
                let Some(app) = debil.upgrade() else { return };
                if let Some(v) = app.vinculaciones.borrow().values().next() {
                    guardar_captura(v.ventana.window(), &ruta);
                }
                let _ = slint::quit_event_loop();
            });
        });
        t
    });
    let _ajustes = op.ajustes.map(|seccion| {
        let debil = Rc::downgrade(&app);
        let captura = op.captura.clone();
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1500), move || {
            let Some(app) = debil.upgrade() else { return };
            app.abrir_ajustes(Some(seccion));
            let Some(ruta) = captura.clone() else { return };
            let debil = Rc::downgrade(&app);
            Timer::single_shot(Duration::from_secs(3), move || {
                if let Some(a) = debil.upgrade().and_then(|app| app.ajustes.borrow().clone()) {
                    guardar_captura(a.ventana.window(), &ruta);
                }
                let _ = slint::quit_event_loop();
            });
        });
        t
    });
    if let Some(n) = op.pestana {
        app.principal.invoke_cambiar_pestana(n);
    }
    let _estados = op.estados.map(|chat| {
        let debil = Rc::downgrade(&app);
        let (captura, accion) = (op.captura.clone(), op.accion.clone());
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1800), move || {
            let Some(app) = debil.upgrade() else { return };
            let cuenta = app.nucleo.historias().into_iter().find(|(_, h)| h.chat_id == chat).map(|(c, _)| c);
            historias::abrir(&app, cuenta.as_deref().map(|c| (c, chat.as_str())));
            if let Some(que) = accion.as_deref().and_then(|a| a.strip_prefix("estados:")).map(str::to_string) {
                for (i, que) in que.split(',').map(str::to_string).enumerate() {
                    let cuando = Duration::from_millis(1500 * (i as u64 + 1));
                    Timer::single_shot(cuando, move || historias::probar(&que));
                }
            }
            let Some(ruta) = captura.clone() else { return };
            let debil = Rc::downgrade(&app);
            Timer::single_shot(Duration::from_millis(op.espera.unwrap_or(3500)), move || {
                if let Some(app) = debil.upgrade() {
                    historias::capturar(&app, &ruta);
                }
            });
        });
        t
    });
    let _descubrir = op.descubrir.map(|texto| {
        let debil = Rc::downgrade(&app);
        let captura = op.captura.clone();
        let accion = op.accion.clone();
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1500), move || {
            let Some(app) = debil.upgrade() else { return };
            descubrir::abrir(&app, &texto);
            if let (Some("descubrir:publicaciones" | "descubrir:ver-publicacion"), Some(d)) =
                (accion.as_deref(), app.descubrir.borrow().clone())
            {
                d.ventana.invoke_elegir_tipo("publicaciones".into());
                d.ventana.invoke_buscar_ya();
            }
            let (debil, accion) = (Rc::downgrade(&app), accion.clone());
            Timer::single_shot(Duration::from_secs(2), move || {
                let Some(d) = debil.upgrade().and_then(|app| app.descubrir.borrow().clone()) else { return };
                match accion.as_deref() {
                    Some("descubrir:ver" | "descubrir:ver-publicacion") => d.probar(false),
                    Some("descubrir:seguir") => d.probar(true),
                    Some("descubrir:ver-y-seguir") => {
                        d.probar(false);
                        d.probar(true);
                    }
                    _ => {}
                }
            });
            let Some(ruta) = captura.clone() else { return };
            let debil = Rc::downgrade(&app);
            Timer::single_shot(Duration::from_secs(5), move || {
                let Some(app) = debil.upgrade() else { return };
                if let Some(d) = app.descubrir.borrow().as_ref() {
                    guardar_captura(d.ventana.window(), &ruta);
                }
                if let Some(c) = app.conversaciones.borrow().values().next() {
                    let nombre = format!("{}-canal.png", ruta.file_stem().unwrap_or_default().to_string_lossy());
                    guardar_captura(c.ventana.window(), &ruta.with_file_name(nombre));
                }
            });
        });
        t
    });
    let _salida = op.salir_tras.map(|s| {
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_secs(s), || {
            let _ = slint::quit_event_loop();
        });
        t
    });

    slint::run_event_loop_until_quit()?;
    app.guardar_borradores();
    APP.with(|a| a.borrow_mut().take());
    // «Reiniciar y actualizar»: la cambia otro proceso cuando este termine.
    #[cfg(target_os = "macos")]
    if let Some((actual, nueva)) = app.relevo.borrow_mut().take() {
        let relevo = sustituir::Relevo {
            app: actual,
            nueva,
            datos,
            llavero: !app.clave_en_fichero,
            resto: std::env::args().skip(1).collect(),
        };
        if let Err(e) = relevo.lanzar() {
            eprintln!("[zumby] no se pudo lanzar la actualización: {e}");
        }
    }
    drop(unica);
    Ok(())
}

impl App {
    /// Los de lo que siga abierto, antes de salir.
    pub fn guardar_borradores(&self) {
        for c in self.conversaciones.borrow().values() {
            c.guardar_borrador(self);
        }
    }

    fn atender(self: &Rc<Self>, aviso: Aviso) {
        match aviso {
            Aviso::Estado { cuenta, estado } => {
                // Una cuenta quitada (cierre de sesión en curso) ya no se pinta.
                if !self.guardadas.borrow().iter().any(|c| c.id == cuenta) {
                    return;
                }
                // Sin el módulo en marcha, la presencia de sus contactos vuelve a ser desconocida
                // (la manda de nuevo al conectar).
                if !matches!(estado, EstadoCuenta::Conectada { .. }) {
                    let antes = self.presencias.borrow().len();
                    self.presencias.borrow_mut().retain(|(c, _), _| *c != cuenta);
                    if self.presencias.borrow().len() != antes {
                        let abiertas: Vec<_> = self.conversaciones.borrow().values().cloned().collect();
                        for c in abiertas.iter().filter(|c| c.cuenta == cuenta) {
                            c.poner_presencia(None);
                        }
                        self.repintar_pronto();
                    }
                }
                let visible = match estado {
                    EstadoCuenta::Arrancando => EstadoVisible::Conectando,
                    EstadoCuenta::Conectada { .. } => EstadoVisible::Conectada,
                    EstadoCuenta::Reiniciando { intento, espera } => {
                        EstadoVisible::Reconectando(t!("se ha caído; reintento {intento} en {} s", espera.as_secs()))
                    }
                    EstadoCuenta::Pausada { motivo } => EstadoVisible::Pausada(motivo),
                    EstadoCuenta::EnPausa => EstadoVisible::EnPausa,
                    EstadoCuenta::Parada => EstadoVisible::Parada,
                };
                self.estados.borrow_mut().insert(cuenta, visible);
                self.refrescar_modulos();
                self.refrescar_ajustes_modulos();
            }
            Aviso::Chats { cuenta } => {
                self.refrescar_chats();
                // Los permisos de las conversaciones abiertas (te hacen administrador de un canal…).
                let abiertas: Vec<_> =
                    self.conversaciones.borrow().values().filter(|c| c.cuenta == cuenta).cloned().collect();
                for c in abiertas {
                    if let Ok(Some(chat)) = self.nucleo.chat(&cuenta, &c.chat) {
                        c.poner_permisos(&chat);
                    }
                }
                let descubrir = self.descubrir.borrow().clone();
                if let Some(d) = descubrir {
                    d.pintar(self);
                }
            }
            Aviso::Historias { .. } => historias::pintar(self),
            Aviso::Historia { cuenta, historia, resultado } => {
                historias::recibida(self, &cuenta, &historia, resultado);
            }
            Aviso::HistoriaHecho { cuenta, historia, resultado } => historias::hecho(&cuenta, &historia, resultado),
            Aviso::PermisoHistoria { cuenta, resultado } => {
                historias::con_publicar(|_, p, w| p.permiso(w, &cuenta, resultado));
            }
            Aviso::HistoriaPublicada { error, .. } => historias::publicada(self, error),
            Aviso::Espectadores { cuenta, historia, primera, resultado } => {
                historias::espectadores(&cuenta, &historia, primera, resultado);
            }
            Aviso::Reacciones { cuenta, chat, id } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.recargar(self, &id);
                }
            }
            Aviso::Comentarios { cuenta, chat, comentarios } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.comentarios_recibidos(&comentarios);
                }
            }
            Aviso::ComentariosListos { cuenta, hilo } => {
                self.abrir_conversacion(&cuenta, &hilo);
            }
            Aviso::Vistas { cuenta, chat, vistas } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.vistas_recibidas(&vistas);
                }
            }
            Aviso::ChatQuitado { cuenta, chat } => match self.lite().filter(|l| l.tiene(&cuenta, &chat)) {
                Some(l) => l.cerrar_chat(self, &cuenta, &chat),
                None => self.cerrar_conversacion(&cuenta, &chat),
            },
            Aviso::Boton { cuenta, chat, respuesta } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.respuesta_boton(self, respuesta);
                }
            }
            Aviso::MiniApp { cuenta, chat, origen, respuesta } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.llega_miniapp(self, origen, respuesta);
                }
            }
            Aviso::PeticionMiniApp { ventana, id, resultado } => self.respuesta_a_miniapp(ventana, id, resultado),
            Aviso::Encontrado { cuenta, chat, turno, pagina, resultados } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.encontrado(turno, &pagina, resultados);
                }
            }
            Aviso::Teclado { cuenta, evento } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, evento.chat_id)).cloned();
                if let Some(c) = abierta {
                    c.poner_teclado(evento.keyboard);
                }
            }
            Aviso::Quitados { cuenta, chat, ids } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.quitar(self, &ids);
                }
            }
            Aviso::Acciones { cuenta, chat, id, acciones } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.acciones_recibidas(self, &id, acciones);
                }
            }
            Aviso::Fallo { cuenta, chat, error } => {
                let error = zumby_i18n::traducir(&error);
                let abierta = self.conversaciones.borrow().get(&(cuenta.clone(), chat)).cloned();
                match abierta {
                    Some(c) => c.envio.avisar(&c, error, true),
                    None => {
                        eprintln!("[zumby] {error}");
                        self.contar(&cuenta, &error, Some(8));
                        if let Some(d) = self.descubrir.borrow().as_ref() {
                            d.fallo(&error);
                        }
                    }
                }
            }
            Aviso::Unido { cuenta, enlace, chat } => {
                let descubrir = self.descubrir.borrow().clone();
                if let Some(d) = descubrir {
                    d.unido(self, &enlace, &chat);
                }
                self.abrir_conversacion(&cuenta, &chat.id);
            }
            Aviso::Publicos { turno, resultados, .. } => {
                let descubrir = self.descubrir.borrow().clone();
                if let Some(d) = descubrir {
                    d.recibidos(self, turno, resultados);
                }
            }
            Aviso::Reenviado { cuenta, chat, a, error } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.reenviado(self, &a, error);
                }
            }
            Aviso::Agenda { cuenta, contactos } => {
                historias::con_publicar(|app, p, w| p.agenda(app, w, &cuenta, &contactos));
                for c in self.conversaciones.borrow().values().filter(|c| c.cuenta == cuenta) {
                    c.agenda_recibida(&contactos);
                }
            }
            Aviso::TarjetaEnviada { cuenta, chat, error } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta.clone(), chat)).cloned();
                match (abierta, error) {
                    (Some(c), error) => c.tarjeta_enviada(error.as_deref()),
                    (None, Some(e)) => eprintln!("[zumby] {cuenta}: no se pudo enviar: {e}"),
                    (None, None) => {}
                }
            }
            Aviso::MensajesEncontrados { turno, resultados } => busqueda::encontrados(self, turno, resultados),
            Aviso::MensajesDelServicio { cuenta, turno, resultado } => {
                busqueda::del_servicio(self, &cuenta, turno, resultado);
            }
            Aviso::Alrededor { cuenta, chat, id, hay } => {
                let c = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = c {
                    c.alrededor_recibido(self, &id, hay);
                }
            }
            Aviso::Publicaciones { turno, resultado, .. } => {
                let descubrir = self.descubrir.borrow().clone();
                if let Some(d) = descubrir {
                    d.publicaciones_recibidas(self, turno, resultado);
                }
            }
            Aviso::Confirmados { cuenta, chat, ids, estado } => {
                let abierta = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = abierta {
                    c.confirmados(&ids, estado);
                }
            }
            Aviso::Perfil { cuenta, perfil } => perfil::perfil(self, &cuenta, perfil),
            Aviso::MensajePersonal { cuenta, error } => perfil::mensaje_cambiado(self, &cuenta, error),
            Aviso::HistorialDelMovil { cuenta, estado } => self.historial_del_movil(&cuenta, &estado),
            Aviso::Presencia { cuenta, evento } => {
                let clave = (cuenta, evento.chat_id);
                self.presencias.borrow_mut().insert(clave.clone(), evento.status);
                let abierta = self.conversaciones.borrow().get(&clave).cloned();
                // También la de la pestaña activa del modo lite, que está en `conversaciones`.
                if let Some(c) = abierta {
                    c.poner_presencia(Some(evento.status));
                }
                self.repintar_pronto();
            }
            Aviso::Mensaje { cuenta, mensaje, nuevo, en_directo } => {
                // Durante la bienvenida, ni avisos ni zumbidos.
                let en_directo = en_directo && self.bienvenida.borrow().is_none();
                let clave = (cuenta.clone(), mensaje.chat_id.clone());
                let abierta = self.conversaciones.borrow().get(&clave).cloned();
                if nuevo {
                    // En el modo lite, con la ventana delante, la pestaña naranja ya avisa.
                    let enfocada = abierta.as_ref().is_some_and(|c| c.enfocada())
                        || self.lite().is_some_and(|l| l.tiene(&cuenta, &mensaje.chat_id) && l.enfocada());
                    self.avisar(&cuenta, &mensaje, en_directo, enfocada);
                    if enfocada {
                        self.sonar_en_chat(&cuenta, &mensaje, en_directo);
                    }
                }
                match abierta {
                    // Solo la ventana que tiene ese chat abierto se entera (§5).
                    Some(c) => c.mensaje_nuevo(self, &mensaje, en_directo),
                    // Un zumbido en directo de un chat individual abre la conversación (§8, si así
                    // está en Ajustes). Al abrirla ya lee el mensaje de la base, y después tiembla.
                    // En el modo lite, su pestaña se pone naranja y tiembla la ventana entera (§8).
                    None if nuevo
                        && en_directo
                        && !mensaje.outgoing
                        && zumby_core::zumbido::es_zumbido(mensaje.content.text())
                        && self.lite().is_some()
                        && self.zumbido_abre(&cuenta, &mensaje.chat_id) =>
                    {
                        if let (Some(l), Ok(Some(c))) = (self.lite(), self.nucleo.chat(&cuenta, &mensaje.chat_id)) {
                            l.zumbido(self, &cuenta, &mensaje.chat_id, c.kind);
                        }
                    }
                    None if nuevo
                        && en_directo
                        && !mensaje.outgoing
                        && zumby_core::zumbido::es_zumbido(mensaje.content.text())
                        && self.zumbido_abre(&cuenta, &mensaje.chat_id) =>
                    {
                        // Al abrirla ya lee el mensaje de la base; el temblor espera a que la
                        // ventana esté colocada.
                        if self.abrir_conversacion(&cuenta, &mensaje.chat_id).is_some() {
                            let (debil, chat) = (Rc::downgrade(self), mensaje.chat_id.clone());
                            Timer::single_shot(Duration::from_millis(300), move || {
                                let Some(app) = debil.upgrade() else { return };
                                let c = app.conversaciones.borrow().get(&(cuenta.clone(), chat.clone())).cloned();
                                if let Some(c) = c {
                                    c.zumbido_recibido(&app);
                                }
                            });
                        }
                    }
                    None => {}
                }
                // La lista del modo lite (vista previa, hora) y las pestañas con mensajes nuevos.
                if nuevo && let Some(l) = self.lite() {
                    l.refrescar_lista(self);
                }
            }
            Aviso::Editado { cuenta, evento } => {
                let c = self.conversaciones.borrow().get(&(cuenta, evento.chat_id.clone())).cloned();
                if let Some(c) = c {
                    c.recargar(self, &evento.message_id);
                }
            }
            Aviso::Borrado { cuenta, evento } => {
                let c = self.conversaciones.borrow().get(&(cuenta, evento.chat_id.clone())).cloned();
                if let Some(c) = c {
                    for id in &evento.message_ids {
                        c.recargar(self, id);
                    }
                }
            }
            Aviso::Escribiendo { cuenta, evento } => {
                let c = self.conversaciones.borrow().get(&(cuenta, evento.chat_id.clone())).cloned();
                if let Some(c) = c {
                    c.escribiendo(&evento);
                }
            }
            Aviso::InfoChat { cuenta, chat, info } => {
                let c = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = c {
                    c.info_recibida(&info);
                }
            }
            Aviso::AlDia { cuenta, chat, nuevos } => {
                let c = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = c {
                    c.al_dia(self, nuevos.unwrap_or(0));
                }
            }
            Aviso::Anteriores { cuenta, chat, cuantos } => {
                let c = self.conversaciones.borrow().get(&(cuenta, chat)).cloned();
                if let Some(c) = c {
                    c.anteriores_recibidos(self, cuantos);
                }
            }
            Aviso::Descargado { cuenta, fichero, ruta } => {
                if !fotos::descargado(&cuenta, &fichero, &ruta)
                    && let Err(e) = &ruta
                {
                    eprintln!("[zumby] {cuenta}: no se pudo descargar el fichero {fichero}: {e}");
                }
                let abiertas: Vec<_> =
                    self.conversaciones.borrow().values().filter(|c| c.cuenta == cuenta).cloned().collect();
                for c in abiertas {
                    c.descargado(self, &fichero, &ruta);
                }
                let visor = self.visor.borrow().clone();
                if let Some(v) = visor {
                    v.descargado(&cuenta, &fichero, &ruta);
                }
                historias::descargado(self, &cuenta, &fichero, &ruta);
            }
            Aviso::Login { cuenta, estado } => {
                if self.guardadas.borrow().iter().any(|c| c.id == cuenta) {
                    self.cambio_login(&cuenta, estado);
                }
            }
            Aviso::SesionCerrada { cuenta, en_servicio } => {
                let texto = if en_servicio {
                    t!("Se ha cerrado la sesión de {} y se han borrado sus datos.", cuentas::nombre(&cuenta))
                } else {
                    t!(
                        "Se han borrado los datos de {} en Zumby, pero el servicio no confirmó el cierre de sesión: ciérrala también desde el móvil (Dispositivos).",
                        cuentas::nombre(&cuenta)
                    )
                };
                if let Some(a) = self.ajustes.borrow().as_ref() {
                    a.avisar(&texto);
                }
            }
            Aviso::Enviado { cuenta, chat, error } => {
                let c = self.conversaciones.borrow().get(&(cuenta.clone(), chat.clone())).cloned();
                if let Some(c) = c {
                    c.envio_terminado(error.as_deref());
                } else if let Some(e) = error {
                    eprintln!("[zumby] {cuenta}: no se pudo enviar: {e}");
                }
            }
            Aviso::Error { cuenta, texto } => eprintln!("[zumby] {cuenta}: {texto}"),
        }
    }

    /// Una imagen ya decodificada en el hilo de imágenes.
    pub fn imagen_lista(&self, cuenta: &str, chat: &str, id: &str, imagen: Option<medios::Decodificada>) {
        let c = self.conversaciones.borrow().get(&(cuenta.to_string(), chat.to_string())).cloned();
        if let Some(c) = c {
            c.imagen_lista(id, imagen);
        }
    }

    pub fn nota_medida(&self, cuenta: &str, chat: &str, id: &str, segundos: u32, onda: Vec<u8>) {
        let c = self.conversaciones.borrow().get(&(cuenta.to_string(), chat.to_string())).cloned();
        if let Some(c) = c {
            c.nota_medida(id, segundos, onda);
        }
    }

    /// Un fotograma (o el final) de una animación de la conversación `cuenta`/`chat`.
    pub fn evento_animacion(&self, cuenta: &str, chat: &str, id: &str, evento: animacion::Evento) {
        let c = self.conversaciones.borrow().get(&(cuenta.to_string(), chat.to_string())).cloned();
        if let Some(c) = c {
            c.evento_animacion(id, evento);
        }
    }

    /// Reproduce o pausa una nota de voz. Si sonaba otra, se para y su fila vuelve al principio.
    pub fn alternar_nota(&self, cuenta: &str, chat: &str, id: &str, ruta: &Path, segundos: u32) {
        let clave = format!("{cuenta}\u{1f}{chat}\u{1f}{id}");
        if let Some(anterior) = self.nota.borrow().clone()
            && (anterior.0.as_str(), anterior.1.as_str(), anterior.2.as_str()) != (cuenta, chat, id)
        {
            self.pintar_nota(&anterior, false, 0.0);
        }
        let duracion = (segundos > 0).then(|| Duration::from_secs(segundos.into()));
        self.sonido.alternar_nota(&clave, ruta, duracion);
        *self.nota.borrow_mut() = Some((cuenta.into(), chat.into(), id.into()));
        self.actualizar_nota();
        self.reloj_nota.start(TimerMode::Repeated, Duration::from_millis(100), || {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.actualizar_nota();
            }
        });
    }

    /// Al cerrar un chat se calla lo que estuviera sonando en él.
    pub fn parar_nota_de(&self, cuenta: &str, chat: &str) {
        let suya = |n: &(String, String, String)| n.0 == cuenta && n.1 == chat;
        let Some(nota) = self.nota.borrow_mut().take_if(|n| suya(n)) else { return };
        self.reloj_nota.stop();
        self.sonido.parar_nota();
        eprintln!("[zumby] audio parado: se ha cerrado su chat");
        self.pintar_nota(&nota, false, 0.0);
    }

    fn actualizar_nota(&self) {
        let Some(nota) = self.nota.borrow().clone() else {
            self.reloj_nota.stop();
            return;
        };
        match self.sonido.estado_nota() {
            Some(e) if !e.terminada => {
                self.pintar_nota(&nota, e.sonando, e.progreso);
                // En pausa no hace falta seguir mirando.
                if !e.sonando {
                    self.reloj_nota.stop();
                }
            }
            _ => {
                self.pintar_nota(&nota, false, 0.0);
                *self.nota.borrow_mut() = None;
                self.reloj_nota.stop();
            }
        }
    }

    fn pintar_nota(&self, (cuenta, chat, id): &(String, String, String), sonando: bool, progreso: f32) {
        let c = self.conversaciones.borrow().get(&(cuenta.clone(), chat.clone())).cloned();
        if let Some(c) = c {
            c.estado_nota(id, sonando, progreso);
        }
    }

    fn cambio_login(self: &Rc<Self>, cuenta: &str, estado: EstadoLogin) {
        match estado {
            // Sin sesión (cuenta nueva o desvinculada desde el móvil): se pide el QR.
            EstadoLogin::SinVincular => {
                self.estados.borrow_mut().insert(cuenta.to_string(), EstadoVisible::SinVincular);
                self.refrescar_modulos();
                if let Some(v) = self.mostrar_vinculacion(cuenta, false) {
                    v.pidiendo_qr();
                }
                self.nucleo.vincular(cuenta);
            }
            EstadoLogin::Qr(datos) => {
                if let Some(v) = self.mostrar_vinculacion(cuenta, false) {
                    v.poner_qr(&datos);
                }
            }
            EstadoLogin::Contrasena { pista, reintento } => {
                if let Some(v) = self.mostrar_vinculacion(cuenta, false) {
                    v.pedir_contrasena(pista.as_deref(), reintento);
                }
            }
            EstadoLogin::Codigo(codigo) => {
                if let Some(v) = self.mostrar_vinculacion(cuenta, false) {
                    v.pedir_codigo(&codigo);
                }
            }
            EstadoLogin::Error(texto) => {
                eprintln!("[zumby] {cuenta}: al vincular: {texto}");
                let v = self.vinculaciones.borrow().get(cuenta).cloned();
                if let Some(v) = v {
                    v.error(&texto);
                }
            }
            EstadoLogin::Vinculada { nombre } => {
                let ventana = self.vinculaciones.borrow_mut().remove(cuenta);
                if let Some(v) = ventana {
                    let _ = v.ventana.hide();
                }
                let pendiente = self.guardadas.borrow().iter().any(|c| c.id == cuenta && c.pendiente);
                if pendiente {
                    self.guardadas.borrow_mut().iter_mut().filter(|c| c.id == cuenta).for_each(|c| c.pendiente = false);
                    cuentas::guardar(&self.datos, &self.guardadas.borrow());
                }
                self.nombres.borrow_mut().insert(cuenta.to_string(), nombre);
                self.estados.borrow_mut().insert(cuenta.to_string(), EstadoVisible::Conectada);
                fotos::reintentar(cuenta);
                self.refrescar_perfil();
                self.refrescar_modulos();
                self.refrescar_chats();
            }
        }
    }

    /// La ventana del QR de la cuenta (la abre si no lo está).
    fn mostrar_vinculacion(self: &Rc<Self>, cuenta: &str, nueva: bool) -> Option<Rc<Vinculacion>> {
        if let Some(v) = self.vinculaciones.borrow().get(cuenta) {
            return Some(v.clone());
        }
        match Vinculacion::abrir(self, cuenta, nueva) {
            Ok(v) => {
                self.vinculaciones.borrow_mut().insert(cuenta.to_string(), v.clone());
                Some(v)
            }
            Err(e) => {
                eprintln!("[zumby] no se pudo abrir la ventana de vincular: {e}");
                None
            }
        }
    }

    /// Añade una cuenta del servicio y abre su ventana de vincular.
    fn anadir_cuenta(self: &Rc<Self>, servicio: Servicio) {
        // Una vinculación a la vez.
        if let Some(v) = self.vinculaciones.borrow().values().next() {
            let _ = crate::mostrar(&v.ventana);
            return;
        }
        if let Some(id) = self.crear_cuenta(servicio, None) {
            self.mostrar_vinculacion(&id, true);
        }
    }

    /// En una cuenta nueva, se ha elegido otro servicio: se quita la creada y se crea otra con el
    /// mismo nombre, en la misma ventana.
    pub fn cambiar_servicio_vinculacion(&self, cuenta: &str, servicio: Servicio) {
        let Some(v) = self.vinculaciones.borrow_mut().remove(cuenta) else { return };
        let nombre = self.guardadas.borrow().iter().find(|c| c.id == cuenta).and_then(|c| c.nombre.clone());
        if !v.nueva {
            self.vinculaciones.borrow_mut().insert(cuenta.to_string(), v);
            return;
        }
        self.quitar_cuenta_nueva(cuenta);
        match self.crear_cuenta(servicio, nombre) {
            Some(id) => {
                v.cambiar_cuenta(self, &id);
                self.vinculaciones.borrow_mut().insert(id, v);
            }
            None => {
                let _ = v.ventana.hide();
            }
        }
    }

    /// El nombre que el usuario pone a una cuenta («Personal», «Trabajo»).
    pub fn poner_nombre_cuenta(&self, cuenta: &str, texto: &str) {
        {
            let mut guardadas = self.guardadas.borrow_mut();
            let Some(c) = guardadas.iter_mut().find(|c| c.id == cuenta) else { return };
            let nombre = cuentas::limpiar_nombre(texto);
            if c.nombre == nombre {
                return;
            }
            c.nombre = nombre;
        }
        cuentas::guardar(&self.datos, &self.guardadas.borrow());
        self.refrescar_modulos();
        self.refrescar_chats();
        self.refrescar_ajustes_modulos();
    }

    /// Crea una cuenta y arranca su módulo (sin vincular aún). Devuelve su id.
    fn crear_cuenta(&self, servicio: Servicio, nombre: Option<String>) -> Option<String> {
        // Ni el id de una cuenta guardada ni el de una carpeta que aún se está borrando.
        let carpeta_cuentas = self.datos.join("cuentas");
        let id = cuentas::id_libre(&self.guardadas.borrow(), servicio, |id| carpeta_cuentas.join(id).exists());
        let nueva = CuentaGuardada { id: id.clone(), servicio, pausada: false, pendiente: true, nombre };
        let descripcion = cuentas::descripcion(&nueva, &carpeta_binarios(), self.mensajes_cada, false);
        if !descripcion.binario.exists() {
            eprintln!(
                "[zumby] falta el módulo {} (cargo build -p {})",
                descripcion.binario.display(),
                servicio.binario()
            );
            return None;
        }
        self.guardadas.borrow_mut().push(nueva);
        cuentas::guardar(&self.datos, &self.guardadas.borrow());
        if let Err(e) = self.nucleo.anadir_cuenta(descripcion) {
            eprintln!("[zumby] no se pudo añadir la cuenta {id}: {e}");
            return None;
        }
        Some(id)
    }

    /// Cierra la ventana del QR. Si la cuenta se acababa de crear, se quita con sus datos.
    pub fn cancelar_vinculacion(&self, cuenta: &str) {
        let Some(v) = self.vinculaciones.borrow_mut().remove(cuenta) else { return };
        let _ = v.ventana.hide();
        if v.nueva {
            self.quitar_cuenta_nueva(cuenta);
        }
    }

    /// Quita una cuenta recién creada que no se llegó a vincular, con sus datos.
    fn quitar_cuenta_nueva(&self, cuenta: &str) {
        self.guardadas.borrow_mut().retain(|c| c.id != cuenta);
        cuentas::guardar(&self.datos, &self.guardadas.borrow());
        self.nucleo.quitar_cuenta(cuenta, true);
        self.estados.borrow_mut().remove(cuenta);
        self.refrescar_modulos();
        self.refrescar_chats();
    }

    /// Aviso emergente (o notificación del sistema) de un mensaje nuevo, si toca.
    fn avisar(&self, cuenta: &str, mensaje: &ChatMessage, en_directo: bool, enfocada: bool) {
        let Ok(Some(chat)) = self.nucleo.chat(cuenta, &mensaje.chat_id) else { return };
        // Un grupo que solo se está mirando no avisa.
        if chat.not_joined {
            return;
        }
        let estado = self.prefs.borrow().estado.clone();
        if !avisos::hay_que_avisar(&estado, &chat, mensaje, en_directo, enfocada) {
            return;
        }
        // Un zumbido que abre la conversación no necesita aviso (§8).
        if zumby_core::zumbido::es_zumbido(mensaje.content.text()) && self.zumbido_abre(cuenta, &chat.id) {
            return;
        }
        let forma = self.forma_avisos.unwrap_or_else(|| avisos::Forma::de(&self.prefs.borrow().avisos));
        self.sonar(sonidos::Evento::Aviso);
        self.avisos.mostrar(
            forma,
            avisos::Contenido {
                cuenta: cuenta.into(),
                chat: chat.id.clone(),
                titulo: chat.title.clone(),
                nombre_cuenta: nombre_cuenta(cuenta),
                texto: avisos::texto(&chat, mensaje),
                grupo: chat.kind == ChatKind::Group,
                bot: chat.kind == ChatKind::Bot,
                foto: fotos::clave(cuenta, chat.photo.as_deref()),
            },
        );
    }

    /// Suena lo elegido en Ajustes para ese momento (o nada).
    pub fn sonar(&self, evento: sonidos::Evento) {
        let valor = {
            let p = self.prefs();
            match evento {
                sonidos::Evento::Aviso => p.sonido_aviso.clone(),
                sonidos::Evento::Chat => p.sonido_chat.clone(),
                sonidos::Evento::Zumbido => p.sonido_zumbido.clone(),
            }
        };
        if let Some(f) = sonidos::fuente(&valor, evento, &self.datos) {
            self.sonido.reproducir(f);
        }
    }

    /// Mensaje en la conversación que tienes delante: sin aviso, un sonido suave. Con las mismas
    /// excepciones que los avisos (silenciado, canal, Ocupado); un zumbido suena como tal.
    fn sonar_en_chat(&self, cuenta: &str, mensaje: &ChatMessage, en_directo: bool) {
        let Ok(Some(chat)) = self.nucleo.chat(cuenta, &mensaje.chat_id) else { return };
        let estado = self.prefs().estado.clone();
        if avisos::hay_que_avisar(&estado, &chat, mensaje, en_directo, false)
            && !zumby_core::zumbido::es_zumbido(mensaje.content.text())
        {
            self.sonar(sonidos::Evento::Chat);
        }
    }

    /// Se ha pulsado un aviso: abre la conversación y la trae delante.
    pub fn abrir_desde_aviso(self: &Rc<Self>, cuenta: &str, chat: &str) {
        if let Some(c) = self.abrir_conversacion(cuenta, chat) {
            c.ventana.window().with_winit_window(|w| w.focus_window());
        }
    }

    /// ¿Un zumbido de este chat abre su conversación si está cerrada? En los individuales sí; en
    /// los grupos, solo con «Temblar también en grupos». Siempre que se acepten de ese chat y
    /// esté marcado «Abrir la conversación si está cerrada» (§8).
    fn zumbido_abre(&self, cuenta: &str, chat: &str) -> bool {
        let Ok(Some(c)) = self.nucleo.chat(cuenta, chat) else { return false };
        let p = self.prefs();
        let tipo = c.kind == ChatKind::Direct || (c.kind == ChatKind::Group && p.zumbido_grupos);
        tipo && p.zumbido_abrir && p.acepta_zumbido(cuenta, chat)
    }

    /// Vuelve a leer la lista de chats (unos 0,05 ms por cuenta) y la pinta según la pestaña,
    /// la búsqueda y el filtro.
    /// Repinta la lista dentro de un momento, una vez aunque lleguen muchos avisos seguidos.
    fn repintar_pronto(&self) {
        if self.repintar_lista.running() {
            return;
        }
        self.repintar_lista.start(TimerMode::SingleShot, Duration::from_millis(150), || {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.refrescar_chats();
            }
        });
    }

    /// Cada 30 s: repinta el «Visto hace…» de las conversaciones abiertas y, si algún «en línea»
    /// ha caducado, la lista.
    fn vigilar_presencia(&self) {
        self.reloj_presencia.start(TimerMode::Repeated, Duration::from_secs(30), || {
            let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
            let abiertas: Vec<_> = app.conversaciones.borrow().values().cloned().collect();
            for c in abiertas {
                c.refrescar_presencia();
            }
            perfil::poner_en_linea(&app);
            let ahora = ahora();
            let cambia = app
                .presencias
                .borrow()
                .iter()
                .any(|(k, e)| presencia::en_linea(Some(*e), ahora) != app.en_linea_pintados.borrow().contains(k));
            if cambia {
                app.refrescar_chats();
            }
        });
    }

    /// Número en el icono del Dock (macOS): los mensajes sin leer de los chats no silenciados
    /// (como las apps oficiales), solo de las conversaciones individuales o ninguno, según
    /// Ajustes. Solo se toca si cambia.
    fn poner_contador(&self, chats: &[(String, zumby_core::protocolo::ChatSummary)]) {
        let total = lista::sin_leer(chats, &self.prefs().contador);
        if self.contador.replace(total) != total {
            eprintln!("[zumby] sin leer en el Dock: {total}");
            contador_dock(total);
        }
    }

    fn refrescar_chats(&self) {
        let ahora = ahora();
        *self.en_linea_pintados.borrow_mut() = self
            .presencias
            .borrow()
            .iter()
            .filter(|(_, e)| presencia::en_linea(Some(**e), ahora))
            .map(|(k, _)| k.clone())
            .collect();
        let chats = match self.nucleo.chats() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[zumby] no se pudo leer la lista de chats: {e}");
                return;
            }
        };
        let vista = self.vista.borrow();
        let (filas, vacio) = lista::filas(&chats, &vista, &self.prefs.borrow(), &self.presencias.borrow(), ahora);
        let cabeceras = filas.iter().filter(|f| f.cabecera).count();
        self.filas.set_vec(filas);
        self.principal.set_vacio(vacio.into());
        self.principal.set_cabeceras(cabeceras as i32);
        let canales = chats.iter().filter(|(_, c)| c.kind == ChatKind::Channel && c.unread > 0).count();
        self.principal.set_canales_sin_leer(canales as i32);
        self.poner_contador(&chats);
        bandeja::pintar(self, &chats);
        let cuentas: Vec<String> = self.guardadas.borrow().iter().map(|c| c.id.clone()).collect();
        self.principal.set_filtros(ModelRc::new(VecModel::from(lista::filtros(&cuentas, vista.filtro.as_deref()))));
        drop(vista);
        if let Some(l) = self.lite() {
            l.refrescar_lista(self);
        }
        historias::pintar(self);
    }

    /// La cuenta por la que se filtra la lista y lo que se busca en ella.
    pub fn filtro_y_busqueda(&self) -> (Option<String>, String) {
        let vista = self.vista.borrow();
        (vista.filtro.clone(), vista.busqueda.clone())
    }

    pub fn lite(&self) -> Option<Rc<lite::Lite>> {
        self.lite.borrow().clone()
    }

    /// Pulsar una cuenta de la barra de abajo: si está sin vincular, se abre el QR.
    fn pulsar_modulo(self: &Rc<Self>, cuenta: &str) {
        let sin_vincular = self.estados.borrow().get(cuenta) == Some(&EstadoVisible::SinVincular);
        if sin_vincular {
            self.mostrar_vinculacion(cuenta, false);
            self.nucleo.vincular(cuenta);
        }
    }

    /// Enseña la lista de chats, con el diseño de ese modo.
    fn mostrar_lista(self: &Rc<Self>, modo: &str) -> Result<(), slint::PlatformError> {
        if modo == "lite" {
            self.poner_lite()?;
        } else {
            crate::mostrar(&self.principal)?;
        }
        bandeja::poner(self);
        Ok(())
    }

    /// Cerrar la lista (o la ventana del modo lite). Con el icono de la barra de menús Zumby sigue
    /// abierta; sin él, se cierra.
    pub fn cerrar_lista(&self) {
        if self.bandeja.borrow().is_none() {
            let _ = slint::quit_event_loop();
            return;
        }
        match self.lite() {
            Some(l) => l.esconder(self),
            None => {
                let _ = self.principal.hide();
            }
        }
    }

    /// La lista de chats, delante: desde el icono de la barra de menús, el Dock o al abrir Zumby otra
    /// vez.
    pub fn traer_lista(self: &Rc<Self>) {
        if let Some(w) = self.bienvenida.borrow().as_ref() {
            return bandeja::traer(w);
        }
        match self.lite() {
            Some(l) => l.traer(self),
            None => bandeja::traer(&self.principal),
        }
    }

    pub fn lista_a_la_vista(&self) -> bool {
        self.lite().map_or_else(|| self.principal.window().is_visible(), |l| l.a_la_vista())
    }

    /// Tu estado, desde la lista o desde el icono de la barra de menús.
    pub fn poner_estado(&self, estado: &str) {
        self.prefs.borrow_mut().estado = estado.into();
        self.guardar_preferencias();
        self.refrescar_perfil();
        if let Some(b) = self.bandeja.borrow().as_ref() {
            b.set_estado(estado.into());
        }
        perfil::poner_en_linea(self);
    }

    /// Crea la ventana lite y la muestra en lugar de la lista de contactos.
    fn poner_lite(self: &Rc<Self>) -> Result<Rc<lite::Lite>, slint::PlatformError> {
        let l = lite::Lite::crear(self)?;
        *self.lite.borrow_mut() = Some(l.clone());
        self.refrescar_perfil();
        self.refrescar_modulos();
        l.refrescar_lista(self);
        let _ = self.principal.hide();
        l.mostrar();
        Ok(l)
    }

    /// Cambia entre el modo clásico y el lite (§5): las conversaciones abiertas pasan de ventanas a
    /// pestañas, o al revés. Se guarda en las preferencias.
    pub fn cambiar_modo(self: &Rc<Self>, modo: &str) {
        let lite = modo == "lite";
        if lite == self.lite().is_some() {
            return;
        }
        self.prefs.borrow_mut().modo = modo.into();
        self.guardar_preferencias();
        if lite {
            let abiertas: Vec<(String, String)> = self.conversaciones.borrow().keys().cloned().collect();
            for (cuenta, chat) in &abiertas {
                self.cerrar_conversacion(cuenta, chat);
            }
            let l = match self.poner_lite() {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[zumby] no se pudo abrir el modo lite: {e}");
                    return;
                }
            };
            for (cuenta, chat) in &abiertas {
                l.abrir_pestana(self, cuenta, chat);
            }
        } else {
            let Some(l) = self.lite.borrow_mut().take() else { return };
            // Las sacadas a su ventana siguen igual; las pestañas pasan a ventanas.
            let pestanas = l.abiertas();
            for (cuenta, chat) in &pestanas {
                l.quitar(self, cuenta, chat);
            }
            let _ = l.ventana.hide();
            let _ = crate::mostrar(&self.principal);
            for (cuenta, chat) in &pestanas {
                self.abrir_ventana(cuenta, chat);
            }
            Timer::single_shot(Duration::ZERO, move || drop(l));
        }
        if let Some(a) = self.ajustes.borrow().clone() {
            a.ventana.set_modo(modo.into());
        }
    }

    /// Pone toda la app en otro idioma, sin reiniciar. Los textos de las ventanas cambian solos; los
    /// que pone el código, volviendo a rellenarlas.
    pub fn cambiar_idioma(self: &Rc<Self>, idioma: &str) {
        self.prefs.borrow_mut().idioma = idioma.into();
        self.guardar_preferencias();
        poner_idioma(idioma);
        // Estas se vuelven a abrir cuando hagan falta.
        let (visor, descubrir) = (self.visor.borrow().clone(), self.descubrir.borrow().clone());
        if let Some(v) = visor {
            v.ventana.invoke_cerrar();
        }
        if let Some(d) = descubrir {
            d.ventana.invoke_cerrar();
        }
        historias::cerrar();
        actualizar::repintar();
        self.refrescar_perfil();
        self.refrescar_modulos();
        self.refrescar_chats();
        let lite = self.lite();
        let de_lite = lite.as_ref().and_then(|l| l.conversacion()).map(|c| (c.cuenta.clone(), c.chat.clone()));
        let abiertas: Vec<_> = self
            .conversaciones
            .borrow()
            .iter()
            .filter(|(clave, _)| Some(*clave) != de_lite.as_ref())
            .map(|((cuenta, chat), c)| {
                let w = c.ventana.window();
                (cuenta.clone(), chat.clone(), w.position(), w.size(), c.desde_abajo())
            })
            .collect();
        for (cuenta, chat, posicion, tamano, desde_abajo) in abiertas {
            self.cerrar_conversacion(&cuenta, &chat);
            if let Some(c) = self.abrir_ventana(&cuenta, &chat) {
                c.ventana.window().set_position(posicion);
                c.ventana.window().set_size(tamano);
                c.ir_desde_abajo(self, desde_abajo);
            }
        }
        if let Some(l) = lite {
            l.volver_a_montar(self);
        }
        self.refrescar_ajustes();
    }

    /// Tu foto en una cuenta, si se sabe (`Fotos` en `comunes.slint`).
    pub fn foto_propia(&self, cuenta: &str) -> slint::SharedString {
        fotos::clave(cuenta, self.fotos_propias.borrow().get(cuenta).map(String::as_str))
    }

    /// Nombre, iniciales, foto, estado y mensaje personal.
    fn refrescar_perfil(&self) {
        let nombres = self.nombres.borrow();
        let guardadas = self.guardadas.borrow();
        // El nombre de una cuenta real antes que el de la de pruebas.
        let cuentas = || guardadas.iter().filter(|c| c.servicio != Servicio::Pruebas).chain(guardadas.iter());
        let nombre =
            cuentas().find_map(|c| nombres.get(&c.id)).map_or_else(|| t!("Yo").to_string(), |n| texto::una_linea(n));
        let foto = cuentas().map(|c| self.foto_propia(&c.id)).find(|f| !f.is_empty()).unwrap_or_default();
        self.principal.set_foto_propia(foto);
        let prefs = self.prefs.borrow();
        self.principal.set_iniciales_propias(conversacion::iniciales(&nombre).into());
        self.principal.set_nombre_propio(nombre.into());
        self.principal.set_estado_propio(prefs.estado.as_str().into());
        if self.principal.get_mensaje_personal() != prefs.mensaje_personal.as_str() {
            self.principal.set_mensaje_personal(prefs.mensaje_personal.as_str().into());
        }
        if let Some(l) = self.lite() {
            l.poner_perfil(
                &self.principal.get_nombre_propio(),
                self.principal.get_foto_propia(),
                &prefs.estado,
                &prefs.mensaje_personal,
            );
        }
        drop((nombres, guardadas, prefs));
        bienvenida::pintar(self);
    }

    /// La barra de módulos y la línea de resumen del perfil.
    fn refrescar_modulos(&self) {
        let estados = self.estados.borrow();
        let guardadas = self.guardadas.borrow();
        let verde = Color::from_rgb_u8(0x2f, 0x9e, 0x44);
        let ambar = Color::from_rgb_u8(0xe0, 0xa1, 0x00);
        let mut conectadas = 0;
        let mut problema = None;
        let modulos: Vec<EstadoModulo> = guardadas
            .iter()
            .map(|c| {
                let estado = estados.get(&c.id).cloned().unwrap_or(EstadoVisible::Conectando);
                let (color, encendido, detalle) = match &estado {
                    EstadoVisible::Conectada => {
                        conectadas += 1;
                        (verde, true, t!("conectada").to_string())
                    }
                    EstadoVisible::Conectando => (ambar, true, t!("conectando…").into()),
                    EstadoVisible::SinVincular => (ambar, true, t!("sin vincular (pulsa para vincular)").into()),
                    EstadoVisible::Reconectando(d) => (ambar, true, d.clone()),
                    EstadoVisible::Pausada(m) => (ambar, false, t!("detenida: {e}", e = m)),
                    EstadoVisible::EnPausa => (ambar, false, t!("en pausa").into()),
                    EstadoVisible::Parada => (ambar, false, t!("parada").into()),
                };
                if estado != EstadoVisible::Conectada && problema.is_none() {
                    problema = Some(format!("{}: {detalle}", nombre_cuenta(&c.id)));
                }
                EstadoModulo {
                    cuenta: c.id.as_str().into(),
                    nombre: nombre_cuenta(&c.id).into(),
                    color,
                    encendido,
                    detalle: detalle.into(),
                }
            })
            .collect();
        let mut resumen = match conectadas {
            0 if guardadas.is_empty() => t!("Sin cuentas: añade una con el botón de la persona").to_string(),
            1 => t!("1 cuenta conectada").to_string(),
            n => t!("{n} cuentas conectadas"),
        };
        if let Some(p) = problema {
            resumen.push_str(" · ");
            resumen.push_str(&p);
        }
        // Si la cuenta se para a medias, manda lo que le pasa.
        let sigue = |c: &String| matches!(estados.get(c), Some(EstadoVisible::Conectada));
        let historial = self.historial_movil.borrow().clone().filter(|(c, _)| sigue(c)).map(|(_, t)| t);
        self.principal.set_resumen_cuentas(historial.clone().unwrap_or(resumen).into());
        if let Some(l) = self.lite() {
            l.ventana.set_aviso_lite(historial.unwrap_or_default().into());
            l.poner_modulos(modulos.clone());
        }
        self.principal.set_modulos(ModelRc::new(VecModel::from(modulos)));
    }

    /// Mientras llega; el resultado se queda un rato.
    fn historial_del_movil(self: &Rc<Self>, cuenta: &str, estado: &HistorySyncEvent) {
        let queda = match estado {
            HistorySyncEvent::Done { .. } | HistorySyncEvent::Declined => Some(10),
            HistorySyncEvent::Failed { .. } => Some(60),
            _ => None,
        };
        self.contar(cuenta, &texto_historial(estado), queda);
    }

    /// Lo que pasa en una cuenta, en lugar del resumen: durante `queda` segundos, o hasta que haya
    /// otra cosa que contar.
    fn contar(self: &Rc<Self>, cuenta: &str, texto: &str, queda: Option<u64>) {
        let texto = format!("{}: {texto}", nombre_cuenta(cuenta));
        *self.historial_movil.borrow_mut() = Some((cuenta.to_string(), texto));
        self.refrescar_modulos();
        let Some(queda) = queda else { return self.reloj_historial.stop() };
        let app = Rc::downgrade(self);
        self.reloj_historial.start(slint::TimerMode::SingleShot, Duration::from_secs(queda), move || {
            if let Some(app) = app.upgrade() {
                app.historial_movil.borrow_mut().take();
                app.refrescar_modulos();
            }
        });
    }

    /// Marca la fila elegida sin rehacer la lista.
    fn seleccionar(&self, cuenta: &str, chat: &str) {
        self.vista.borrow_mut().seleccion = Some((cuenta.to_string(), chat.to_string()));
        for i in 0..self.filas.row_count() {
            let Some(mut f) = self.filas.row_data(i) else { continue };
            let elegida = !f.cabecera && f.cuenta == cuenta && f.id == chat;
            if f.seleccionada != elegida {
                f.seleccionada = elegida;
                self.filas.set_row_data(i, f);
            }
        }
    }

    pub fn guardar_preferencias(&self) {
        self.prefs.borrow().guardar(&self.datos);
    }

    pub fn prefs(&self) -> std::cell::Ref<'_, lista::Preferencias> {
        self.prefs.borrow()
    }

    /// Las cuentas que no están en pausa (ni su servicio desactivado).
    pub fn cuentas_encendidas(&self) -> Vec<String> {
        let prefs = self.prefs.borrow();
        self.guardadas
            .borrow()
            .iter()
            .filter(|c| !c.pausada && !prefs.servicios_desactivados.contains(c.servicio.clave()))
            .map(|c| c.id.clone())
            .collect()
    }

    /// La cuenta por la que se filtra la lista.
    pub fn filtro_de_cuenta(&self) -> Option<String> {
        self.vista.borrow().filtro.clone()
    }

    /// Abre Ajustes (o la trae delante), en la sección pedida si se da.
    pub fn abrir_ajustes(self: &Rc<Self>, seccion: Option<i32>) {
        let abierta = self.ajustes.borrow().clone();
        let a = match abierta {
            Some(a) => {
                let _ = crate::mostrar(&a.ventana);
                a.ventana.window().with_winit_window(|w| w.focus_window());
                a
            }
            None => match ajustes::Ajustes::abrir(self) {
                Ok(a) => {
                    *self.ajustes.borrow_mut() = Some(a.clone());
                    a
                }
                Err(e) => {
                    eprintln!("[zumby] no se pudieron abrir los ajustes: {e}");
                    return;
                }
            },
        };
        if let Some(s) = seccion {
            a.ventana.set_seccion(s);
        }
    }

    pub fn cerrar_ajustes(&self) {
        let Some(a) = self.ajustes.borrow_mut().take() else { return };
        let _ = a.ventana.hide();
        // Se suelta fuera del callback que la está cerrando.
        Timer::single_shot(Duration::ZERO, move || drop(a));
    }

    fn refrescar_ajustes(&self) {
        if let Some(a) = self.ajustes.borrow().as_ref() {
            a.refrescar(self);
        }
    }

    fn refrescar_ajustes_modulos(&self) {
        if let Some(a) = self.ajustes.borrow().as_ref() {
            a.refrescar_modulos(self);
        }
    }

    /// Una opción de varias en Ajustes (vídeos, imágenes, zumbidos, avisos, renderizado).
    pub fn elegir_ajuste(&self, clave: &str, valor: &str) {
        // El modo de ventanas se cambia fuera del callback de Ajustes (cierra y abre ventanas).
        if clave == "modo" {
            let modo = valor.to_string();
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = APP.with(|a| a.borrow().clone()) {
                    app.cambiar_modo(&modo);
                }
            });
            return;
        }
        if clave == "idioma" {
            let idioma = valor.to_string();
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(app) = APP.with(|a| a.borrow().clone()) {
                    app.cambiar_idioma(&idioma);
                }
            });
            return;
        }
        {
            let mut p = self.prefs.borrow_mut();
            let campo = match clave {
                "video" => &mut p.video,
                "imagenes" => &mut p.imagenes,
                "zumbidos_de" => &mut p.zumbidos_de,
                "avisos" => &mut p.avisos,
                "render" => &mut p.render,
                "contador" => &mut p.contador,
                "botones" => &mut p.botones,
                otra => {
                    eprintln!("[zumby] ajuste desconocido: {otra}");
                    return;
                }
            };
            *campo = valor.to_string();
        }
        self.guardar_preferencias();
        if clave == "avisos" && valor == "sistema" {
            preparar_notificaciones();
        }
        if clave == "imagenes" {
            for c in self.conversaciones.borrow().values() {
                c.ventana.set_imagenes_izquierda(valor == "izquierda");
            }
        }
        if clave == "contador" {
            self.refrescar_chats();
        }
        if clave == "botones" {
            paquetes::BOTONES_MAC.set(self.prefs().botones_mac());
            self.vestir_ventanas();
        }
        self.refrescar_ajustes();
    }

    /// Con la app instalada y alguna cuenta, Zumby se pone sola a abrirse al iniciar sesión, una vez.
    /// Se quita en Ajustes › General (o en los del sistema).
    pub fn abrir_al_iniciar_la_primera_vez(&self) {
        if self.prefs().al_iniciar_puesto || !sistema::instalada() || self.guardadas.borrow().is_empty() {
            return;
        }
        if let Err(e) = sistema::poner_al_iniciar(true) {
            eprintln!("[zumby] no se pudo poner a abrirse al iniciar sesión: {e}");
            return;
        }
        self.prefs.borrow_mut().al_iniciar_puesto = true;
        self.guardar_preferencias();
    }

    /// Una casilla de Ajustes.
    pub fn marcar_ajuste(self: &Rc<Self>, clave: &str, marcada: bool) {
        // Este lo guarda el sistema, no Zumby.
        if clave == "al_iniciar" {
            if let Err(e) = sistema::poner_al_iniciar(marcada) {
                eprintln!("[zumby] no se pudo cambiar si se abre al iniciar sesión: {e}");
            }
            self.prefs.borrow_mut().al_iniciar_puesto = true;
            self.guardar_preferencias();
            return self.refrescar_ajustes();
        }
        {
            let mut p = self.prefs.borrow_mut();
            let campo = match clave {
                "zumbido_abrir" => &mut p.zumbido_abrir,
                "zumbido_grupos" => &mut p.zumbido_grupos,
                "buscar_actualizaciones" => &mut p.buscar_actualizaciones,
                "icono_barra" => &mut p.icono_barra,
                "stickers_siempre" => &mut p.stickers_siempre,
                "barra_formato" => &mut p.barra_formato,
                "avisar_escribiendo" => &mut p.avisar_escribiendo,
                "compartir_estado" => &mut p.compartir_estado,
                "compartir_mensaje" => &mut p.compartir_mensaje,
                "imagenes_lista" => &mut p.imagenes_lista,
                "emoticonos" => &mut p.emoticonos,
                "emoticonos_letras" => &mut p.emoticonos_letras,
                "emoticonos_enviar" => &mut p.emoticonos_enviar,
                otra => {
                    eprintln!("[zumby] ajuste desconocido: {otra}");
                    return;
                }
            };
            *campo = marcada;
        }
        self.guardar_preferencias();
        if matches!(clave, "emoticonos" | "emoticonos_letras") {
            emoticonos::ajustar(&self.prefs());
            for c in self.conversaciones.borrow().values() {
                c.recargar_todo(self);
            }
            self.refrescar_chats();
        } else if clave == "emoticonos_enviar" {
            emoticonos::ajustar(&self.prefs());
        }
        if clave == "icono_barra" {
            bandeja::poner(self);
        }
        if clave == "imagenes_lista" {
            self.principal.set_imagenes_lista(marcada);
        }
        if clave == "compartir_estado" {
            perfil::poner_en_linea(self);
        }
        if clave == "barra_formato" {
            for c in self.conversaciones.borrow().values() {
                c.ventana.set_barra_formato(marcada);
            }
        }
        if clave == "stickers_siempre" {
            for c in self.conversaciones.borrow().values() {
                c.stickers_siempre(marcada);
            }
        }
        self.refrescar_ajustes();
    }

    /// Activa o desactiva un servicio: sus cuentas se pausan (sin proceso ni memoria) o vuelven,
    /// salvo las que el usuario pausó a mano.
    pub fn activar_servicio(&self, clave: &str, activo: bool) {
        {
            let mut p = self.prefs.borrow_mut();
            if activo {
                p.servicios_desactivados.remove(clave);
            } else {
                p.servicios_desactivados.insert(clave.to_string());
            }
        }
        self.guardar_preferencias();
        for c in self.guardadas.borrow().iter().filter(|c| c.servicio.clave() == clave) {
            if !activo {
                self.nucleo.pausar(&c.id);
            } else if !c.pausada {
                self.nucleo.reanudar(&c.id);
            }
        }
        self.refrescar_ajustes();
    }

    /// Pausa (o reanuda) una cuenta y lo recuerda para el próximo arranque.
    pub fn pausar_cuenta(&self, cuenta: &str, pausar: bool) {
        if let Some(c) = self.guardadas.borrow_mut().iter_mut().find(|c| c.id == cuenta) {
            c.pausada = pausar;
        }
        cuentas::guardar(&self.datos, &self.guardadas.borrow());
        if pausar {
            self.nucleo.pausar(cuenta);
        } else {
            self.nucleo.reanudar(cuenta);
        }
        self.refrescar_ajustes_modulos();
    }

    /// Cierra la sesión de la cuenta en su servicio y la quita de Zumby con sus datos.
    pub fn quitar_cuenta(&self, cuenta: &str) {
        self.prefs.borrow_mut().sobre_mi.remove(cuenta);
        self.guardar_preferencias();
        self.guardadas.borrow_mut().retain(|c| c.id != cuenta);
        cuentas::guardar(&self.datos, &self.guardadas.borrow());
        let abiertas: Vec<String> =
            self.conversaciones.borrow().keys().filter(|(c, _)| c == cuenta).map(|(_, chat)| chat.clone()).collect();
        for chat in abiertas {
            self.cerrar_conversacion(cuenta, &chat);
        }
        if let Some(l) = self.lite() {
            for (c, chat) in l.abiertas() {
                if c == cuenta {
                    l.quitar(self, &c, &chat);
                }
            }
        }
        self.avisos.cerrar_cuenta(cuenta);
        self.estados.borrow_mut().remove(cuenta);
        self.nombres.borrow_mut().remove(cuenta);
        {
            let mut vista = self.vista.borrow_mut();
            if vista.filtro.as_deref() == Some(cuenta) {
                vista.filtro = None;
            }
        }
        self.nucleo.cerrar_sesion(cuenta);
        if let Some(a) = self.ajustes.borrow().as_ref() {
            a.avisar(t!("Cerrando la sesión…"));
        }
        self.refrescar_perfil();
        self.refrescar_modulos();
        self.refrescar_chats();
        self.refrescar_ajustes_modulos();
    }

    /// Abre (o trae al frente) la conversación de un chat.
    /// La pestaña de la lista (`None`, en el modo lite: todo junto) y la cuenta por la que se filtra.
    fn donde_se_busca(&self) -> (Option<i32>, Option<String>) {
        if self.lite().is_some() {
            return (None, None);
        }
        let vista = self.vista.borrow();
        (Some(vista.pestana), vista.filtro.clone())
    }

    fn abrir_conversacion(self: &Rc<Self>, cuenta: &str, chat: &str) -> Option<Rc<Conversacion>> {
        // Su aviso ya no hace falta.
        self.avisos.cerrar(cuenta, chat);
        let clave = (cuenta.to_string(), chat.to_string());
        let abierta = self.conversaciones.borrow().get(&clave).cloned();
        if let Some(c) = abierta {
            c.ventana.window().set_minimized(false);
            let _ = crate::mostrar(&c.ventana);
            return Some(c);
        }
        // En el modo lite, en una pestaña.
        if let Some(l) = self.lite() {
            return l.abrir_pestana(self, cuenta, chat);
        }
        self.abrir_ventana(cuenta, chat)
    }

    /// Abre la conversación en su propia ventana (modo clásico o «Abrir en ventana» del lite).
    fn abrir_ventana(self: &Rc<Self>, cuenta: &str, chat: &str) -> Option<Rc<Conversacion>> {
        let clave = (cuenta.to_string(), chat.to_string());
        let resumen = match self.nucleo.chat(cuenta, chat) {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(e) => {
                eprintln!("[zumby] no se pudo leer el chat: {e}");
                return None;
            }
        };
        let posicion = self.abiertas.get();
        self.abiertas.set(posicion + 1);
        match Conversacion::abrir(self, cuenta, &resumen, posicion) {
            Ok(c) => {
                self.conversaciones.borrow_mut().insert(clave, c.clone());
                Some(c)
            }
            Err(e) => {
                eprintln!("[zumby] no se pudo abrir la conversación: {e}");
                None
            }
        }
    }

    /// Cierra y destruye la ventana de un chat (no se oculta, §5).
    pub fn cerrar_conversacion(&self, cuenta: &str, chat: &str) {
        if let Some(l) = self.lite()
            && l.tiene(cuenta, chat)
        {
            l.quitar(self, cuenta, chat);
            return;
        }
        self.parar_nota_de(cuenta, chat);
        let clave = (cuenta.to_string(), chat.to_string());
        let quitada = self.conversaciones.borrow_mut().remove(&clave);
        let Some(c) = quitada else { return };
        let _ = c.ventana.hide();
        c.desmontar(self);
        // Se suelta fuera del callback que la está cerrando.
        Timer::single_shot(Duration::ZERO, move || drop(c));
    }

    pub fn pedir_correccion(&self, ventana: &VentanaConversacion) {
        let peticion = PeticionCorrector { texto: ventana.get_borrador().to_string(), ventana: ventana.as_weak() };
        let _ = self.corrector.send(peticion);
    }

    /// `lista.png` (o `moderno.png`), `<cuenta>-<chat>.png` y `estados.png`.
    fn capturar_todas(&self, carpeta: &Path) {
        if let Err(e) = std::fs::create_dir_all(carpeta) {
            return eprintln!("[zumby] no se pudo crear {}: {e}", carpeta.display());
        }
        match self.lite() {
            Some(l) => guardar_captura(l.ventana.window(), &carpeta.join("moderno.png")),
            None => guardar_captura(self.principal.window(), &carpeta.join("lista.png")),
        }
        for ((cuenta, chat), c) in self.conversaciones.borrow().iter() {
            guardar_captura(c.ventana.window(), &carpeta.join(format!("{cuenta}-{chat}.png")));
        }
        historias::capturar(self, &carpeta.join("estados.png"));
    }

    fn capturar(&self, chat: &str, ruta: &Path) {
        let clave = (CUENTA_PRUEBAS.to_string(), chat.to_string());
        let Some(c) = self.conversaciones.borrow().get(&clave).cloned() else { return };
        guardar_captura(c.ventana.window(), ruta);
        // Con el visor de fotos abierto (--pulsar en una foto), también el visor.
        if let Some(v) = self.visor.borrow().as_ref() {
            let nombre = format!("{}-visor.png", ruta.file_stem().unwrap_or_default().to_string_lossy());
            guardar_captura(v.ventana.window(), &ruta.with_file_name(nombre));
        }
    }
}

struct PeticionCorrector {
    texto: String,
    ventana: slint::Weak<VentanaConversacion>,
}

/// El idioma de lo elegido en Ajustes: «es», «en» o vacío (el del sistema).
fn idioma_elegido(idioma: &str) -> zumby_i18n::Idioma {
    if idioma.is_empty() { zumby_i18n::Idioma::del_sistema() } else { zumby_i18n::Idioma::de(idioma) }
}

/// Pone el idioma en los textos del código y en los de las ventanas.
fn poner_idioma(idioma: &str) {
    let idioma = idioma_elegido(idioma);
    zumby_i18n::poner(idioma);
    // Para Slint, el español es el idioma del código («»).
    let de_slint = if idioma == zumby_i18n::Idioma::Espanol { "" } else { idioma.codigo() };
    if let Err(e) = slint::select_bundled_translation(de_slint) {
        eprintln!("[zumby] no se pudo cambiar el idioma de las ventanas: {e}");
    }
}

/// El corrector tarda ~60 ms en sugerir: corre en su propio hilo (§5).
/// El diccionario se carga la primera vez y al cambiar de idioma.
fn hilo_corrector(recursos: PathBuf) -> mpsc::Sender<PeticionCorrector> {
    let (tx, rx) = mpsc::channel::<PeticionCorrector>();
    std::thread::Builder::new()
        .name("corrector".into())
        .spawn(move || {
            let mut cargado = None;
            while let Ok(peticion) = rx.recv() {
                let idioma = zumby_i18n::actual();
                if cargado.as_ref().is_none_or(|(i, _)| *i != idioma) {
                    let corrector = corrector::Corrector::cargar(&recursos, idioma)
                        .inspect_err(|e| eprintln!("[zumby] sin corrector ortográfico ({e})"))
                        .ok();
                    cargado = Some((idioma, corrector));
                }
                let Some((_, Some(corrector))) = &cargado else { continue };
                let dudosas = corrector.revisar(&peticion.texto, 4);
                let texto = peticion.texto;
                let _ = peticion.ventana.upgrade_in_event_loop(move |v| {
                    // Si el usuario ha seguido escribiendo, el resultado ya no vale.
                    if v.get_borrador().as_str() == texto {
                        Conversacion::poner_dudosas(&v, dudosas);
                    }
                });
            }
        })
        .expect("no se pudo crear el hilo del corrector");
    tx
}

pub fn nombre_cuenta(cuenta: &str) -> String {
    cuentas::nombre(cuenta)
}

pub fn etiqueta_cuenta(cuenta: &str) -> (String, Color) {
    cuentas::etiqueta(cuenta)
}

/// Abre un enlace de una conversación de `cuenta`: las invitaciones de Telegram, en Zumby; lo
/// demás, en el navegador.
pub fn abrir_web(cuenta: &str, url: &str) {
    let app = APP.with(|a| a.borrow().clone());
    match (enlaces::invitacion(url), app) {
        (Some(enlace), Some(app)) if !cuenta.starts_with("wa") => descubrir::abrir_invitacion(&app, cuenta, &enlace),
        _ => abrir_enlace(url),
    }
}

/// Abre un enlace en el navegador del sistema. Solo http y https.
pub fn abrir_enlace(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        eprintln!("[zumby] enlace no admitido (solo http y https)");
        return;
    }
    let resultado = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = resultado {
        eprintln!("[zumby] no se pudo abrir {url}: {e}");
    }
}

/// Carpeta del repositorio (solo existe al desarrollar).
/// Pide permiso para las notificaciones del sistema y pone en Ajustes si se tiene.
fn preparar_notificaciones() {
    sistema::preparar_notificaciones(|_| {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.refrescar_ajustes();
            }
        });
    });
}

fn repositorio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Datos de la app y si son de desarrollo: `datos-dev/app` mientras se desarrolla (el módulo de
/// pruebas no debe mezclarse con cuentas reales); si no, la carpeta de datos del sistema.
fn carpeta_datos() -> (PathBuf, bool) {
    if !sistema::DISTRIBUIDA {
        let desarrollo = repositorio().join("datos-dev");
        if desarrollo.is_dir() {
            return (desarrollo.join("app"), true);
        }
    }
    (dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("dev.klausus.zumby"), false)
}

/// Fuente de emojis y diccionarios: dentro de la app o, al desarrollar, en `datos-dev/descargas`.
fn carpeta_recursos() -> PathBuf {
    if sistema::DISTRIBUIDA {
        return sistema::recursos_incluidos(&carpeta_binarios());
    }
    std::env::var_os("ZUMBY_RECURSOS").map_or_else(|| repositorio().join("datos-dev/descargas"), PathBuf::from)
}

/// Los binarios de los módulos se instalan junto al de la app.
/// Empieza a mover la ventana (al pulsar en su barra de título propia).
pub fn arrastrar(ventana: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    ventana.with_winit_window(|w| {
        let _ = w.drag_window();
    });
}

/// Muestra una ventana, o la trae delante si ya estaba abierta. Todas se muestran con esto.
///
/// Al volver a mostrar una ventana abierta, Slint 1.19 olvida el repintado que tuviera pendiente
/// (`set_visibility`), y como ya se había pedido no lo vuelve a pedir: la ventana se queda como
/// estaba, aunque funcione, hasta que algo la obligue a dibujarse. Por eso se pide aquí otra vez.
pub fn mostrar<C: ComponentHandle + 'static>(componente: &C) -> Result<(), slint::PlatformError> {
    componente.show()?;
    componente.window().request_redraw();
    en_srgb(componente);
    Ok(())
}

/// Marca la ventana como sRGB (macOS). Slint dibuja en sRGB, y softbuffer entrega la ventana
/// como una imagen «DeviceRGB»: si la ventana no dice nada, Core Animation convierte esa imagen
/// entera al color de la pantalla **en cada fotograma, en nuestro proceso** (con vImage). Con la
/// ventana en sRGB, la conversión la hace el compositor del sistema y los colores no cambian.
/// Medido con dos animaciones y un sticker a la vez: ~50 % → ~34 % de CPU. Llamarla tras cada
/// `show()`.
pub fn en_srgb<C: ComponentHandle + 'static>(componente: &C) {
    // La ventana nativa no existe hasta que winit la crea (al arrancar el bucle de eventos o
    // poco después de `show()`): se reintenta un rato.
    fn intentar<C: ComponentHandle + 'static>(debil: slint::Weak<C>, quedan: u32) {
        let Some(c) = debil.upgrade() else { return };
        if !marcar_srgb(c.window()) && quedan > 0 {
            Timer::single_shot(Duration::from_millis(50), move || intentar(debil, quedan - 1));
        }
    }
    intentar(componente.as_weak(), 40);
}

/// Devuelve si la ventana nativa ya existía.
#[cfg(target_os = "macos")]
fn marcar_srgb(ventana: &slint::Window) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2::{class, msg_send};
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    ventana
        .with_winit_window(|w| {
            let Ok(asa) = w.window_handle() else { return };
            let RawWindowHandle::AppKit(asa) = asa.as_raw() else { return };
            // SAFETY: el `NSView` de la ventana de winit, en el hilo principal (donde llama Slint).
            unsafe {
                let vista: &NSObject = asa.ns_view.cast().as_ref();
                let nsventana: Option<Retained<NSObject>> = msg_send![vista, window];
                let srgb: Option<Retained<NSObject>> = msg_send![class!(NSColorSpace), sRGBColorSpace];
                if let (Some(v), Some(srgb)) = (nsventana, srgb) {
                    let _: () = msg_send![&*v, setColorSpace: &*srgb];
                }
            }
        })
        .is_some()
}

#[cfg(not(target_os = "macos"))]
fn marcar_srgb(_ventana: &slint::Window) -> bool {
    true
}

/// La hora en segundos desde 1970.
pub fn ahora() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `--rueda`: tras 1,5 s, `pasos` movimientos de rueda hacia arriba sobre la lista, cada 40 ms,
/// como el usuario; medio segundo después dice dónde ha quedado la lista.
fn probar_rueda(ventana: slint::Weak<VentanaConversacion>, pasos: u32) {
    use slint::platform::WindowEvent;
    let quedan = Rc::new(Cell::new(pasos));
    let reloj = Rc::new(Timer::default());
    let r = reloj.clone();
    Timer::single_shot(Duration::from_millis(1500), move || {
        let r2 = r.clone();
        r.start(TimerMode::Repeated, Duration::from_millis(40), move || {
            let Some(v) = ventana.upgrade() else { return };
            if quedan.get() == 0 {
                r2.stop();
                let v = v.as_weak();
                Timer::single_shot(Duration::from_millis(500), move || {
                    let Some(v) = v.upgrade() else { return };
                    let abajo = v.get_alto_visible() - v.get_alto_contenido();
                    eprintln!(
                        "[zumby] rueda: {:.0} px por encima del final (al final: {})",
                        v.get_desplazamiento() - abajo,
                        v.invoke_esta_al_final()
                    );
                });
                return;
            }
            quedan.set(quedan.get() - 1);
            let tamano = v.window().size().to_logical(v.window().scale_factor());
            let position = slint::LogicalPosition::new(tamano.width / 3.0, tamano.height / 3.0);
            v.window().dispatch_event(WindowEvent::PointerMoved { position });
            v.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y: 12.0 });
        });
    });
}

/// `--maximizar`: pone la ventana a la derecha, la maximiza y la restaura. Tras cada paso apunta
/// durante 0,6 s, cada 20 ms, dónde está y su tamaño (si cambian): así se ve si pasa por
/// posiciones intermedias. (Cuándo dibuja no se puede saber: el renderizador por CPU no tiene
/// `set_rendering_notifier`.)
fn probar_maximizar(ventana: slint::Weak<VentanaConversacion>) {
    let desde: Rc<Cell<Option<std::time::Instant>>> = Rc::default();
    let medida = |v: &VentanaConversacion| {
        let w = v.window();
        let (p, t) = (w.position().to_logical(w.scale_factor()), w.size().to_logical(w.scale_factor()));
        format!("en ({:.0}, {:.0}), {:.0}×{:.0}", p.x, p.y, t.width, t.height)
    };
    let pasos: [(u64, &str); 4] = [(800, "a la derecha"), (1500, "maximizar"), (3000, "restaurar"), (4500, "fin")];
    for (ms, paso) in pasos {
        let (v, desde) = (ventana.clone(), desde.clone());
        Timer::single_shot(Duration::from_millis(ms), move || {
            let Some(v) = v.upgrade() else { return };
            match paso {
                "a la derecha" => {
                    v.window().set_position(slint::LogicalPosition::new(950.0, 200.0));
                    return;
                }
                "fin" => {
                    desde.set(None);
                    return;
                }
                _ => {}
            }
            eprintln!("[zumby] {paso}, desde {}", medida(&v));
            desde.set(Some(std::time::Instant::now()));
            alternar_maximizada(v.window());
            let ultima = Rc::new(RefCell::new(String::new()));
            for paso_ms in (0..=600u64).step_by(20) {
                let (v, desde, ultima) = (v.as_weak(), desde.clone(), ultima.clone());
                Timer::single_shot(Duration::from_millis(paso_ms), move || {
                    let (Some(v), Some(t)) = (v.upgrade(), desde.get()) else { return };
                    let ahora = medida(&v);
                    if *ultima.borrow() != ahora {
                        eprintln!("[zumby]   +{:>3} ms ventana {ahora}", t.elapsed().as_millis());
                        *ultima.borrow_mut() = ahora;
                    }
                });
            }
        });
    }
}

/// Maximiza la ventana o la devuelve a su tamaño.
///
/// En macOS se hace con el propio `NSWindow`, hasta la zona visible de su pantalla (sin tapar
/// la barra de menús ni el Dock), y se guarda el marco anterior para volver. **Sin animación**:
/// mientras macOS anima el marco (~0,35 s) el hilo principal está ocupado y Slint no redibuja, así
/// que el contenido se quedaba a su tamaño anterior pegado arriba a la izquierda y parecía que la
/// ventana se movía a la esquina y luego crecía (pasaba igual con el maximizar de winit). Sin
/// animación cambia de una vez y se redibuja en el siguiente fotograma.
#[cfg(target_os = "macos")]
pub fn alternar_maximizada(ventana: &slint::Window) {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::NSObject;
    use objc2_core_foundation::CGRect;
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    thread_local! {
        /// Marco de cada ventana antes de maximizarla (por la dirección de su `NSWindow`).
        static MARCOS: RefCell<HashMap<usize, CGRect>> = RefCell::default();
    }
    let casi_igual = |a: CGRect, b: CGRect| {
        (a.origin.x - b.origin.x).abs() < 2.0
            && (a.origin.y - b.origin.y).abs() < 2.0
            && (a.size.width - b.size.width).abs() < 2.0
            && (a.size.height - b.size.height).abs() < 2.0
    };
    ventana.with_winit_window(|w| {
        let Ok(asa) = w.window_handle() else { return };
        let RawWindowHandle::AppKit(asa) = asa.as_raw() else { return };
        // SAFETY: el `NSView` de la ventana de winit y su `NSWindow`, en el hilo principal.
        unsafe {
            let vista: &NSObject = asa.ns_view.cast().as_ref();
            let Some(v): Option<Retained<NSObject>> = msg_send![vista, window] else { return };
            let Some(pantalla): Option<Retained<NSObject>> = msg_send![&*v, screen] else { return };
            let visible: CGRect = msg_send![&*pantalla, visibleFrame];
            let marco: CGRect = msg_send![&*v, frame];
            let clave = Retained::as_ptr(&v) as usize;
            let destino = if casi_igual(marco, visible) {
                // Ya está maximizada: vuelve a su marco (o, si no se sabe, se queda).
                match MARCOS.with(|m| m.borrow_mut().remove(&clave)) {
                    Some(anterior) => anterior,
                    None => return,
                }
            } else {
                MARCOS.with(|m| m.borrow_mut().insert(clave, marco));
                visible
            };
            let _: () = msg_send![&*v, setFrame: destino, display: true, animate: false];
        }
    });
}

/// Pone el número del Dock («999+» si pasa de mil); con 0, lo quita.
#[cfg(target_os = "macos")]
fn contador_dock(total: u64) {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, NSObject};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let texto = match total {
        0 => None,
        1..=999 => Some(NSString::from_str(&total.to_string())),
        _ => Some(NSString::from_str("999+")),
    };
    // SAFETY: `NSApplication` y su `NSDockTile`, desde el hilo principal (el de la interfaz).
    unsafe {
        let clase: &AnyClass = class!(NSApplication);
        let app: Retained<NSObject> = msg_send![clase, sharedApplication];
        let Some(dock): Option<Retained<NSObject>> = msg_send![&*app, dockTile] else { return };
        let _: () = msg_send![&*dock, setBadgeLabel: texto.as_deref()];
    }
}

/// TODO: Windows (superposición en la barra de tareas, `ITaskbarList3::SetOverlayIcon`) y Linux
/// (Unity LauncherEntry, que solo entienden algunos escritorios).
#[cfg(not(target_os = "macos"))]
fn contador_dock(_total: u64) {}

#[cfg(not(target_os = "macos"))]
pub fn alternar_maximizada(ventana: &slint::Window) {
    ventana.set_maximized(!ventana.is_maximized());
}

/// Abre un fichero con la aplicación que tenga asociada el sistema.
pub fn abrir_con_sistema(ruta: &Path) -> Result<(), String> {
    let resultado = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(ruta).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("explorer").arg(ruta).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(ruta).spawn()
    };
    resultado.map(|_| ()).map_err(|e| e.to_string())
}

fn carpeta_binarios() -> PathBuf {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default()
}

/// Captura de una ventana (`take_snapshot`, sin permisos de grabar la pantalla).
fn guardar_captura(ventana: &slint::Window, ruta: &Path) {
    let resultado = ventana.take_snapshot().map_err(|e| e.to_string()).and_then(|captura| {
        guardar_png(ruta, captura.width(), captura.height(), captura.as_bytes()).map_err(|e| e.to_string())
    });
    match resultado {
        Ok(()) => eprintln!("[zumby] captura guardada en {}", ruta.display()),
        Err(e) => eprintln!("[zumby] no se pudo guardar la captura: {e}"),
    }
}

/// Guarda una imagen RGBA como PNG sin comprimir (solo para las capturas de prueba, sin
/// añadir una dependencia de imágenes a la app).
fn guardar_png(ruta: &Path, ancho: u32, alto: u32, rgba: &[u8]) -> std::io::Result<()> {
    fn crc(datos: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in datos {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn trozo(salida: &mut Vec<u8>, tipo: &[u8; 4], datos: &[u8]) {
        salida.extend_from_slice(&(datos.len() as u32).to_be_bytes());
        let inicio = salida.len();
        salida.extend_from_slice(tipo);
        salida.extend_from_slice(datos);
        let c = crc(&salida[inicio..]);
        salida.extend_from_slice(&c.to_be_bytes());
    }
    // Cada fila con su byte de filtro, en bloques "stored" (sin comprimir) de zlib.
    let mut crudo = Vec::with_capacity((ancho as usize * 4 + 1) * alto as usize);
    for fila in rgba.chunks(ancho as usize * 4) {
        crudo.push(0);
        crudo.extend_from_slice(fila);
    }
    let mut zlib = vec![0x78, 0x01];
    let bloques: Vec<&[u8]> = crudo.chunks(65_535).collect();
    for (i, bloque) in bloques.iter().enumerate() {
        zlib.push(u8::from(i + 1 == bloques.len()));
        let n = bloque.len() as u16;
        zlib.extend_from_slice(&n.to_le_bytes());
        zlib.extend_from_slice(&(!n).to_le_bytes());
        zlib.extend_from_slice(bloque);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &crudo {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut cabecera = Vec::new();
    cabecera.extend_from_slice(&ancho.to_be_bytes());
    cabecera.extend_from_slice(&alto.to_be_bytes());
    cabecera.extend_from_slice(&[8, 6, 0, 0, 0]);
    trozo(&mut png, b"IHDR", &cabecera);
    trozo(&mut png, b"IDAT", &zlib);
    trozo(&mut png, b"IEND", &[]);
    std::fs::write(ruta, png)
}
