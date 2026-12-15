//! El núcleo: une las cuentas (supervisor), sus bases de datos (almacén) y la interfaz.
//!
//! - Cada cuenta tiene su módulo vigilado por el supervisor y su base SQLite.
//! - Lo que llega de los módulos se guarda primero en la base (la fuente de verdad, §3) y
//!   después se avisa a la interfaz con un [`Aviso`]. La interfaz decide a qué ventana va
//!   (solo a la que tiene ese chat abierto, §5).
//! - La interfaz lee de la base directamente (`chats`, `historial`): cada página tarda
//!   ~0,1 ms, así que se puede llamar desde el hilo de la interfaz.
//! - Lo que habla con los módulos (enviar, marcar como leído) va en segundo plano; los
//!   errores llegan como `Aviso::Error`.
//!
//! El núcleo tiene su propio runtime de tokio: la interfaz no necesita saber nada de él.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use zumby_protocol::{
    ChatMessage, ChatSummary, FormattedText, GetHistoryParams, LoggedInEvent, MarkReadParams, MessageDeletedEvent,
    MessageEditedEvent, Notification, SendTextParams, TypingEvent, events, methods,
};

use crate::almacen::{Almacen, AlmacenError, Guardado, MensajeGuardado};
use crate::clave::Clave;
use crate::modulo::ModuloError;
use crate::supervisor::{ConfigCuenta, Cuenta, EstadoCuenta, Evento, EventoCuenta, Politica};

/// Un mensaje cuenta como "en directo" (para el temblor del zumbido, §8) si llega por el canal
/// de eventos y tiene menos de esto.
const EN_DIRECTO: i64 = 30;
/// Mensajes que se piden de cada chat la primera vez que se ve (si no hay ninguno guardado).
const HISTORIAL_INICIAL: u32 = 100;

