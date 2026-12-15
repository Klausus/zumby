//! `zumby-app`: la interfaz nativa (Slint).
//!
//! Arranca el núcleo con la cuenta de pruebas (`zumby-mod-fake`), muestra la lista de chats y
//! abre una ventana de conversación por chat (modo clásico, §5) con doble clic.
//!
//! Uso: `cargo run --release -p zumby-app -- [opciones]`
//!   --render cpu|gpu      cpu: renderizador por software (por defecto; menos RAM)
//!                         gpu: aceleración gráfica con OpenGL (más RAM, menos CPU)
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
//!   --salir-tras S        sale a los S segundos (para medir)
//!
//! `SLINT_BACKEND` tiene prioridad sobre `--render`. `ZUMBY_RECURSOS` indica dónde están la
//! fuente de emojis y el diccionario (por defecto, `datos-dev/descargas` en el repositorio).

slint::include_modules!();

mod conversacion;
mod corrector;
mod markdown;
mod sonido;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::{Color, ComponentHandle, ModelRc, Timer, VecModel};
use zumby_core::clave::Clave;
use zumby_core::nucleo::{Aviso, DescripcionCuenta, Nucleo};
use zumby_core::supervisor::EstadoCuenta;

use conversacion::Conversacion;

/// La cuenta de pruebas, la única por ahora.
const CUENTA_PRUEBAS: &str = "fake-1";

struct Opciones {
    render_gpu: bool,
    datos: Option<PathBuf>,
    llavero: bool,
    mensajes_cada: u64,
    abrir: Option<String>,
    captura: Option<PathBuf>,
    subir: bool,
    enviar: Option<String>,
    salir_tras: Option<u64>,
}

fn opciones() -> Opciones {
    let mut o = Opciones {
        render_gpu: false,
        datos: None,
        llavero: false,
        mensajes_cada: 45,
        abrir: None,
        captura: None,
        subir: false,
        enviar: None,
        salir_tras: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--render" => o.render_gpu = args.next().as_deref() == Some("gpu"),
            "--datos" => o.datos = args.next().map(PathBuf::from),
            "--llavero" => o.llavero = true,
            "--mensajes-cada" => o.mensajes_cada = args.next().and_then(|s| s.parse().ok()).unwrap_or(45),
            "--abrir" => o.abrir = args.next(),
            "--captura" => o.captura = args.next().map(PathBuf::from),
            "--subir" => o.subir = true,
            "--enviar" => o.enviar = args.next(),
            "--salir-tras" => o.salir_tras = args.next().and_then(|s| s.parse().ok()),
            otro => eprintln!("[zumby] opción desconocida: {otro}"),
        }
    }
    o
}

/// El estado de la app. Vive en el hilo de la interfaz.
pub struct App {
    pub nucleo: Nucleo,
    principal: MainWindow,
    conversaciones: RefCell<HashMap<(String, String), Rc<Conversacion>>>,
    /// Ventanas abiertas en total (para escalonarlas).
    abiertas: Cell<usize>,
    corrector: Option<mpsc::Sender<PeticionCorrector>>,
    pub sonido: sonido::Sonido,
    /// En Wayland no se puede mover la ventana: tiembla el contenido (§8).
    pub temblor_contenido: bool,
    estado: RefCell<String>,
}