#[derive(Debug, thiserror::Error)]
pub enum NucleoError {
    #[error(transparent)]
    Almacen(#[from] AlmacenError),
    #[error(transparent)]
    Modulo(#[from] ModuloError),
    #[error("no existe la cuenta {0}")]
    CuentaDesconocida(String),
    #[error("no se pudo preparar la carpeta de datos: {0}")]
    Carpeta(#[from] std::io::Error),
}

/// Una cuenta que el núcleo debe arrancar.
#[derive(Clone, Debug)]
pub struct DescripcionCuenta {
    /// Id de la cuenta (p. ej. `tg-1`). Da nombre a su carpeta.
    pub id: String,
    pub binario: PathBuf,
    pub args: Vec<String>,
}

/// Lo que el núcleo cuenta a la interfaz.
#[derive(Debug, Clone)]
pub enum Aviso {
    Estado {
        cuenta: String,
        estado: EstadoCuenta,
    },
    /// La lista de chats de la cuenta ha cambiado (nombres, no leídos, último mensaje…).
    Chats {
        cuenta: String,
    },
    Mensaje {
        cuenta: String,
        mensaje: ChatMessage,
        /// `false` si ya estaba guardado (p. ej. al volver a sincronizar).
        nuevo: bool,
        /// Llegado ahora mismo por el canal de eventos (no de una sincronización).
        en_directo: bool,
    },
    Editado {
        cuenta: String,
        evento: MessageEditedEvent,
    },
    Borrado {
        cuenta: String,
        evento: MessageDeletedEvent,
    },
    Escribiendo {
        cuenta: String,
        evento: TypingEvent,
    },
    Error {
        cuenta: String,
        texto: String,
    },
}

type Avisar = Arc<dyn Fn(Aviso) + Send + Sync>;

struct CuentaViva {
    cuenta: Cuenta,
    almacen: Mutex<Almacen>,
    nombre_propio: Mutex<Option<String>>,
}

struct Interno {
    cuentas: HashMap<String, CuentaViva>,
    avisar: Avisar,
}

impl Interno {
    fn cuenta(&self, id: &str) -> Result<&CuentaViva, NucleoError> {
        self.cuentas.get(id).ok_or_else(|| NucleoError::CuentaDesconocida(id.into()))
    }
}

impl CuentaViva {
    fn almacen(&self) -> MutexGuard<'_, Almacen> {
        // Si un hilo cayó con la base bloqueada, la base sigue siendo válida (SQLite es atómico).
        self.almacen.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Nucleo {
    interno: Arc<Interno>,
    runtime: Option<Runtime>,
}

impl Nucleo {
    /// Abre las bases de las cuentas y arranca sus módulos. `carpeta` es la carpeta de datos de
    /// la app; cada cuenta usa `carpeta/cuentas/<id>/` (`zumby.sqlite` para el core y `modulo/`
    /// para la sesión del módulo). Las bases se cifran con `clave`. `avisar` se llama desde otro
    /// hilo.
    pub fn arrancar(
        carpeta: &Path,
        clave: &Clave,
        cuentas: Vec<DescripcionCuenta>,
        avisar: impl Fn(Aviso) + Send + Sync + 'static,
    ) -> Result<Self, NucleoError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("zumby-nucleo")
            .enable_all()
            .build()?;
        let (tx, rx) = mpsc::unbounded_channel();

        let mut vivas = HashMap::new();
        {
            // El supervisor necesita un runtime en marcha para lanzar su tarea.
            let _dentro = runtime.enter();
            for d in cuentas {
                let carpeta_cuenta = carpeta.join("cuentas").join(&d.id);
                let carpeta_modulo = carpeta_cuenta.join("modulo");
                std::fs::create_dir_all(&carpeta_modulo)?;
                let almacen = Almacen::abrir(&carpeta_cuenta.join("zumby.sqlite"), clave)?;
                let config =
                    ConfigCuenta { id: d.id.clone(), binario: d.binario, args: d.args, carpeta_datos: carpeta_modulo };
                let cuenta = Cuenta::lanzar(config, Politica::default(), tx.clone());
                vivas
                    .insert(d.id, CuentaViva { cuenta, almacen: Mutex::new(almacen), nombre_propio: Mutex::new(None) });
            }
        }

        let interno = Arc::new(Interno { cuentas: vivas, avisar: Arc::new(avisar) });
        runtime.spawn(atender_eventos(interno.clone(), rx));
        Ok(Self { interno, runtime: Some(runtime) })
    }

    /// Todos los chats de todas las cuentas, del más reciente al más antiguo.
    pub fn chats(&self) -> Result<Vec<(String, ChatSummary)>, NucleoError> {
        let mut todos = Vec::new();
        for (id, viva) in &self.interno.cuentas {
            todos.extend(viva.almacen().chats()?.into_iter().map(|c| (id.clone(), c)));
        }
        todos.sort_by(|a, b| b.1.last_activity.cmp(&a.1.last_activity).then_with(|| a.1.title.cmp(&b.1.title)));
        Ok(todos)
    }

    pub fn chat(&self, cuenta: &str, chat: &str) -> Result<Option<ChatSummary>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().chat(chat)?)
    }

    /// Una página del historial, en orden cronológico (ver [`Almacen::historial`]).
    pub fn historial(
        &self,
        cuenta: &str,
        chat: &str,
        antes: Option<&str>,
        limite: u32,
    ) -> Result<Vec<MensajeGuardado>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().historial(chat, antes, limite)?)
    }

    /// Nombre propio de la cuenta (cuando el módulo ya lo ha dicho).
    pub fn nombre_propio(&self, cuenta: &str) -> Option<String> {
        let viva = self.interno.cuentas.get(cuenta)?;
        viva.nombre_propio.lock().ok()?.clone()
    }

    pub fn borrador(&self, cuenta: &str, chat: &str) -> Result<Option<String>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().borrador(chat)?)
    }

    pub fn guardar_borrador(&self, cuenta: &str, chat: &str, texto: Option<&str>) -> Result<(), NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().guardar_borrador(chat, texto)?)
    }

    /// Envía un texto. El mensaje aparece (como `Aviso::Mensaje`) cuando el módulo lo confirma.
    pub fn enviar_texto(&self, cuenta: &str, chat: &str, texto: FormattedText) {
        let params = SendTextParams { chat_id: chat.into(), text: texto, reply_to: None };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let viva = interno.cuenta(&id)?;
            let valor = viva.cuenta.llamar(methods::SEND_TEXT, json!(params)).await?;
            let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
            guardar_y_avisar(&interno, &id, mensaje, false)
        });
    }

    /// Marca el chat como leído en la base y en el servicio.
    pub fn marcar_leido(&self, cuenta: &str, chat: &str) {
        let Ok(viva) = self.interno.cuenta(cuenta) else { return };
        match viva.almacen().marcar_leido(chat) {
            Ok(()) => (self.interno.avisar)(Aviso::Chats { cuenta: cuenta.into() }),
            Err(e) => eprintln!("[nucleo] {cuenta}: no se pudo marcar como leído: {e}"),
        }
        let params = MarkReadParams { chat_id: chat.into(), message_id: None };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            interno.cuenta(&id)?.cuenta.llamar(methods::MARK_READ, json!(params)).await?;
            Ok(())
        });
    }

    /// Vuelve a intentar con una cuenta pausada.
    pub fn reanudar(&self, cuenta: &str) {
        if let Ok(viva) = self.interno.cuenta(cuenta) {
            viva.cuenta.reanudar();
        }
    }

    /// Lanza una tarea; si falla, se avisa a la interfaz con el error.
    fn en_segundo_plano(&self, cuenta: &str, tarea: impl Future<Output = Result<(), NucleoError>> + Send + 'static) {
        let Some(runtime) = &self.runtime else { return };
        let avisar = self.interno.avisar.clone();
        let cuenta = cuenta.to_string();
        runtime.spawn(async move {
            if let Err(e) = tarea.await {
                avisar(Aviso::Error { cuenta, texto: e.to_string() });
            }
        });
    }
}

impl Drop for Nucleo {
    fn drop(&mut self) {
        // Al cerrar el runtime se sueltan los procesos de los módulos (`kill_on_drop`).
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_millis(500));
        }
    }
}

/// Atiende lo que llega del supervisor (estados y eventos de los módulos de todas las cuentas).
async fn atender_eventos(interno: Arc<Interno>, mut rx: mpsc::UnboundedReceiver<Evento>) {
    while let Some(Evento { cuenta, evento }) = rx.recv().await {
        match evento {
            EventoCuenta::Estado(estado) => {
                if matches!(estado, EstadoCuenta::Conectada { .. }) {
                    tokio::spawn(sincronizar(interno.clone(), cuenta.clone()));
                }
                (interno.avisar)(Aviso::Estado { cuenta, estado });
            }
            EventoCuenta::Modulo(notificacion) => {
                if let Err(e) = atender_evento_modulo(&interno, &cuenta, notificacion) {
                    eprintln!("[nucleo] {cuenta}: {e}");
                }
            }
        }
    }
}

fn atender_evento_modulo(interno: &Interno, cuenta: &str, n: Notification) -> Result<(), NucleoError> {
    let viva = interno.cuenta(cuenta)?;
    let params = n.params;
    let json = |e: serde_json::Error| NucleoError::Modulo(ModuloError::Json(e));
    match n.method.as_str() {
        events::MESSAGE => {
            let mensaje: ChatMessage = serde_json::from_value(params).map_err(json)?;
            let en_directo = (ahora() - mensaje.date).abs() < EN_DIRECTO;
            guardar_y_avisar(interno, cuenta, mensaje, en_directo)?;
        }
        events::MESSAGE_EDITED => {
            let evento: MessageEditedEvent = serde_json::from_value(params).map_err(json)?;
            viva.almacen().editar_mensaje(&evento.chat_id, &evento.message_id, &evento.content, evento.edit_date)?;
            (interno.avisar)(Aviso::Editado { cuenta: cuenta.into(), evento });
        }
        events::MESSAGE_DELETED => {
            let evento: MessageDeletedEvent = serde_json::from_value(params).map_err(json)?;
            for id in &evento.message_ids {
                viva.almacen().borrar_mensaje(&evento.chat_id, id)?;
            }
            (interno.avisar)(Aviso::Borrado { cuenta: cuenta.into(), evento });
        }
        events::CHAT_UPDATED => {
            let chat: ChatSummary = serde_json::from_value(params).map_err(json)?;
            viva.almacen().guardar_chats(&[chat])?;
            (interno.avisar)(Aviso::Chats { cuenta: cuenta.into() });
        }
        events::TYPING => {
            let evento: TypingEvent = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::Escribiendo { cuenta: cuenta.into(), evento });
        }
        events::LOGGED_IN => {
            let evento: LoggedInEvent = serde_json::from_value(params).map_err(json)?;
            if let Ok(mut nombre) = viva.nombre_propio.lock() {
                *nombre = Some(evento.display_name);
            }
        }
        otro => eprintln!("[nucleo] {cuenta}: evento sin atender: {otro}"),
    }
    Ok(())
}

/// Guarda un mensaje y avisa. Si es nuevo y recibido, suma un no leído al chat.
fn guardar_y_avisar(
    interno: &Interno,
    cuenta: &str,
    mensaje: ChatMessage,
    en_directo: bool,
) -> Result<(), NucleoError> {
    let viva = interno.cuenta(cuenta)?;
    let nuevo = {
        let mut almacen = viva.almacen();
        let nuevo = almacen.guardar_mensaje(&mensaje)? == Guardado::Nuevo;
        if nuevo && !mensaje.outgoing {
            almacen.sumar_no_leido(&mensaje.chat_id)?;
        }
        nuevo
    };
    (interno.avisar)(Aviso::Mensaje { cuenta: cuenta.into(), mensaje, nuevo, en_directo });
    (interno.avisar)(Aviso::Chats { cuenta: cuenta.into() });
    Ok(())
}

/// Al conectar: lista de chats y, de los que no tienen nada guardado, su historial reciente.
async fn sincronizar(interno: Arc<Interno>, cuenta: String) {
    let resultado: Result<(), NucleoError> = async {
        let viva = interno.cuenta(&cuenta)?;
        let valor = viva.cuenta.llamar(methods::LIST_CHATS, Value::Null).await?;
        let chats: Vec<ChatSummary> = serde_json::from_value(valor).map_err(ModuloError::from)?;
        viva.almacen().guardar_chats(&chats)?;
        (interno.avisar)(Aviso::Chats { cuenta: cuenta.clone() });

        for chat in &chats {
            if viva.almacen().tiene_mensajes(&chat.id)? {
                continue;
            }
            let params = GetHistoryParams { chat_id: chat.id.clone(), before: None, limit: HISTORIAL_INICIAL };
            let valor = viva.cuenta.llamar(methods::GET_HISTORY, json!(params)).await?;
            let mensajes: Vec<ChatMessage> = serde_json::from_value(valor).map_err(ModuloError::from)?;
            viva.almacen().guardar_mensajes(&mensajes)?;
        }
        (interno.avisar)(Aviso::Chats { cuenta: cuenta.clone() });
        Ok(())
    }
    .await;
    if let Err(e) = resultado {
        (interno.avisar)(Aviso::Error { cuenta: cuenta.clone(), texto: format!("al sincronizar: {e}") });
    }
}

fn ahora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