thread_local! {
    /// Los avisos del núcleo llegan desde otro hilo y se atienden aquí, en el de la interfaz.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn main() -> Result<(), Box<dyn Error>> {
    let op = opciones();

    // Renderizado elegido por el usuario (§2). Se decide antes de crear ninguna ventana.
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let renderizador = if op.render_gpu { "femtovg" } else { "software" };
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name(renderizador.into()).select()?;
    }

    let recursos = carpeta_recursos();
    if let Err(e) = registrar_emojis(&recursos) {
        eprintln!("[zumby] sin paquete de emojis ({e}); se usan los del sistema");
    }
    let corrector = match corrector::Corrector::cargar(&recursos) {
        Ok(c) => Some(hilo_corrector(c)),
        Err(e) => {
            eprintln!("[zumby] sin corrector ortográfico ({e})");
            None
        }
    };

    let (datos, desarrollo) = match &op.datos {
        Some(d) => (d.clone(), true),
        None => carpeta_datos(),
    };
    eprintln!("[zumby] datos en {}", datos.display());
    // La clave que cifra las bases (§3): del llavero, salvo al desarrollar.
    let clave =
        if desarrollo && !op.llavero { Clave::de_fichero(&datos.join("clave-dev")) } else { Clave::del_llavero() }
            .map_err(|e| format!("no se pudo obtener la clave de cifrado: {e}"))?;
    let cuentas = vec![DescripcionCuenta {
        id: CUENTA_PRUEBAS.into(),
        binario: ruta_modulo("zumby-mod-fake"),
        args: vec!["--mensajes-cada".into(), op.mensajes_cada.to_string()],
    }];
    let nucleo = Nucleo::arrancar(&datos, &clave, cuentas, |aviso| {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = APP.with(|a| a.borrow().clone()) {
                app.atender(aviso);
            }
        });
    })?;

    let principal = MainWindow::new()?;
    let app = Rc::new(App {
        nucleo,
        principal,
        conversaciones: RefCell::default(),
        abiertas: Cell::new(0),
        corrector,
        sonido: sonido::Sonido::nuevo(),
        temblor_contenido: std::env::var_os("WAYLAND_DISPLAY").is_some(),
        estado: RefCell::new("Arrancando…".into()),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));

    let debil = Rc::downgrade(&app);
    app.principal.on_abrir(move |cuenta, chat| {
        if let Some(app) = debil.upgrade() {
            app.abrir_conversacion(&cuenta, &chat);
        }
    });
    // Cerrar la lista de contactos cierra la app.
    app.principal.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    app.principal.window().set_position(slint::LogicalPosition::new(40.0, 60.0));
    app.refrescar_chats();
    app.principal.show()?;

    // Para probar sin ratón: abrir un chat y, si se pide, actuar, capturarlo y salir.
    let _automatico = op.abrir.clone().map(|chat| {
        let debil = Rc::downgrade(&app);
        let (captura, subir, enviar) = (op.captura.clone(), op.subir, op.enviar.clone());
        let t = Timer::default();
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1500), move || {
            let Some(app) = debil.upgrade() else { return };
            let mut ids = chat.split(',');
            let chat = ids.next().unwrap_or_default().to_string();
            for otro in ids {
                app.abrir_conversacion(CUENTA_PRUEBAS, otro);
            }
            let Some(c) = app.abrir_conversacion(CUENTA_PRUEBAS, &chat) else { return };
            if let Some(texto) = &enviar {
                c.ventana.invoke_enviar(texto.as_str().into());
            }
            let Some(ruta) = captura.clone() else { return };
            let antes =
                ruta.with_file_name(format!("{}-antes.png", ruta.file_stem().unwrap_or_default().to_string_lossy()));
            let espera = if enviar.is_some() { 6000 } else { 1000 };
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
                    let _ = slint::quit_event_loop();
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
    // Guarda los borradores de lo que siga abierto.
    for c in app.conversaciones.borrow().values() {
        c.guardar_borrador(&app);
    }
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

impl App {
    fn atender(self: &Rc<Self>, aviso: Aviso) {
        match aviso {
            Aviso::Estado { cuenta, estado } => {
                // TODO(i18n): con Fluent (§9).
                let texto = match estado {
                    EstadoCuenta::Arrancando => "conectando…".to_string(),
                    EstadoCuenta::Conectada { .. } => "conectada".to_string(),
                    EstadoCuenta::Reiniciando { intento, espera } => {
                        format!("se ha caído; reintento {intento} en {} s", espera.as_secs())
                    }
                    EstadoCuenta::Pausada { motivo } => format!("pausada: {motivo}"),
                    EstadoCuenta::Parada => "parada".to_string(),
                };
                *self.estado.borrow_mut() = format!("{}: {texto}", nombre_cuenta(&cuenta));
                self.refrescar_chats();
            }
            Aviso::Chats { .. } => self.refrescar_chats(),
            Aviso::Mensaje { cuenta, mensaje, nuevo, en_directo } => {
                let clave = (cuenta.clone(), mensaje.chat_id.clone());
                let abierta = self.conversaciones.borrow().get(&clave).cloned();
                match abierta {
                    // Solo la ventana que tiene ese chat abierto se entera (§5).
                    Some(c) => c.mensaje_nuevo(self, &mensaje, en_directo),
                    // Un zumbido en directo de un chat individual abre la conversación (§8; será
                    // configurable). Al abrirla ya lee el mensaje de la base, y después tiembla.
                    None if nuevo
                        && en_directo
                        && !mensaje.outgoing
                        && zumby_core::zumbido::es_zumbido(mensaje.content.text())
                        && self.es_individual(&cuenta, &mensaje.chat_id) =>
                    {
                        if let Some(c) = self.abrir_conversacion(&cuenta, &mensaje.chat_id) {
                            c.mensaje_nuevo(self, &mensaje, en_directo);
                        }
                    }
                    None => {}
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
            Aviso::Error { cuenta, texto } => eprintln!("[zumby] {cuenta}: {texto}"),
        }
    }

    fn es_individual(&self, cuenta: &str, chat: &str) -> bool {
        matches!(self.nucleo.chat(cuenta, chat), Ok(Some(c)) if c.kind == zumby_core::protocolo::ChatKind::Direct)
    }

    /// Vuelve a leer la lista de chats (unos 0,05 ms por cuenta).
    fn refrescar_chats(&self) {
        let chats = match self.nucleo.chats() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[zumby] no se pudo leer la lista de chats: {e}");
                return;
            }
        };
        let filas: Vec<ChatItem> = chats
            .iter()
            .map(|(cuenta, c)| {
                let (fondo, tinta) = conversacion::colores_avatar(&c.title);
                let (etiqueta, color_etiqueta) = etiqueta_cuenta(cuenta);
                ChatItem {
                    cuenta: cuenta.as_str().into(),
                    id: c.id.as_str().into(),
                    title: c.title.as_str().into(),
                    preview: c.last_message.clone().unwrap_or_default().into(),
                    unread: c.unread as i32,
                    iniciales: conversacion::iniciales(&c.title).into(),
                    fondo,
                    tinta,
                    etiqueta: etiqueta.into(),
                    color_etiqueta,
                }
            })
            .collect();
        let no_leidos: u32 = chats.iter().map(|(_, c)| c.unread).sum();
        self.principal.set_chats(ModelRc::new(VecModel::from(filas)));
        let estado = format!("{} · {} chats · {no_leidos} sin leer", self.estado.borrow(), chats.len());
        self.principal.set_status(estado.into());
    }

    /// Abre (o trae al frente) la conversación de un chat.
    fn abrir_conversacion(self: &Rc<Self>, cuenta: &str, chat: &str) -> Option<Rc<Conversacion>> {
        let clave = (cuenta.to_string(), chat.to_string());
        let abierta = self.conversaciones.borrow().get(&clave).cloned();
        if let Some(c) = abierta {
            c.ventana.window().set_minimized(false);
            let _ = c.ventana.show();
            return Some(c);
        }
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
        let clave = (cuenta.to_string(), chat.to_string());
        let quitada = self.conversaciones.borrow_mut().remove(&clave);
        let Some(c) = quitada else { return };
        c.guardar_borrador(self);
        let _ = c.ventana.hide();
        // Se suelta fuera del callback que la está cerrando.
        Timer::single_shot(Duration::ZERO, move || drop(c));
    }

    pub fn pedir_correccion(&self, ventana: &VentanaConversacion) {
        if let Some(corrector) = &self.corrector {
            let peticion = PeticionCorrector { texto: ventana.get_borrador().to_string(), ventana: ventana.as_weak() };
            let _ = corrector.send(peticion);
        }
    }

    fn capturar(&self, chat: &str, ruta: &Path) {
        let clave = (CUENTA_PRUEBAS.to_string(), chat.to_string());
        let Some(c) = self.conversaciones.borrow().get(&clave).cloned() else { return };
        let resultado = c.ventana.window().take_snapshot().map_err(|e| e.to_string()).and_then(|captura| {
            guardar_png(ruta, captura.width(), captura.height(), captura.as_bytes()).map_err(|e| e.to_string())
        });
        match resultado {
            Ok(()) => eprintln!("[zumby] captura guardada en {}", ruta.display()),
            Err(e) => eprintln!("[zumby] no se pudo guardar la captura: {e}"),
        }
    }
}

struct PeticionCorrector {
    texto: String,
    ventana: slint::Weak<VentanaConversacion>,
}

/// El corrector tarda ~60 ms en sugerir: corre en su propio hilo (§5).
fn hilo_corrector(corrector: corrector::Corrector) -> mpsc::Sender<PeticionCorrector> {
    let (tx, rx) = mpsc::channel::<PeticionCorrector>();
    std::thread::Builder::new()
        .name("corrector".into())
        .spawn(move || {
            while let Ok(peticion) = rx.recv() {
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

/// Nombre de la cuenta para mostrar. Saldrá de los ajustes.
pub fn nombre_cuenta(cuenta: &str) -> &'static str {
    match cuenta {
        CUENTA_PRUEBAS => "Pruebas",
        _ => "Cuenta",
    }
}

/// Etiqueta de la cuenta (texto y color). Saldrá de los ajustes (WA·P, TG…).
pub fn etiqueta_cuenta(cuenta: &str) -> (&'static str, Color) {
    match cuenta {
        CUENTA_PRUEBAS => ("FAKE", Color::from_rgb_u8(0x7a, 0x87, 0x97)),
        _ => ("", Color::from_rgb_u8(0, 0, 0)),
    }
}

/// Abre un enlace en el navegador del sistema. Solo http y https.
pub fn abrir_enlace(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        eprintln!("[zumby] enlace no admitido: {url}");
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
fn repositorio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Datos de la app y si son de desarrollo: `datos-dev/app` mientras se desarrolla (el módulo de
/// pruebas no debe mezclarse con cuentas reales); si no, la carpeta de datos del sistema.
fn carpeta_datos() -> (PathBuf, bool) {
    let desarrollo = repositorio().join("datos-dev");
    if desarrollo.is_dir() {
        return (desarrollo.join("app"), true);
    }
    (dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("dev.klausus.zumby"), false)
}

/// Fuente de emojis y diccionario. Aún no van con la app: se descargan en `datos-dev/descargas`.
fn carpeta_recursos() -> PathBuf {
    std::env::var_os("ZUMBY_RECURSOS").map_or_else(|| repositorio().join("datos-dev/descargas"), PathBuf::from)
}

/// Registra el paquete de emojis (Noto, CBDT) como familia genérica `Emoji` (§10).
fn registrar_emojis(carpeta: &Path) -> Result<(), Box<dyn Error>> {
    use slint::fontique_012::fontique;
    let t = Instant::now();
    let datos = std::fs::read(carpeta.join("NotoColorEmoji.ttf"))?;
    let mut coleccion = slint::fontique_012::shared_collection();
    let fuentes = coleccion.register_fonts(fontique::Blob::new(std::sync::Arc::new(datos)), None);
    coleccion.set_generic_families(fontique::GenericFamily::Emoji, fuentes.iter().map(|(familia, _)| *familia));
    eprintln!("[zumby] emojis de Noto registrados en {:.0?}", t.elapsed());
    Ok(())
}

/// Los binarios de los módulos se instalan junto al de la app.
fn ruta_modulo(nombre: &str) -> PathBuf {
    let carpeta = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default();
    carpeta.join(format!("{nombre}{}", std::env::consts::EXE_SUFFIX))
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
