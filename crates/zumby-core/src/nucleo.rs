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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use zumby_protocol::{
    Capabilities, ChatInfo, ChatKeyboardEvent, ChatKind, ChatMessage, ChatStories, ChatSummary, CheckCodeParams,
    CheckPasswordParams, CodeNeededEvent, ContactCard, DownloadFileParams, DownloadFileResult, FormattedText,
    GetChatInfoParams, GetHistoryParams, HistorySyncEvent, InlineQueryParams, InlineResults, LoggedInEvent,
    LoginParams, MarkReadParams, MediaKind, MessageDeletedEvent, MessageEditedEvent, MessageStatus, Notification,
    PasswordNeededEvent, PresenceEvent, PressButtonParams, PressButtonResult, QrCodeEvent, ReactStoryParams,
    ReceiptEvent, ReplyStoryParams, SendContactParams, SendInlineResultParams, SendMediaParams, SendPollParams,
    SendTextParams, SetStoryOpenParams, SetTypingParams, Story, StoryRef, TypingEvent, VoteParams, events, methods,
};
use zumby_protocol::{
    ChatRemovedEvent, CheckChatsParams, ForwardParams, FoundChat, FoundPosts, HideStoriesParams, JoinChatParams,
    JoinInviteParams, LeaveChatParams, MessageViews, MessageViewsEvent, OwnProfile, PostStoryParams, SearchPostsParams,
    SearchPublicParams, SetAboutParams, SetChatOpenParams, SetMutedParams, SetOnlineParams, StoryPermission,
    StoryViewers, StoryViewersParams, ViewMessagesParams,
};
use zumby_protocol::{
    CloseWebAppParams, OpenWebAppParams, SendWebAppDataParams, WebApp, WebAppRequestParams, WebAppSource,
};
use zumby_protocol::{DeleteParams, EditParams, MessageActions, MessageReactionsEvent, MessageRef, ReactParams};
use zumby_protocol::{FoundMessages, SearchMessagesParams};

use crate::almacen::{Almacen, AlmacenError, Encontrado, Guardado, MensajeGuardado};
use crate::clave::Clave;
use crate::modulo::ModuloError;
use crate::supervisor::{ConfigCuenta, Cuenta, EstadoCuenta, Evento, EventoCuenta, Politica};

/// Un mensaje cuenta como "en directo" (para el temblor del zumbido, §8) si llega por el canal
/// de eventos y tiene menos de esto.
const EN_DIRECTO: i64 = 30;
/// Mensajes que se piden de cada chat la primera vez que se ve (si no hay ninguno guardado).
const HISTORIAL_INICIAL: u32 = 100;
/// Al sincronizar solo se baja el historial de los chats más recientes; el resto, al abrirlos.
/// (Una cuenta real tiene cientos de chats: pedirlos todos de golpe es tráfico poco habitual.)
const CHATS_CON_HISTORIAL: usize = 30;
/// Página de mensajes antiguos que se pide al módulo cuando la base no tiene más.
const PAGINA_MODULO: u32 = 50;
/// Al ponerse al día, páginas que se piden como mucho para enlazar con lo guardado (250
/// mensajes); si no se llega, queda un hueco que se rellena al subir por la conversación.
const PAGINAS_AL_DIA: usize = 5;
/// Para saber si lo recibido enlaza con lo guardado se pide un mensaje de más: si ese ya
/// estaba, enlaza (si no, una página llena de nuevos que acaba justo donde empieza lo guardado
/// parecería un hueco).
const PAGINA_ENLACE: u32 = PAGINA_MODULO + 1;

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
    /// Empieza en pausa (la pausó el usuario o su servicio está desactivado).
    pub pausada: bool,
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
    /// Han cambiado las reacciones de un mensaje (ya guardadas).
    Reacciones {
        cuenta: String,
        chat: String,
        id: String,
    },
    /// Han cambiado las visualizaciones de publicaciones de un canal (ya guardadas).
    Vistas {
        cuenta: String,
        chat: String,
        vistas: Vec<(String, u32)>,
    },
    /// El chat ya no está: se ha dejado de seguir el canal ([`Nucleo::dejar_chat`]).
    ChatQuitado {
        cuenta: String,
        chat: String,
    },
    /// Ha cambiado el número de comentarios de unas publicaciones: (id, cuántos).
    Comentarios {
        cuenta: String,
        chat: String,
        comentarios: Vec<(String, u32)>,
    },
    /// Los comentarios pedidos con [`Nucleo::abrir_comentarios`] ya se pueden abrir: son el chat `hilo`.
    ComentariosListos {
        cuenta: String,
        hilo: String,
    },
    /// Han cambiado los estados de alguien ([`Nucleo::historias`]).
    Historias {
        cuenta: String,
    },
    /// Un estado pedido con [`Nucleo::pedir_historia`].
    Historia {
        cuenta: String,
        historia: StoryRef,
        resultado: Result<Box<Story>, String>,
    },
    /// Se ha contestado o reaccionado a un estado, o ha fallado.
    HistoriaHecho {
        cuenta: String,
        historia: StoryRef,
        resultado: Result<HechoHistoria, String>,
    },
    /// Si se puede publicar un estado ([`Nucleo::permiso_historia`]).
    PermisoHistoria {
        cuenta: String,
        resultado: Result<StoryPermission, String>,
    },
    /// Ha terminado [`Nucleo::publicar_historia`].
    HistoriaPublicada {
        cuenta: String,
        error: Option<String>,
    },
    /// Una página de quién ha visto un estado tuyo ([`Nucleo::espectadores`]).
    Espectadores {
        cuenta: String,
        historia: StoryRef,
        /// Es la primera página.
        primera: bool,
        resultado: Result<StoryViewers, String>,
    },
    /// Se ha entrado con un enlace de invitación ([`Nucleo::unirse_con_enlace`]).
    Unido {
        cuenta: String,
        enlace: String,
        chat: Box<ChatSummary>,
    },
    /// Chats públicos encontrados ([`Nucleo::buscar_publicos`]). `turno` es el de la petición.
    Publicos {
        cuenta: String,
        turno: u64,
        resultados: Result<Vec<FoundChat>, String>,
    },
    /// Los contactos de una cuenta ([`Nucleo::agenda`]).
    Agenda {
        cuenta: String,
        contactos: Result<Vec<ContactCard>, String>,
    },
    /// Ha terminado [`Nucleo::enviar_encuesta`] o [`Nucleo::enviar_contacto`].
    TarjetaEnviada {
        cuenta: String,
        chat: String,
        error: Option<String>,
    },
    /// Ha terminado [`Nucleo::reenviar`]: a qué chats ha llegado y, si alguno ha fallado, por qué.
    Reenviado {
        cuenta: String,
        chat: String,
        a: Vec<String>,
        error: Option<String>,
    },
    /// Publicaciones encontradas ([`Nucleo::buscar_publicaciones`]). `turno` es el de la petición.
    Publicaciones {
        cuenta: String,
        turno: u64,
        resultado: Result<FoundPosts, String>,
    },
    /// Mensajes guardados que se han encontrado ([`Nucleo::buscar_mensajes`]), con su cuenta.
    MensajesEncontrados {
        turno: u64,
        resultados: Vec<(String, Encontrado)>,
    },
    /// Los que ha encontrado el servicio ([`Nucleo::buscar_mensajes_en_el_servicio`]).
    MensajesDelServicio {
        cuenta: String,
        turno: u64,
        resultado: Result<FoundMessages, String>,
    },
    /// Ya está guardado el historial de alrededor de un mensaje ([`Nucleo::pedir_alrededor`]), o no
    /// se ha encontrado.
    Alrededor {
        cuenta: String,
        chat: String,
        id: String,
        hay: bool,
    },
    /// Lo que contesta un bot al pulsar un botón suyo ([`Nucleo::pulsar_boton`]).
    Boton {
        cuenta: String,
        chat: String,
        respuesta: Result<PressButtonResult, String>,
    },
    /// La mini app que se ha pedido abrir ([`Nucleo::abrir_miniapp`]); `None`, no era una mini app.
    MiniApp {
        cuenta: String,
        chat: String,
        origen: WebAppSource,
        respuesta: Result<Option<WebApp>, String>,
    },
    /// Lo que contesta el servicio a una mini app ([`Nucleo::peticion_miniapp`]).
    PeticionMiniApp {
        ventana: u64,
        id: String,
        resultado: Result<String, String>,
    },
    /// Lo que encuentra un bot ([`Nucleo::buscar_con_bot`]). `turno` es el de la petición.
    Encontrado {
        cuenta: String,
        chat: String,
        turno: u64,
        /// La página que se pidió (vacío, la primera).
        pagina: String,
        resultados: Result<InlineResults, String>,
    },
    /// Un bot pone, cambia o quita su teclado.
    Teclado {
        cuenta: String,
        evento: ChatKeyboardEvent,
    },
    /// Mensajes borrados solo para ti: ya no están en la base (se quitan de la lista).
    Quitados {
        cuenta: String,
        chat: String,
        ids: Vec<String>,
    },
    /// Qué se puede hacer con un mensaje (pedido con [`Nucleo::acciones`]); `Err` si el módulo
    /// no lo sabe decir.
    Acciones {
        cuenta: String,
        chat: String,
        id: String,
        acciones: Result<MessageActions, String>,
    },
    /// Falló algo pedido en un chat (editar, borrar); `error` ya dice qué.
    Fallo {
        cuenta: String,
        chat: String,
        error: String,
    },
    Escribiendo {
        cuenta: String,
        evento: TypingEvent,
    },
    /// Mensajes propios que pasan a entregados o leídos (ya guardado).
    Confirmados {
        cuenta: String,
        chat: String,
        ids: Vec<String>,
        estado: MessageStatus,
    },
    /// Cambia la presencia del contacto de un chat individual (no se guarda en la base).
    Presencia {
        cuenta: String,
        evento: PresenceEvent,
    },
    /// Lo que ven de ti los demás en esa cuenta.
    Perfil {
        cuenta: String,
        perfil: OwnProfile,
    },
    /// Lo que ha pasado con [`Nucleo::poner_mensaje_personal`] en una cuenta que lo admite.
    MensajePersonal {
        cuenta: String,
        error: Option<String>,
    },
    /// Por dónde va el historial que manda el móvil al vincular.
    HistorialDelMovil {
        cuenta: String,
        estado: HistorySyncEvent,
    },
    /// Han llegado mensajes antiguos de un chat (pedidos con [`Nucleo::pedir_anteriores`]) y
    /// ya están en la base. `cuantos` es 0 si el chat no tiene más.
    Anteriores {
        cuenta: String,
        chat: String,
        cuantos: usize,
    },
    /// Un chat se ha puesto al día ([`Nucleo::ponerse_al_dia`]): han entrado `nuevos` mensajes
    /// que llegaron con la app cerrada (al final o en medio).
    /// `None`: no se ha preguntado (ya lo estaba, o no hay conexión).
    AlDia {
        cuenta: String,
        chat: String,
        nuevos: Option<usize>,
    },
    /// Lo que se pidió con [`Nucleo::pedir_info`]: participantes, descripción…
    InfoChat {
        cuenta: String,
        chat: String,
        info: ChatInfo,
    },
    /// Un fichero pedido con [`Nucleo::descargar`] ya está en disco (o no se pudo bajar).
    Descargado {
        cuenta: String,
        fichero: String,
        ruta: Result<PathBuf, String>,
    },
    /// Cambia el estado de la vinculación de la cuenta.
    Login {
        cuenta: String,
        estado: EstadoLogin,
    },
    /// Terminó [`Nucleo::cerrar_sesion`]. `en_servicio` es `false` si el servicio no se
    /// enteró (cuenta en pausa o sin conexión): la sesión sigue abierta allí.
    SesionCerrada {
        cuenta: String,
        en_servicio: bool,
    },
    /// Terminó [`Nucleo::enviar_medio`]: el mensaje ya llegó como `Aviso::Mensaje`, o falló.
    Enviado {
        cuenta: String,
        chat: String,
        error: Option<String>,
    },
    Error {
        cuenta: String,
        texto: String,
    },
}

/// Un fichero para enviar con [`Nucleo::enviar_medio`].
#[derive(Debug, Clone)]
pub struct Saliente {
    pub tipo: MediaKind,
    /// Donde está ahora. El núcleo lo copia a la carpeta de la cuenta antes de mandarlo.
    pub origen: PathBuf,
    pub pie: FormattedText,
    pub duracion: u32,
    pub onda: Option<Vec<u8>>,
    pub ancho: Option<u32>,
    pub alto: Option<u32>,
    pub mime: Option<String>,
    /// Miniatura (de un vídeo). Se copia como el fichero.
    pub miniatura: Option<PathBuf>,
    /// Id del mensaje al que responde.
    pub respuesta: Option<String>,
}

/// En qué punto está la vinculación de una cuenta.
#[derive(Debug, Clone, PartialEq)]
pub enum EstadoLogin {
    /// No está vinculada: hay que llamar a [`Nucleo::vincular`].
    SinVincular,
    /// Hay que escanear este QR con el móvil (se renueva cada poco).
    Qr(String),
    /// Verificación en dos pasos: hay que mandar la contraseña ([`Nucleo::enviar_contrasena`]).
    Contrasena {
        pista: Option<String>,
        reintento: bool,
    },
    /// Vinculando con el número: hay que mandar el código ([`Nucleo::enviar_codigo`]).
    Codigo(CodeNeededEvent),
    /// Falló un paso de la vinculación (número no válido, código caducado, demasiados intentos…).
    Error(String),
    Vinculada {
        nombre: String,
    },
}

type Avisar = Arc<dyn Fn(Aviso) + Send + Sync>;

/// Lo que se ha hecho con un estado (`Aviso::HistoriaHecho`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HechoHistoria {
    Respondida,
    /// Tu reacción ahora.
    Reaccion(Option<String>),
    /// Eliminado (era tuyo).
    Eliminada,
    /// Los de esa persona, ocultos (o ya no).
    Ocultas(bool),
}

struct CuentaViva {
    cuenta: Cuenta,
    almacen: Mutex<Almacen>,
    nombre_propio: Mutex<Option<String>>,
    /// Chats que ya se han puesto al día (o se están poniendo) desde que se vinculó la cuenta:
    /// después, lo nuevo llega por eventos. Se vacía en cada `logged_in`.
    al_dia: Mutex<std::collections::HashSet<String>>,
    /// Los estados sin caducar, por chat. No se guardan: el módulo los da al vincularse.
    historias: Mutex<HashMap<String, ChatStories>>,
    /// El servicio tiene estados y ya ha contestado con ellos.
    con_historias: AtomicBool,
    /// El servicio sabe buscar en los mensajes que no están guardados.
    busca_mensajes: AtomicBool,
}

struct Interno {
    cuentas: RwLock<HashMap<String, Arc<CuentaViva>>>,
    avisar: Avisar,
    carpeta: PathBuf,
    clave: Clave,
    eventos: mpsc::UnboundedSender<Evento>,
    /// Descargas en curso (cuenta, fichero): no se pide dos veces lo mismo.
    descargando: Mutex<std::collections::HashSet<(String, String)>>,
    /// Chats abiertos (cuenta, chat) y en cuántas ventanas: al pasar de pestaña a ventana hay un
    /// momento con dos.
    abiertos: Mutex<HashMap<(String, String), u32>>,
    /// Lo último que ha dicho [`Nucleo::poner_en_linea`].
    en_linea: AtomicBool,
}

impl Interno {
    fn cuenta(&self, id: &str) -> Result<Arc<CuentaViva>, NucleoError> {
        let cuentas = self.cuentas.read().unwrap_or_else(|e| e.into_inner());
        cuentas.get(id).cloned().ok_or_else(|| NucleoError::CuentaDesconocida(id.into()))
    }

    fn todas(&self) -> Vec<(String, Arc<CuentaViva>)> {
        let cuentas = self.cuentas.read().unwrap_or_else(|e| e.into_inner());
        cuentas.iter().map(|(id, c)| (id.clone(), c.clone())).collect()
    }

    /// Abre la base de la cuenta y lanza su módulo (dentro del runtime del núcleo).
    fn abrir_cuenta(&self, d: DescripcionCuenta) -> Result<(), NucleoError> {
        let carpeta_cuenta = self.carpeta.join("cuentas").join(&d.id);
        let carpeta_modulo = carpeta_cuenta.join("modulo");
        std::fs::create_dir_all(&carpeta_modulo)?;
        let mut almacen = Almacen::abrir(&carpeta_cuenta.join("zumby.sqlite"), &self.clave)?;
        almacen.olvidar_sin_seguir()?;
        let config = ConfigCuenta {
            id: d.id.clone(),
            binario: d.binario,
            args: d.args,
            carpeta_datos: carpeta_modulo,
            clave: Some(self.clave.clone()),
            pausada: d.pausada,
        };
        let cuenta = Cuenta::lanzar(config, Politica::default(), self.eventos.clone());
        let viva = CuentaViva {
            cuenta,
            almacen: Mutex::new(almacen),
            nombre_propio: Mutex::new(None),
            al_dia: Mutex::default(),
            historias: Mutex::default(),
            con_historias: AtomicBool::new(false),
            busca_mensajes: AtomicBool::new(false),
        };
        self.cuentas.write().unwrap_or_else(|e| e.into_inner()).insert(d.id, Arc::new(viva));
        Ok(())
    }
}

impl CuentaViva {
    fn historias(&self) -> MutexGuard<'_, HashMap<String, ChatStories>> {
        self.historias.lock().unwrap_or_else(|e| e.into_inner())
    }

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
        let interno = Arc::new(Interno {
            abiertos: Mutex::default(),
            en_linea: AtomicBool::new(false),
            cuentas: RwLock::new(HashMap::new()),
            avisar: Arc::new(avisar),
            carpeta: carpeta.to_path_buf(),
            clave: clave.clone(),
            eventos: tx,
            descargando: Mutex::default(),
        });
        {
            // El supervisor necesita un runtime en marcha para lanzar su tarea.
            let _dentro = runtime.enter();
            for d in cuentas {
                interno.abrir_cuenta(d)?;
            }
        }
        runtime.spawn(atender_eventos(interno.clone(), rx));
        Ok(Self { interno, runtime: Some(runtime) })
    }

    /// Añade una cuenta con la app en marcha (p. ej. al vincular una nueva).
    pub fn anadir_cuenta(&self, d: DescripcionCuenta) -> Result<(), NucleoError> {
        let Some(runtime) = &self.runtime else { return Ok(()) };
        let _dentro = runtime.enter();
        self.interno.abrir_cuenta(d)
    }

    /// Quita una cuenta: para su módulo y, si `borrar_datos`, borra su carpeta (base y sesión).
    /// Es para cancelar una vinculación recién empezada; no desvincula del servicio.
    pub fn quitar_cuenta(&self, id: &str, borrar_datos: bool) {
        let quitada = self.interno.cuentas.write().unwrap_or_else(|e| e.into_inner()).remove(id);
        let Some(viva) = quitada else { return };
        viva.cuenta.detener();
        let carpeta = self.interno.carpeta.join("cuentas").join(id);
        let Some(runtime) = &self.runtime else { return };
        runtime.spawn(async move {
            // Espera a que el proceso del módulo haya soltado sus ficheros.
            tokio::time::sleep(Duration::from_secs(2)).await;
            drop(viva);
            if borrar_datos && let Err(e) = std::fs::remove_dir_all(&carpeta) {
                eprintln!("[nucleo] no se pudo borrar {}: {e}", carpeta.display());
            }
        });
    }

    /// Cierra la sesión en el servicio (el dispositivo desaparece de la cuenta) y quita la
    /// cuenta con sus datos. Al terminar avisa con [`Aviso::SesionCerrada`].
    pub fn cerrar_sesion(&self, id: &str) {
        let quitada = self.interno.cuentas.write().unwrap_or_else(|e| e.into_inner()).remove(id);
        let Some(viva) = quitada else { return };
        let Some(runtime) = &self.runtime else { return };
        let carpeta = self.interno.carpeta.join("cuentas").join(id);
        let avisar = self.interno.avisar.clone();
        let cuenta = id.to_string();
        runtime.spawn(async move {
            let respuesta =
                tokio::time::timeout(Duration::from_secs(15), viva.cuenta.llamar(methods::LOGOUT, Value::Null)).await;
            let en_servicio = matches!(respuesta, Ok(Ok(_)));
            if !en_servicio {
                eprintln!("[nucleo] {cuenta}: el servicio no confirmó el cierre de sesión: {respuesta:?}");
            }
            viva.cuenta.detener();
            // Espera a que el proceso del módulo haya soltado sus ficheros.
            tokio::time::sleep(Duration::from_secs(2)).await;
            drop(viva);
            if let Err(e) = std::fs::remove_dir_all(&carpeta) {
                eprintln!("[nucleo] no se pudo borrar {}: {e}", carpeta.display());
            }
            avisar(Aviso::SesionCerrada { cuenta, en_servicio });
        });
    }

    /// Para el módulo de la cuenta y la deja en pausa (sus chats se siguen viendo).
    pub fn pausar(&self, cuenta: &str) {
        if let Ok(viva) = self.interno.cuenta(cuenta) {
            viva.cuenta.pausar();
        }
    }

    /// El proceso del módulo de la cuenta, si está en marcha (para medir su memoria).
    pub fn pid(&self, cuenta: &str) -> Option<u32> {
        self.interno.cuenta(cuenta).ok()?.cuenta.pid()
    }

    /// Ids de las cuentas.
    pub fn cuentas(&self) -> Vec<String> {
        self.interno.todas().into_iter().map(|(id, _)| id).collect()
    }

    /// Todos los chats de todas las cuentas, del más reciente al más antiguo.
    pub fn chats(&self) -> Result<Vec<(String, ChatSummary)>, NucleoError> {
        let mut todos = Vec::new();
        for (id, viva) in self.interno.todas() {
            todos.extend(viva.almacen().chats()?.into_iter().map(|c| (id.clone(), c)));
        }
        todos.sort_by(|a, b| b.1.last_activity.cmp(&a.1.last_activity).then_with(|| a.1.title.cmp(&b.1.title)));
        Ok(todos)
    }

    pub fn chat(&self, cuenta: &str, chat: &str) -> Result<Option<ChatSummary>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().chat(chat)?)
    }

    /// Un mensaje guardado (p. ej. al que responde otro).
    pub fn mensaje(&self, cuenta: &str, chat: &str, id: &str) -> Result<Option<MensajeGuardado>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().mensaje(chat, id)?)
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

    /// Los mensajes de alrededor de `id`, en orden cronológico (hasta `limite` por cada lado), y si
    /// detrás ya no hay más. Vacío si `id` no está guardado.
    pub fn historial_alrededor(
        &self,
        cuenta: &str,
        chat: &str,
        id: &str,
        limite: u32,
    ) -> Result<(Vec<MensajeGuardado>, bool), NucleoError> {
        let viva = self.interno.cuenta(cuenta)?;
        let almacen = viva.almacen();
        let Some(centro) = almacen.mensaje(chat, id)? else { return Ok((Vec::new(), false)) };
        let mut v = almacen.historial(chat, Some(id), limite)?;
        v.push(centro);
        let (detras, corte) = almacen.posteriores(chat, id, limite)?;
        let fin = !corte && detras.len() < limite as usize;
        v.extend(detras);
        Ok((v, fin))
    }

    /// Los que van detrás de `id` y si ahí se corta (ver [`Almacen::posteriores`]).
    pub fn posteriores(
        &self,
        cuenta: &str,
        chat: &str,
        id: &str,
        limite: u32,
    ) -> Result<(Vec<MensajeGuardado>, bool), NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().posteriores(chat, id, limite)?)
    }

    /// Pide al servicio lo de alrededor de un mensaje y lo guarda. Avisa con `Aviso::Alrededor`.
    pub fn pedir_alrededor(&self, cuenta: &str, chat: &str, id: &str) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat, id) = (cuenta.to_string(), chat.to_string(), id.to_string());
        runtime.spawn(async move {
            let pedir = async {
                let viva = interno.cuenta(&cuenta)?;
                let params = GetHistoryParams {
                    chat_id: chat.clone(),
                    before: None,
                    around: Some(id.clone()),
                    limit: 2 * PAGINA_MODULO,
                };
                let valor = viva.cuenta.llamar(methods::GET_HISTORY, json!(params)).await?;
                let mensajes: Vec<ChatMessage> = serde_json::from_value(valor).map_err(ModuloError::from)?;
                let hay = mensajes.iter().any(|m| m.id == id);
                if hay {
                    viva.almacen().guardar_tramo(&chat, &mensajes)?;
                }
                Ok::<_, NucleoError>(hay)
            };
            let hay = pedir.await.unwrap_or_else(|e| {
                eprintln!("[nucleo] {cuenta}: no se pudo pedir el historial de alrededor de un mensaje: {e}");
                false
            });
            (interno.avisar)(Aviso::Alrededor { cuenta, chat, id, hay });
        });
    }

    /// Busca en los mensajes guardados de todas las cuentas o, con `en`, en los de un chat (cuenta,
    /// chat). No se manda nada a nadie. Llega con `Aviso::MensajesEncontrados`.
    pub fn buscar_mensajes(&self, texto: &str, en: Option<(String, String)>, limite: u32, turno: u64) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, texto) = (self.interno.clone(), texto.to_string());
        // En otro hilo: con muchos mensajes tarda decenas de milisegundos.
        runtime.spawn_blocking(move || {
            let chat = en.as_ref().map(|(_, chat)| chat.as_str());
            let mut resultados = Vec::new();
            for (id, viva) in interno.todas() {
                if en.as_ref().is_some_and(|(cuenta, _)| *cuenta != id) {
                    continue;
                }
                match viva.almacen().buscar(&texto, chat, limite) {
                    Ok(v) => resultados.extend(v.into_iter().map(|e| (id.clone(), e))),
                    Err(e) => eprintln!("[nucleo] {id}: no se pudo buscar en los mensajes: {e}"),
                }
            }
            resultados.sort_by_key(|(_, e)| std::cmp::Reverse(e.fecha));
            resultados.truncate(limite as usize);
            (interno.avisar)(Aviso::MensajesEncontrados { turno, resultados });
        });
    }

    /// Las cuentas conectadas cuyo servicio sabe buscar en los mensajes que no están guardados.
    pub fn cuentas_que_buscan(&self) -> Vec<String> {
        let mut cuentas = self.interno.todas();
        cuentas.retain(|(_, v)| v.busca_mensajes.load(Ordering::SeqCst));
        let mut ids: Vec<String> = cuentas.into_iter().map(|(id, _)| id).collect();
        ids.sort();
        ids
    }

    /// Busca en los mensajes, preguntando al servicio (que recibe el texto). Llega con
    /// `Aviso::MensajesDelServicio`.
    pub fn buscar_mensajes_en_el_servicio(
        &self,
        cuenta: &str,
        texto: &str,
        chat: Option<&str>,
        desde: &str,
        turno: u64,
    ) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        let params =
            SearchMessagesParams { query: texto.into(), chat_id: chat.map(str::to_string), offset: desde.into() };
        runtime.spawn(async move {
            let buscar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::SEARCH_MESSAGES, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = buscar.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::MensajesDelServicio { cuenta, turno, resultado });
        });
    }

    /// Guarda el chat de un mensaje encontrado por el servicio, si aún no estaba, para abrirlo.
    pub fn preparar_chat(&self, cuenta: &str, chat: &ChatSummary) -> Result<(), NucleoError> {
        let viva = self.interno.cuenta(cuenta)?;
        let mut almacen = viva.almacen();
        if almacen.chat(&chat.id)?.is_none() {
            almacen.guardar_chats(std::slice::from_ref(chat))?;
        }
        Ok(())
    }

    /// Nombre propio de la cuenta (cuando el módulo ya lo ha dicho).
    pub fn nombre_propio(&self, cuenta: &str) -> Option<String> {
        let viva = self.interno.cuenta(cuenta).ok()?;
        viva.nombre_propio.lock().ok()?.clone()
    }

    pub fn borrador(&self, cuenta: &str, chat: &str) -> Result<Option<String>, NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().borrador(chat)?)
    }

    pub fn guardar_borrador(&self, cuenta: &str, chat: &str, texto: Option<&str>) -> Result<(), NucleoError> {
        Ok(self.interno.cuenta(cuenta)?.almacen().guardar_borrador(chat, texto)?)
    }

    /// Envía un texto (con `respuesta`, en respuesta a ese mensaje). El mensaje aparece (como
    /// `Aviso::Mensaje`) cuando el módulo lo confirma.
    pub fn enviar_texto(&self, cuenta: &str, chat: &str, texto: FormattedText, respuesta: Option<String>) {
        let params = SendTextParams { chat_id: chat.into(), text: texto, reply_to: respuesta };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let viva = interno.cuenta(&id)?;
            let valor = viva.cuenta.llamar(methods::SEND_TEXT, json!(params)).await?;
            let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
            guardar_y_avisar(&interno, &id, mensaje, false)
        });
    }

    /// Reenvía mensajes de `chat` a otros de la misma cuenta, uno detrás de otro. Al terminar llega
    /// `Aviso::Reenviado`.
    pub fn reenviar(&self, cuenta: &str, chat: &str, mensajes: Vec<String>, a: Vec<String>) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let (mut hechos, mut error) = (Vec::new(), None);
            for destino in a {
                let params =
                    ForwardParams { chat_id: chat.clone(), message_ids: mensajes.clone(), to_chat_id: destino.clone() };
                let enviar = async {
                    let viva = interno.cuenta(&cuenta)?;
                    let valor = viva.cuenta.llamar(methods::FORWARD, json!(params)).await?;
                    let nuevos: Vec<ChatMessage> = serde_json::from_value(valor).map_err(ModuloError::from)?;
                    nuevos.into_iter().try_for_each(|m| guardar_y_avisar(&interno, &cuenta, m, false))
                };
                match enviar.await {
                    Ok(()) => hechos.push(destino),
                    Err(e) => error = Some(e.to_string()),
                }
            }
            (interno.avisar)(Aviso::Reenviado { cuenta, chat, a: hechos, error });
        });
    }

    /// Envía una foto, un documento, una nota de voz… Por stdio solo va la ruta (§3): el fichero
    /// se copia antes a `<cuenta>/enviados/`. Al terminar
    /// llega `Aviso::Enviado` (y antes, si fue bien, el `Aviso::Mensaje`).
    pub fn enviar_medio(&self, cuenta: &str, chat: &str, saliente: Saliente) {
        let Some(runtime) = &self.runtime else { return };
        let carpeta = self.interno.carpeta.join("cuentas").join(cuenta).join("enviados");
        let interno = self.interno.clone();
        let (id, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let resultado = async {
                let ruta = copiar_para_enviar(&saliente.origen, &carpeta)?;
                let miniatura = match &saliente.miniatura {
                    Some(m) => Some(copiar_para_enviar(m, &carpeta)?.display().to_string()),
                    None => None,
                };
                let params = SendMediaParams {
                    chat_id: chat.clone(),
                    kind: saliente.tipo,
                    path: ruta.display().to_string(),
                    thumbnail: miniatura,
                    caption: saliente.pie,
                    duration: saliente.duracion,
                    waveform: saliente.onda,
                    width: saliente.ancho,
                    height: saliente.alto,
                    mime: saliente.mime,
                    file_name: saliente.origen.file_name().map(|n| n.to_string_lossy().into_owned()),
                    reply_to: saliente.respuesta,
                };
                let viva = interno.cuenta(&id)?;
                let valor = viva.cuenta.llamar(methods::SEND_MEDIA, json!(params)).await?;
                let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
                guardar_y_avisar(&interno, &id, mensaje, false)
            }
            .await;
            let error = resultado.err().map(|e| e.to_string());
            (interno.avisar)(Aviso::Enviado { cuenta: id, chat, error });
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

    /// El usuario ha abierto o cerrado la conversación: el módulo lo sabe (y se le repite si se
    /// reinicia), porque algunos servicios solo mandan todas las novedades de los chats abiertos.
    pub fn chat_abierto(&self, cuenta: &str, chat: &str, abierto: bool) {
        {
            let mut abiertos = self.interno.abiertos.lock().unwrap_or_else(|e| e.into_inner());
            let clave = (cuenta.to_string(), chat.to_string());
            let cuantas = abiertos.entry(clave.clone()).or_default();
            *cuantas = if abierto { *cuantas + 1 } else { cuantas.saturating_sub(1) };
            let cambia = *cuantas == u32::from(abierto);
            if *cuantas == 0 {
                abiertos.remove(&clave);
            }
            if !cambia {
                return;
            }
        }
        let (Some(runtime), Ok(viva)) = (&self.runtime, self.interno.cuenta(cuenta)) else { return };
        let params = SetChatOpenParams { chat_id: chat.into(), open: abierto };
        // Si falla (sin conexión), se repite al sincronizar.
        runtime.spawn(async move {
            let _ = viva.cuenta.llamar(methods::SET_CHAT_OPEN, json!(params)).await;
        });
    }

    /// Se están viendo estas publicaciones de un canal: cuentan como vistas, y llegan las
    /// visualizaciones que tienen (`Aviso::Vistas`).
    pub fn ver_mensajes(&self, cuenta: &str, chat: &str, ids: Vec<String>) {
        let (Some(runtime), Ok(viva)) = (&self.runtime, self.interno.cuenta(cuenta)) else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = ViewMessagesParams { chat_id: chat.clone(), message_ids: ids };
        runtime.spawn(async move {
            // Sin conexión no pasa nada: se quedan las que había guardadas.
            let Ok(valor) = viva.cuenta.llamar(methods::VIEW_MESSAGES, json!(params)).await else { return };
            let vistas: Vec<MessageViews> = serde_json::from_value(valor).unwrap_or_default();
            poner_vistas(&interno, &cuenta, &viva, chat, vistas);
        });
    }

    /// Silencia un chat en el servicio, o deja de silenciarlo. El cambio llega con `Aviso::Chats`.
    pub fn silenciar(&self, cuenta: &str, chat: &str, silenciado: bool) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let params = SetMutedParams { chat_id: chat.clone(), muted: silenciado };
            let hecho = async {
                interno.cuenta(&cuenta)?.cuenta.llamar(methods::SET_MUTED, json!(params)).await?;
                Ok::<_, NucleoError>(())
            };
            if let Err(e) = hecho.await {
                // TODO(i18n): con Fluent (§9).
                (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo cambiar: {e}") });
            }
        });
    }

    /// Deja de seguir un canal (o sale de un grupo): se quita también de aquí, con lo guardado, y
    /// llega `Aviso::ChatQuitado`. Si falla, `Aviso::Fallo` y todo se queda como estaba.
    pub fn dejar_chat(&self, cuenta: &str, chat: &str) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let params = LeaveChatParams { chat_id: chat.clone() };
            let hecho = async {
                let viva = interno.cuenta(&cuenta)?;
                viva.cuenta.llamar(methods::LEAVE_CHAT, json!(params)).await?;
                viva.almacen().quitar_chat(&chat)?;
                Ok::<_, NucleoError>(())
            };
            match hecho.await {
                Ok(()) => {
                    (interno.avisar)(Aviso::ChatQuitado { cuenta: cuenta.clone(), chat });
                    (interno.avisar)(Aviso::Chats { cuenta });
                }
                Err(e) => {
                    let error = format!("No se pudo salir: {e}");
                    (interno.avisar)(Aviso::Fallo { cuenta, chat, error });
                }
            }
        });
    }

    /// Busca canales, grupos, bots y personas en el servicio (sin texto, lo que recomienda). Llegan con
    /// `Aviso::Publicos` y el mismo `turno`.
    pub fn buscar_publicos(&self, cuenta: &str, texto: &str, turno: u64) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let cuenta = cuenta.to_string();
        let params = SearchPublicParams { query: texto.into() };
        runtime.spawn(async move {
            let buscar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::SEARCH_PUBLIC, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultados = buscar.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Publicos { cuenta, turno, resultados });
        });
    }

    /// Busca en las publicaciones de los canales públicos. `desde` es el `next_offset` de la página
    /// anterior. Llega con `Aviso::Publicaciones`.
    pub fn buscar_publicaciones(&self, cuenta: &str, texto: &str, desde: &str, turno: u64) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let cuenta = cuenta.to_string();
        let params = SearchPostsParams { query: texto.into(), offset: desde.into() };
        runtime.spawn(async move {
            let buscar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::SEARCH_POSTS, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = buscar.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Publicaciones { cuenta, turno, resultado });
        });
    }

    /// Los estados sin caducar de todas las cuentas.
    pub fn historias(&self) -> Vec<(String, ChatStories)> {
        let cuentas = self.interno.todas();
        cuentas
            .iter()
            .flat_map(|(id, v)| v.historias().values().map(|h| (id.clone(), h.clone())).collect::<Vec<_>>())
            .collect()
    }

    /// Las cuentas conectadas en las que se pueden publicar estados.
    pub fn cuentas_con_historias(&self) -> Vec<String> {
        let mut cuentas = self.interno.todas();
        cuentas.retain(|(_, v)| v.con_historias.load(Ordering::SeqCst));
        cuentas.into_iter().map(|(id, _)| id).collect()
    }

    /// Pregunta si se puede publicar un estado ahora. Llega con `Aviso::PermisoHistoria`.
    pub fn permiso_historia(&self, cuenta: &str) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let pedir = async {
                let valor = interno.cuenta(&cuenta)?.cuenta.llamar(methods::CAN_POST_STORY, Value::Null).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::PermisoHistoria { cuenta, resultado });
        });
    }

    /// Publica un estado con un fichero ya preparado (se copia: el original se puede borrar cuando
    /// llegue `Aviso::HistoriaPublicada`).
    pub fn publicar_historia(&self, cuenta: &str, mut nueva: PostStoryParams) {
        let Some(runtime) = &self.runtime else { return };
        let carpeta = self.interno.carpeta.join("cuentas").join(cuenta).join("enviados");
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let publicar = async {
                nueva.path = copiar_para_enviar(Path::new(&nueva.path), &carpeta)?.display().to_string();
                interno.cuenta(&cuenta)?.cuenta.llamar(methods::POST_STORY, json!(nueva)).await?;
                Ok::<_, NucleoError>(())
            };
            let error = publicar.await.err().map(|e| e.to_string());
            (interno.avisar)(Aviso::HistoriaPublicada { cuenta, error });
        });
    }

    /// Elimina un estado tuyo, para todos. Termina con `Aviso::HistoriaHecho`.
    pub fn eliminar_historia(&self, cuenta: &str, historia: StoryRef) {
        let params = json!(historia);
        self.hacer_con_historia(cuenta, historia, methods::DELETE_STORY, params, HechoHistoria::Eliminada);
    }

    /// Oculta (o deja de ocultar) en el servicio los estados de quien publicó este. Termina con
    /// `Aviso::HistoriaHecho`.
    pub fn ocultar_historias(&self, cuenta: &str, historia: StoryRef, ocultar: bool) {
        let params = json!(HideStoriesParams { chat_id: historia.chat_id.clone(), hidden: ocultar });
        self.hacer_con_historia(cuenta, historia, methods::HIDE_STORIES, params, HechoHistoria::Ocultas(ocultar));
    }

    fn hacer_con_historia(
        &self,
        cuenta: &str,
        historia: StoryRef,
        metodo: &'static str,
        params: Value,
        hecho: HechoHistoria,
    ) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let hacer = async {
                interno.cuenta(&cuenta)?.cuenta.llamar(metodo, params).await?;
                Ok::<_, NucleoError>(hecho)
            };
            let resultado = hacer.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::HistoriaHecho { cuenta, historia, resultado });
        });
    }

    /// Quién ha visto un estado tuyo, desde `desde` (vacío, los primeros). Llega con
    /// `Aviso::Espectadores`.
    pub fn espectadores(&self, cuenta: &str, historia: StoryRef, desde: String) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let primera = desde.is_empty();
            let params = StoryViewersParams { story_id: historia.story_id.clone(), offset: desde };
            let pedir = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::STORY_VIEWERS, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Espectadores { cuenta, historia, primera, resultado });
        });
    }

    /// Pide un estado entero, sin que cuente como visto. Llega con `Aviso::Historia`.
    pub fn pedir_historia(&self, cuenta: &str, historia: StoryRef) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let pedir = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::GET_STORY, json!(historia)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Historia { cuenta, historia, resultado });
        });
    }

    /// Se empieza o se deja de ver un estado. Al empezar cuenta como visto: quien lo publicó puede
    /// saberlo.
    pub fn historia_abierta(&self, cuenta: &str, historia: StoryRef, abierta: bool) {
        let (interno, id) = (self.interno.clone(), cuenta.to_string());
        self.en_segundo_plano(cuenta, async move {
            let params = SetStoryOpenParams { chat_id: historia.chat_id, story_id: historia.story_id, open: abierta };
            interno.cuenta(&id)?.cuenta.llamar(methods::SET_STORY_OPEN, json!(params)).await?;
            Ok(())
        });
    }

    /// Pone tu reacción a un estado, o la quita (`None`). Termina con `Aviso::HistoriaHecho`.
    pub fn reaccionar_historia(&self, cuenta: &str, historia: StoryRef, emoji: Option<String>) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let params = ReactStoryParams {
                chat_id: historia.chat_id.clone(),
                story_id: historia.story_id.clone(),
                emoji: emoji.clone(),
            };
            let hacer = async {
                interno.cuenta(&cuenta)?.cuenta.llamar(methods::REACT_STORY, json!(params)).await?;
                Ok::<_, NucleoError>(HechoHistoria::Reaccion(emoji))
            };
            let resultado = hacer.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::HistoriaHecho { cuenta, historia, resultado });
        });
    }

    /// Contesta a un estado: el mensaje va al chat con quien lo publicó. Termina con
    /// `Aviso::HistoriaHecho`.
    pub fn responder_historia(&self, cuenta: &str, historia: StoryRef, texto: FormattedText) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let params = ReplyStoryParams {
                chat_id: historia.chat_id.clone(),
                story_id: historia.story_id.clone(),
                text: texto,
            };
            let hacer = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::REPLY_STORY, json!(params)).await?;
                let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
                guardar_y_avisar(&interno, &cuenta, mensaje, false)?;
                Ok::<_, NucleoError>(HechoHistoria::Respondida)
            };
            let resultado = hacer.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::HistoriaHecho { cuenta, historia, resultado });
        });
    }

    /// Prepara un chat encontrado para abrirlo sin seguirlo: se guarda aparte de la lista y se
    /// olvida al volver a arrancar. Si ya se sigue, no cambia nada.
    pub fn ver_publico(&self, cuenta: &str, canal: &ChatSummary) -> Result<(), NucleoError> {
        let viva = self.interno.cuenta(cuenta)?;
        if viva.almacen().chat(&canal.id)?.is_some_and(|c| !c.not_joined) {
            return Ok(());
        }
        viva.almacen().guardar_chats(&[ChatSummary { not_joined: true, ..canal.clone() }])?;
        // Mientras no esté abierto, el servicio no manda sus novedades: se piden cada vez.
        viva.al_dia.lock().unwrap_or_else(|e| e.into_inner()).remove(&canal.id);
        Ok(())
    }

    /// Prepara los comentarios de una publicación como un chat aparte, que no sale en la lista y se
    /// olvida al volver a arrancar. Llega `Aviso::ComentariosListos` o, si no se puede, `Aviso::Fallo`.
    pub fn abrir_comentarios(&self, cuenta: &str, chat: &str, id: &str) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = MessageRef { chat_id: chat.clone(), message_id: id.into() };
        runtime.spawn(async move {
            let hecho = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::OPEN_COMMENTS, json!(params)).await?;
                let resumen: ChatSummary = serde_json::from_value(valor).map_err(ModuloError::from)?;
                let hilo = resumen.id.clone();
                // TODO(i18n): con Fluent (§9).
                let title = format!("Comentarios · {}", resumen.title);
                // Silenciado: no se avisa de lo que comentan otros.
                let resumen = ChatSummary { title, not_joined: true, comments: true, muted: true, ..resumen };
                viva.almacen().guardar_chats(&[resumen])?;
                viva.al_dia.lock().unwrap_or_else(|e| e.into_inner()).remove(&hilo);
                Ok::<_, NucleoError>(hilo)
            };
            // TODO(i18n): con Fluent (§9).
            (interno.avisar)(match hecho.await {
                Ok(hilo) => Aviso::ComentariosListos { cuenta, hilo },
                Err(e) => Aviso::Fallo { cuenta, chat, error: format!("No se pudieron abrir los comentarios: {e}") },
            });
        });
    }

    /// Sigue un canal o entra en un grupo. Pasa a la lista con `Aviso::Chats`; si falla o falta que
    /// lo acepten, `Aviso::Fallo`.
    pub fn unirse(&self, cuenta: &str, chat: &str) {
        let params = json!(JoinChatParams { chat_id: chat.into() });
        self.entrar(cuenta, chat, methods::JOIN_CHAT, params, None);
    }

    /// Entra en un canal o grupo privado con su enlace. Además de `Aviso::Chats`, llega
    /// `Aviso::Unido`. Los fallos llevan el chat vacío, porque aún no se sabe cuál es.
    pub fn unirse_con_enlace(&self, cuenta: &str, enlace: &str) {
        let params = json!(JoinInviteParams { link: enlace.into() });
        self.entrar(cuenta, "", methods::JOIN_INVITE, params, Some(enlace.to_string()));
    }

    fn entrar(
        &self,
        cuenta: &str,
        chat: &str,
        metodo: &'static str,
        params: serde_json::Value,
        enlace: Option<String>,
    ) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let hecho = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(metodo, params).await?;
                let resumen: Option<ChatSummary> = serde_json::from_value(valor).map_err(ModuloError::from)?;
                let Some(resumen) = resumen else { return Ok(None) };
                let resumen = ChatSummary { not_joined: false, ..resumen };
                viva.almacen().guardar_chats(std::slice::from_ref(&resumen))?;
                Ok::<_, NucleoError>(Some(resumen))
            };
            // TODO(i18n): con Fluent (§9).
            let error = match hecho.await {
                Ok(Some(resumen)) => {
                    (interno.avisar)(Aviso::Chats { cuenta: cuenta.clone() });
                    if let Some(enlace) = enlace {
                        (interno.avisar)(Aviso::Unido { cuenta, enlace, chat: Box::new(resumen) });
                    }
                    return;
                }
                Ok(None) => "Has pedido entrar. Falta que un administrador te acepte.".to_string(),
                Err(e) => format!("No se pudo entrar: {e}"),
            };
            (interno.avisar)(Aviso::Fallo { cuenta, chat, error });
        });
    }

    /// Pide al módulo los mensajes anteriores a `antes` (el más antiguo guardado), cuando la
    /// base no tiene más. Llegan como `Aviso::Anteriores`.
    ///
    /// Si `antes` es el de un hueco, lo que llega lo rellena: si enlaza con lo guardado (algún
    /// mensaje ya estaba), el hueco se cierra; si no, pasa al más antiguo de lo recibido.
    pub fn pedir_anteriores(&self, cuenta: &str, chat: &str, antes: Option<String>) {
        let mut params = GetHistoryParams { chat_id: chat.into(), before: antes, around: None, limit: PAGINA_MODULO };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let viva = interno.cuenta(&id)?;
            let hueco = match &params.before {
                Some(antes) => viva.almacen().es_hueco(&params.chat_id, antes)?.then(|| antes.clone()),
                None => None,
            };
            if hueco.is_some() {
                params.limit = PAGINA_ENLACE;
            }
            let valor = viva.cuenta.llamar(methods::GET_HISTORY, json!(params)).await?;
            let mensajes: Vec<ChatMessage> = serde_json::from_value(valor).map_err(ModuloError::from)?;
            let cuantos = mensajes.len();
            let nuevos = viva.almacen().guardar_mensajes(&mensajes)?;
            if let Some(antes) = hueco {
                let almacen = viva.almacen();
                almacen.quitar_hueco(&params.chat_id, &antes)?;
                if nuevos == cuantos
                    && cuantos == PAGINA_ENLACE as usize
                    && let Some(primero) = mensajes.first()
                {
                    almacen.poner_hueco(&params.chat_id, &primero.id)?;
                }
            }
            (interno.avisar)(Aviso::Anteriores { cuenta: id, chat: params.chat_id, cuantos });
            Ok(())
        });
    }

    /// Pone al día un chat que se abre: lo que llegó con la app cerrada (al sincronizar solo se
    /// hace con los más recientes). Una vez por chat mientras la cuenta sigue vinculada. Avisa
    /// con `Aviso::AlDia`.
    pub fn ponerse_al_dia(&self, cuenta: &str, chat: &str) {
        let interno = self.interno.clone();
        let (id, chat) = (cuenta.to_string(), chat.to_string());
        let Some(runtime) = &self.runtime else { return };
        runtime.spawn(async move {
            let Ok(viva) = interno.cuenta(&id) else { return };
            // Se avisa siempre: quien lo ha pedido puede estar esperando.
            let nuevos = match al_dia(&viva, &chat).await {
                Ok(nuevos) => nuevos,
                // Sin el módulo conectado: se intentará al abrirlo otra vez.
                Err(e) => {
                    eprintln!("[nucleo] {id}: no se pudo poner al día un chat: {e}");
                    None
                }
            };
            (interno.avisar)(Aviso::AlDia { cuenta: id, chat, nuevos });
        });
    }

    /// Pide al módulo los datos del chat que no van en la lista (participantes de un grupo).
    /// Llegan como `Aviso::InfoChat`; no se guardan.
    pub fn pedir_info(&self, cuenta: &str, chat: &str) {
        let params = GetChatInfoParams { chat_id: chat.into() };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let viva = interno.cuenta(&id)?;
            let valor = viva.cuenta.llamar(methods::GET_CHAT_INFO, json!(params)).await?;
            let info: ChatInfo = serde_json::from_value(valor).map_err(ModuloError::from)?;
            (interno.avisar)(Aviso::InfoChat { cuenta: id, chat: params.chat_id, info });
            Ok(())
        });
    }

    /// Pide al módulo un fichero (foto, miniatura, nota de voz…). Llega como
    /// `Aviso::Descargado`. Si ya se está bajando, no se vuelve a pedir.
    pub fn descargar(&self, cuenta: &str, fichero: &str) {
        let clave = (cuenta.to_string(), fichero.to_string());
        if !self.interno.descargando.lock().unwrap_or_else(|e| e.into_inner()).insert(clave.clone()) {
            return;
        }
        let interno = self.interno.clone();
        let Some(runtime) = &self.runtime else { return };
        runtime.spawn(async move {
            let (cuenta, fichero) = clave.clone();
            let resultado: Result<PathBuf, String> = async {
                let viva = interno.cuenta(&cuenta).map_err(|e| e.to_string())?;
                let params = DownloadFileParams { file_id: fichero.clone() };
                let valor =
                    viva.cuenta.llamar(methods::DOWNLOAD_FILE, json!(params)).await.map_err(|e| e.to_string())?;
                let r: DownloadFileResult = serde_json::from_value(valor).map_err(|e| e.to_string())?;
                Ok(PathBuf::from(r.path))
            }
            .await;
            interno.descargando.lock().unwrap_or_else(|e| e.into_inner()).remove(&clave);
            (interno.avisar)(Aviso::Descargado { cuenta, fichero, ruta: resultado });
        });
    }

    /// Empieza a vincular la cuenta (llegarán `Aviso::Login` con el QR).
    pub fn vincular(&self, cuenta: &str) {
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let params = LoginParams { method: Some("qr".into()), phone_number: None };
            interno.cuenta(&id)?.cuenta.llamar(methods::LOGIN, json!(params)).await?;
            Ok(())
        });
    }

    /// Vincula con el número de teléfono en lugar del QR (llegará `EstadoLogin::Codigo`).
    pub fn vincular_con_numero(&self, cuenta: &str, numero: String) {
        let params = LoginParams { method: Some("phone".into()), phone_number: Some(numero) };
        self.paso_de_login(cuenta, methods::LOGIN, json!(params));
    }

    /// El código recibido al vincular con el número.
    pub fn enviar_codigo(&self, cuenta: &str, codigo: String) {
        self.paso_de_login(cuenta, methods::CHECK_CODE, json!(CheckCodeParams { code: codigo }));
    }

    /// Un paso de la vinculación: si falla, el error va a la ventana de vincular.
    fn paso_de_login(&self, cuenta: &str, metodo: &'static str, params: Value) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        runtime.spawn(async move {
            let resultado = match interno.cuenta(&id) {
                Ok(viva) => viva.cuenta.llamar(metodo, params).await.map(|_| ()).map_err(NucleoError::from),
                Err(e) => Err(e),
            };
            if let Err(e) = resultado {
                (interno.avisar)(Aviso::Login { cuenta: id, estado: EstadoLogin::Error(e.to_string()) });
            }
        });
    }

    /// La contraseña de la verificación en dos pasos.
    pub fn enviar_contrasena(&self, cuenta: &str, contrasena: String) {
        let interno = self.interno.clone();
        let id = cuenta.to_string();
        self.en_segundo_plano(cuenta, async move {
            let params = CheckPasswordParams { password: contrasena };
            interno.cuenta(&id)?.cuenta.llamar(methods::CHECK_PASSWORD, json!(params)).await?;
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
    /// Pregunta al módulo qué se puede hacer con un mensaje (editarlo, borrarlo para todos…).
    /// Contesta con `Aviso::Acciones`.
    pub fn acciones(&self, cuenta: &str, chat: &str, id: &str) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat, id) = (cuenta.to_string(), chat.to_string(), id.to_string());
        runtime.spawn(async move {
            let pedir = async {
                let viva = interno.cuenta(&cuenta)?;
                let params = MessageRef { chat_id: chat.clone(), message_id: id.clone() };
                let valor = viva.cuenta.llamar(methods::GET_MESSAGE_ACTIONS, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let acciones = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Acciones { cuenta, chat, id, acciones });
        });
    }

    /// Cambia el texto (o el pie) de un mensaje propio. Al terminar, `Aviso::Editado` (ya
    /// guardado) o `Aviso::Fallo`.
    pub fn editar(&self, cuenta: &str, chat: &str, id: &str, texto: FormattedText) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat, id) = (cuenta.to_string(), chat.to_string(), id.to_string());
        runtime.spawn(async move {
            let editar = async {
                let viva = interno.cuenta(&cuenta)?;
                let params = EditParams { chat_id: chat.clone(), message_id: id.clone(), text: texto };
                let valor = viva.cuenta.llamar(methods::EDIT, json!(params)).await?;
                let m: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
                let fecha = m.edit_date.unwrap_or_else(ahora);
                viva.almacen().editar_mensaje(&chat, &id, Some(&m.content), Some(fecha))?;
                Ok::<_, NucleoError>(MessageEditedEvent {
                    chat_id: chat.clone(),
                    message_id: id.clone(),
                    content: Some(m.content),
                    edit_date: Some(fecha),
                    buttons: None,
                })
            };
            match editar.await {
                Ok(evento) => {
                    (interno.avisar)(Aviso::Editado { cuenta: cuenta.clone(), evento });
                    (interno.avisar)(Aviso::Chats { cuenta });
                }
                // TODO(i18n): con Fluent (§9).
                Err(e) => (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo editar: {e}") }),
            }
        });
    }

    /// Pone o quita una reacción tuya. El cambio llega del servicio (`Aviso::Reacciones`); si
    /// falla, `Aviso::Fallo`.
    pub fn reaccionar(&self, cuenta: &str, chat: &str, id: &str, emoji: &str, poner: bool) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = ReactParams { chat_id: chat.clone(), message_id: id.into(), emoji: emoji.into(), add: poner };
        runtime.spawn(async move {
            let reaccionar = async {
                let viva = interno.cuenta(&cuenta)?;
                viva.cuenta.llamar(methods::REACT, json!(params)).await?;
                Ok::<_, NucleoError>(())
            };
            if let Err(e) = reaccionar.await {
                // TODO(i18n): con Fluent (§9).
                (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo reaccionar: {e}") });
            }
        });
    }

    /// Envía una encuesta. Al terminar, `Aviso::TarjetaEnviada`.
    pub fn enviar_encuesta(&self, cuenta: &str, p: SendPollParams) {
        self.enviar_tarjeta(cuenta, p.chat_id.clone(), methods::SEND_POLL, json!(p));
    }

    /// Envía los datos de una persona. Al terminar, `Aviso::TarjetaEnviada`.
    pub fn enviar_contacto(&self, cuenta: &str, p: SendContactParams) {
        self.enviar_tarjeta(cuenta, p.chat_id.clone(), methods::SEND_CONTACT, json!(p));
    }

    fn enviar_tarjeta(&self, cuenta: &str, chat: String, metodo: &'static str, params: Value) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let enviar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(metodo, params).await?;
                let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
                guardar_y_avisar(&interno, &cuenta, mensaje, false)
            };
            let error = enviar.await.err().map(|e| e.to_string());
            (interno.avisar)(Aviso::TarjetaEnviada { cuenta, chat, error });
        });
    }

    /// Los contactos de la cuenta de los que se sabe el teléfono: `Aviso::Agenda`.
    pub fn agenda(&self, cuenta: &str) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        runtime.spawn(async move {
            let pedir = async {
                let valor = interno.cuenta(&cuenta)?.cuenta.llamar(methods::LIST_CONTACTS, Value::Null).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let contactos = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Agenda { cuenta, contactos });
        });
    }

    /// Cierra una encuesta tuya. El cambio llega del servicio; si falla, `Aviso::Fallo`.
    pub fn cerrar_encuesta(&self, cuenta: &str, chat: &str, id: &str) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta, chat) = (self.interno.clone(), cuenta.to_string(), chat.to_string());
        let params = MessageRef { chat_id: chat.clone(), message_id: id.into() };
        runtime.spawn(async move {
            let cerrar = async {
                interno.cuenta(&cuenta)?.cuenta.llamar(methods::CLOSE_POLL, json!(params)).await?;
                Ok::<_, NucleoError>(())
            };
            if let Err(e) = cerrar.await {
                // TODO(i18n): con Fluent (§9).
                (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo cerrar la encuesta: {e}") });
            }
        });
    }

    /// Los demás te ven en línea, o no, en los servicios que lo admiten.
    pub fn poner_en_linea(&self, en_linea: bool) {
        let Some(runtime) = &self.runtime else { return };
        if self.interno.en_linea.swap(en_linea, Ordering::SeqCst) == en_linea {
            return;
        }
        for (cuenta, _) in self.interno.todas() {
            runtime.spawn(decir_en_linea(self.interno.clone(), cuenta));
        }
    }

    /// Cambia tu mensaje personal en los servicios que lo admiten (`Aviso::MensajePersonal`).
    pub fn poner_mensaje_personal(&self, texto: &str) {
        let Some(runtime) = &self.runtime else { return };
        for (cuenta, viva) in self.interno.todas() {
            let avisar = self.interno.avisar.clone();
            let params = SetAboutParams { about: texto.to_string() };
            runtime.spawn(async move {
                if !capacidades(&viva).await.is_ok_and(|c| c.own_about) {
                    return;
                }
                let error = viva.cuenta.llamar(methods::SET_ABOUT, json!(params)).await.err();
                avisar(Aviso::MensajePersonal { cuenta, error: error.map(|e| e.to_string()) });
            });
        }
    }

    /// Avisa de que estás escribiendo, o de que lo has dejado. Si falla, no importa.
    pub fn escribiendo(&self, cuenta: &str, chat: &str, escribe: bool) {
        let Some(runtime) = &self.runtime else { return };
        let (interno, cuenta) = (self.interno.clone(), cuenta.to_string());
        let params = SetTypingParams { chat_id: chat.into(), typing: escribe };
        runtime.spawn(async move {
            if let Ok(viva) = interno.cuenta(&cuenta) {
                let _ = viva.cuenta.llamar(methods::SET_TYPING, json!(params)).await;
            }
        });
    }

    /// Vota una opción de una encuesta o quita el voto. El cambio llega del servicio
    /// (`Aviso::Editado`); si falla, `Aviso::Fallo`.
    pub fn votar(&self, cuenta: &str, chat: &str, id: &str, opcion: u32, poner: bool) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = VoteParams { chat_id: chat.clone(), message_id: id.into(), option: opcion, add: poner };
        runtime.spawn(async move {
            let votar = async {
                interno.cuenta(&cuenta)?.cuenta.llamar(methods::VOTE, json!(params)).await?;
                Ok::<_, NucleoError>(())
            };
            if let Err(e) = votar.await {
                // TODO(i18n): con Fluent (§9).
                (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo votar: {e}") });
            }
        });
    }

    /// Pulsa un botón de un bot (por su fila y columna). Contesta con `Aviso::Boton`.
    pub fn pulsar_boton(&self, cuenta: &str, chat: &str, id: &str, fila: u32, columna: u32, texto: &str) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = PressButtonParams {
            chat_id: chat.clone(),
            message_id: id.into(),
            row: fila,
            column: columna,
            text: texto.into(),
        };
        runtime.spawn(async move {
            let pulsar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::PRESS_BUTTON, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let respuesta = pulsar.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Boton { cuenta, chat, respuesta });
        });
    }

    /// Pide una mini app. `confiados`: los bots a los que ya se ha dicho que sí (de los demás no llega
    /// la dirección). Contesta con `Aviso::MiniApp`.
    pub fn abrir_miniapp(&self, cuenta: &str, chat: &str, origen: WebAppSource, confiados: Vec<String>) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params = OpenWebAppParams { chat_id: chat.clone(), source: origen.clone(), trusted: confiados };
        runtime.spawn(async move {
            let abrir = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::OPEN_WEB_APP, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let respuesta = abrir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::MiniApp { cuenta, chat, origen, respuesta });
        });
    }

    /// Algo que pide una mini app a su bot. Contesta con `Aviso::PeticionMiniApp`, con la misma
    /// `ventana` y el mismo `id`.
    pub fn peticion_miniapp(&self, cuenta: &str, ventana: u64, id: String, p: WebAppRequestParams) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let cuenta = cuenta.to_string();
        runtime.spawn(async move {
            let pedir = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::WEB_APP_REQUEST, json!(p)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultado = pedir.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::PeticionMiniApp { ventana, id, resultado });
        });
    }

    /// Manda al bot lo que le da su mini app.
    pub fn datos_de_miniapp(&self, cuenta: &str, p: SendWebAppDataParams) {
        self.pedir_sin_respuesta(cuenta, methods::SEND_WEB_APP_DATA, json!(p));
    }

    /// Se ha cerrado una mini app.
    pub fn miniapp_cerrada(&self, cuenta: &str, apertura: &str) {
        let p = CloseWebAppParams { launch_id: apertura.into() };
        self.pedir_sin_respuesta(cuenta, methods::CLOSE_WEB_APP, json!(p));
    }

    fn pedir_sin_respuesta(&self, cuenta: &str, metodo: &'static str, params: serde_json::Value) {
        let (interno, id) = (self.interno.clone(), cuenta.to_string());
        self.en_segundo_plano(cuenta, async move {
            interno.cuenta(&id)?.cuenta.llamar(metodo, params).await?;
            Ok(())
        });
    }

    /// Busca con un bot (`@bot texto`). `pagina` es el `next_offset` de la anterior. Contesta con `Aviso::Encontrado`, con el mismo `turno`.
    pub fn buscar_con_bot(&self, cuenta: &str, chat: &str, bot: &str, texto: &str, pagina: &str, turno: u64) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        let params =
            InlineQueryParams { chat_id: chat.clone(), bot: bot.into(), query: texto.into(), offset: pagina.into() };
        let pagina = pagina.to_string();
        runtime.spawn(async move {
            let buscar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::INLINE_QUERY, json!(params)).await?;
                Ok::<_, NucleoError>(serde_json::from_value(valor).map_err(ModuloError::from)?)
            };
            let resultados = buscar.await.map_err(|e| e.to_string());
            (interno.avisar)(Aviso::Encontrado { cuenta, chat, turno, pagina, resultados });
        });
    }

    /// Envía un resultado de esa búsqueda. Llega como los demás enviados; si falla, `Aviso::Fallo`.
    pub fn enviar_encontrado(&self, cuenta: &str, params: SendInlineResultParams) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), params.chat_id.clone());
        runtime.spawn(async move {
            let enviar = async {
                let viva = interno.cuenta(&cuenta)?;
                let valor = viva.cuenta.llamar(methods::SEND_INLINE_RESULT, json!(params)).await?;
                let mensaje: ChatMessage = serde_json::from_value(valor).map_err(ModuloError::from)?;
                guardar_y_avisar(&interno, &cuenta, mensaje, false)
            };
            if let Err(e) = enviar.await {
                // TODO(i18n): con Fluent (§9).
                (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo enviar: {e}") });
            }
        });
    }

    /// Borra mensajes para todos (se quedan como «Se eliminó este mensaje»: `Aviso::Borrado`)
    /// o solo para ti (se quitan de la base: `Aviso::Quitados`). Si falla, `Aviso::Fallo`.
    pub fn borrar(&self, cuenta: &str, chat: &str, ids: Vec<String>, para_todos: bool) {
        let Some(runtime) = &self.runtime else { return };
        let interno = self.interno.clone();
        let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
        runtime.spawn(async move {
            let borrar = async {
                let viva = interno.cuenta(&cuenta)?;
                let params = DeleteParams { chat_id: chat.clone(), message_ids: ids.clone(), for_all: para_todos };
                viva.cuenta.llamar(methods::DELETE, json!(params)).await?;
                let mut almacen = viva.almacen();
                if para_todos {
                    for id in &ids {
                        almacen.borrar_mensaje(&chat, id)?;
                    }
                } else {
                    almacen.quitar_mensajes(&chat, &ids)?;
                }
                Ok::<_, NucleoError>(())
            };
            match borrar.await {
                Ok(()) if para_todos => {
                    let evento = MessageDeletedEvent { chat_id: chat, message_ids: ids, gone: false };
                    (interno.avisar)(Aviso::Borrado { cuenta: cuenta.clone(), evento });
                    (interno.avisar)(Aviso::Chats { cuenta });
                }
                Ok(()) => {
                    (interno.avisar)(Aviso::Quitados { cuenta: cuenta.clone(), chat, ids });
                    (interno.avisar)(Aviso::Chats { cuenta });
                }
                Err(e) => (interno.avisar)(Aviso::Fallo { cuenta, chat, error: format!("No se pudo eliminar: {e}") }),
            }
        });
    }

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

async fn capacidades(viva: &CuentaViva) -> Result<Capabilities, NucleoError> {
    let valor = viva.cuenta.llamar(methods::GET_CAPABILITIES, Value::Null).await?;
    let c: Capabilities = serde_json::from_value(valor).map_err(ModuloError::from)?;
    viva.busca_mensajes.store(c.message_search, Ordering::SeqCst);
    Ok(c)
}

/// Si falla, no importa: lo peor es no salir en línea.
async fn decir_en_linea(interno: Arc<Interno>, cuenta: String) {
    let Ok(viva) = interno.cuenta(&cuenta) else { return };
    if capacidades(&viva).await.is_ok_and(|c| c.own_presence) {
        let online = interno.en_linea.load(Ordering::SeqCst);
        let _ = viva.cuenta.llamar(methods::SET_ONLINE, json!(SetOnlineParams { online })).await;
    }
}

/// Atiende lo que llega del supervisor (estados y eventos de los módulos de todas las cuentas).
async fn atender_eventos(interno: Arc<Interno>, mut rx: mpsc::UnboundedReceiver<Evento>) {
    while let Some(Evento { cuenta, evento }) = rx.recv().await {
        match evento {
            EventoCuenta::Estado(estado) => {
                // Sin conexión no se pueden ver los estados: al volver se piden otra vez.
                if !matches!(estado, EstadoCuenta::Conectada { .. })
                    && let Ok(viva) = interno.cuenta(&cuenta)
                    && viva.con_historias.swap(false, Ordering::SeqCst)
                {
                    viva.historias().clear();
                    (interno.avisar)(Aviso::Historias { cuenta: cuenta.clone() });
                }
                (interno.avisar)(Aviso::Estado { cuenta, estado });
            }
            // Se sincroniza cuando la cuenta está vinculada (al arrancar con una sesión guardada,
            // el módulo lo dice nada más saludar).
            EventoCuenta::Modulo(n) if n.method == events::LOGGED_IN => {
                if let Err(e) = atender_evento_modulo(&interno, &cuenta, n) {
                    eprintln!("[nucleo] {cuenta}: {e}");
                }
                // Al arrancar, el módulo no está en línea.
                if interno.en_linea.load(Ordering::SeqCst) {
                    tokio::spawn(decir_en_linea(interno.clone(), cuenta.clone()));
                }
                tokio::spawn(sincronizar(interno.clone(), cuenta.clone()));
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
    let login = |estado| (interno.avisar)(Aviso::Login { cuenta: cuenta.into(), estado });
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
            viva.almacen().editar_mensaje(
                &evento.chat_id,
                &evento.message_id,
                evento.content.as_ref(),
                evento.edit_date,
            )?;
            if let Some(botones) = &evento.buttons {
                viva.almacen().poner_botones(&evento.chat_id, &evento.message_id, botones)?;
            }
            (interno.avisar)(Aviso::Editado { cuenta: cuenta.into(), evento });
        }
        events::MESSAGE_DELETED => {
            let evento: MessageDeletedEvent = serde_json::from_value(params).map_err(json)?;
            // Los bots borran sus avisos y menús cuando ya no sirven: desaparecen del todo, como
            // en el móvil. En los demás chats queda la línea «Se eliminó este mensaje».
            let es_bot = viva.almacen().chat(&evento.chat_id)?.is_some_and(|c| c.kind == ChatKind::Bot);
            if es_bot || evento.gone {
                viva.almacen().quitar_mensajes(&evento.chat_id, &evento.message_ids)?;
                let (chat, ids) = (evento.chat_id, evento.message_ids);
                (interno.avisar)(Aviso::Quitados { cuenta: cuenta.into(), chat, ids });
                (interno.avisar)(Aviso::Chats { cuenta: cuenta.into() });
                return Ok(());
            }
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
        events::CHAT_REMOVED => {
            let e: ChatRemovedEvent = serde_json::from_value(params).map_err(json)?;
            if viva.almacen().sacar_de_la_lista(&e.chat_id)? {
                (interno.avisar)(Aviso::Chats { cuenta: cuenta.into() });
            }
        }
        events::TYPING => {
            let evento: TypingEvent = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::Escribiendo { cuenta: cuenta.into(), evento });
        }
        events::MESSAGE_REACTIONS => {
            let e: MessageReactionsEvent = serde_json::from_value(params).map_err(json)?;
            if viva.almacen().poner_reacciones(&e.chat_id, &e.message_id, &e.reactions)? {
                (interno.avisar)(Aviso::Reacciones { cuenta: cuenta.into(), chat: e.chat_id, id: e.message_id });
            }
        }
        events::MESSAGE_VIEWS => {
            let e: MessageViewsEvent = serde_json::from_value(params).map_err(json)?;
            let vistas = vec![MessageViews { message_id: e.message_id, views: e.views, comments: e.comments }];
            poner_vistas(interno, cuenta, &viva, e.chat_id, vistas);
        }
        events::CHAT_KEYBOARD => {
            let evento: ChatKeyboardEvent = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::Teclado { cuenta: cuenta.into(), evento });
        }
        events::RECEIPT => {
            let e: ReceiptEvent = serde_json::from_value(params).map_err(json)?;
            let ids = viva.almacen().confirmar(&e.chat_id, &e.message_id, e.status, e.up_to)?;
            if !ids.is_empty() {
                (interno.avisar)(Aviso::Confirmados { cuenta: cuenta.into(), chat: e.chat_id, ids, estado: e.status });
            }
        }
        events::STORIES => {
            let de: ChatStories = serde_json::from_value(params).map_err(json)?;
            poner_historias(&viva, de);
            (interno.avisar)(Aviso::Historias { cuenta: cuenta.into() });
        }
        events::HISTORY_SYNC => {
            let estado: HistorySyncEvent = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::HistorialDelMovil { cuenta: cuenta.into(), estado });
        }
        events::OWN_PROFILE => {
            let perfil: OwnProfile = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::Perfil { cuenta: cuenta.into(), perfil });
        }
        events::PRESENCE => {
            let evento: PresenceEvent = serde_json::from_value(params).map_err(json)?;
            (interno.avisar)(Aviso::Presencia { cuenta: cuenta.into(), evento });
        }
        events::LOGGED_IN => {
            let evento: LoggedInEvent = serde_json::from_value(params).map_err(json)?;
            if let Ok(mut nombre) = viva.nombre_propio.lock() {
                *nombre = Some(evento.display_name.clone());
            }
            login(EstadoLogin::Vinculada { nombre: evento.display_name });
        }
        events::LOGGED_OUT => login(EstadoLogin::SinVincular),
        events::QR_CODE => {
            let evento: QrCodeEvent = serde_json::from_value(params).map_err(json)?;
            login(EstadoLogin::Qr(evento.data));
        }
        events::CODE_NEEDED => {
            let evento: CodeNeededEvent = serde_json::from_value(params).map_err(json)?;
            login(EstadoLogin::Codigo(evento));
        }
        events::PASSWORD_NEEDED => {
            let evento: PasswordNeededEvent = serde_json::from_value(params).map_err(json)?;
            login(EstadoLogin::Contrasena { pista: evento.hint, reintento: evento.retry });
        }
        otro => eprintln!("[nucleo] {cuenta}: evento sin atender: {otro}"),
    }
    Ok(())
}

fn poner_historias(viva: &CuentaViva, de: ChatStories) {
    let mut historias = viva.historias();
    if de.stories.is_empty() {
        historias.remove(&de.chat_id);
    } else {
        historias.insert(de.chat_id.clone(), de);
    }
}

/// Guarda las visualizaciones y los comentarios que cambian y avisa de ellos.
fn poner_vistas(interno: &Interno, cuenta: &str, viva: &CuentaViva, chat: String, vistas: Vec<MessageViews>) {
    let almacen = viva.almacen();
    let comentarios: Vec<(String, u32)> = vistas
        .iter()
        .filter_map(|v| Some((v.message_id.clone(), v.comments?)))
        .filter(|(id, n)| almacen.poner_comentarios(&chat, id, *n).unwrap_or(false))
        .collect();
    let cambian: Vec<(String, u32)> = vistas
        .into_iter()
        .filter(|v| almacen.poner_vistas(&chat, &v.message_id, v.views).unwrap_or(false))
        .map(|v| (v.message_id, v.views))
        .collect();
    drop(almacen);
    if !comentarios.is_empty() {
        (interno.avisar)(Aviso::Comentarios { cuenta: cuenta.into(), chat: chat.clone(), comentarios });
    }
    if !cambian.is_empty() {
        (interno.avisar)(Aviso::Vistas { cuenta: cuenta.into(), chat, vistas: cambian });
    }
}

/// Guarda un mensaje y avisa. Si es nuevo y recibido, suma un no leído al chat.
/// Copia `origen` a `carpeta` con un nombre que no choca con nada: los ficheros que
/// se envían se quedan ahí, porque el módulo (TDLib) los sigue usando como copia local.
fn copiar_para_enviar(origen: &Path, carpeta: &Path) -> Result<PathBuf, NucleoError> {
    if origen.starts_with(carpeta) {
        return Ok(origen.to_path_buf());
    }
    std::fs::create_dir_all(carpeta)?;
    let nombre = origen.file_name().map_or_else(|| "fichero".into(), |n| n.to_string_lossy().into_owned());
    let marca = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let destino = carpeta.join(format!("{marca}-{nombre}"));
    std::fs::copy(origen, &destino)?;
    Ok(destino)
}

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

/// Si el módulo dice que sus ids de fichero ya son estables y la base es de antes, los mensajes
/// guardados llevan ids que ya no valen (en Telegram eran los de TDLib, que cambian al
/// reiniciar: daban miniaturas de otros mensajes o «File not found»). Se quitan y se vuelven a
/// pedir: los últimos al sincronizar y los demás al abrir cada chat.
/// Lo mismo si sube la versión del formato de los mensajes (`message_format`): se vuelven a
/// pedir para que tengan lo que el módulo convierte ahora.
async fn renovar_ids_de_ficheros(viva: &CuentaViva, cuenta: &str) -> Result<(), NucleoError> {
    const IDS: &str = "ids_ficheros_estables";
    const FORMATO: &str = "formato_mensajes";
    let capacidades = capacidades(viva).await?;
    let almacen = viva.almacen();
    let ids_viejos = capacidades.stable_file_ids && almacen.ajuste(IDS)?.is_none();
    let formato: u32 = almacen.ajuste(FORMATO)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    drop(almacen);
    if !ids_viejos && formato >= capacidades.message_format {
        return Ok(());
    }
    let mut almacen = viva.almacen();
    let cuantos = almacen.vaciar_mensajes()?;
    if capacidades.stable_file_ids {
        almacen.poner_ajuste(IDS, "1")?;
    }
    almacen.poner_ajuste(FORMATO, &capacidades.message_format.to_string())?;
    eprintln!("[nucleo] {cuenta}: {cuantos} mensajes guardados con un formato antiguo; se vuelven a pedir");
    Ok(())
}

/// Al conectar: lista de chats y, de los que no tienen nada guardado, su historial reciente.
/// Pone al día un chat con lo que llegó con la app cerrada. Sin nada guardado, baja el
/// historial inicial. Si lo hay, pide la última página y, mientras todo lo recibido sea nuevo
/// (no enlaza con lo guardado), las anteriores, hasta `PAGINAS_AL_DIA`; si aun así no enlaza,
/// marca un hueco (ver `Almacen::historial`). Al guardar también se actualizan los mensajes que
/// ya estaban. Devuelve los mensajes nuevos o `None` si el chat ya estaba al día en esta sesión.
async fn al_dia(viva: &CuentaViva, chat: &str) -> Result<Option<usize>, NucleoError> {
    if !viva.al_dia.lock().unwrap_or_else(|e| e.into_inner()).insert(chat.to_string()) {
        return Ok(None);
    }
    let resultado = rellenar(viva, chat).await;
    if resultado.is_err() {
        viva.al_dia.lock().unwrap_or_else(|e| e.into_inner()).remove(chat);
    }
    resultado.map(Some)
}

async fn rellenar(viva: &CuentaViva, chat: &str) -> Result<usize, NucleoError> {
    let pedir = |before: Option<String>, limit: u32| async move {
        let params = GetHistoryParams { chat_id: chat.to_string(), before, around: None, limit };
        let valor = viva.cuenta.llamar(methods::GET_HISTORY, json!(params)).await?;
        let mensajes: Vec<ChatMessage> = serde_json::from_value(valor).map_err(ModuloError::from)?;
        Ok::<_, NucleoError>(mensajes)
    };
    if !viva.almacen().tiene_mensajes(chat)? {
        let mensajes = pedir(None, HISTORIAL_INICIAL).await?;
        return Ok(viva.almacen().guardar_mensajes(&mensajes)?);
    }
    let mut antes = None;
    let mut total = 0;
    for pagina in 0..PAGINAS_AL_DIA {
        let mensajes = pedir(antes, PAGINA_ENLACE).await?;
        let nuevos = viva.almacen().guardar_mensajes(&mensajes)?;
        total += nuevos;
        // Enlaza con lo guardado (o no hay más): al día.
        let Some(primero) = mensajes.first() else { break };
        if nuevos < mensajes.len() || mensajes.len() < PAGINA_ENLACE as usize {
            break;
        }
        if pagina + 1 == PAGINAS_AL_DIA {
            viva.almacen().poner_hueco(chat, &primero.id)?;
            break;
        }
        antes = Some(primero.id.clone());
    }
    Ok(total)
}

async fn sincronizar_historias(interno: Arc<Interno>, cuenta: String) {
    let pedir = async {
        let viva = interno.cuenta(&cuenta)?;
        let capacidades = capacidades(&viva).await?;
        if !capacidades.statuses {
            return Ok(());
        }
        let valor = viva.cuenta.llamar(methods::LIST_STORIES, Value::Null).await?;
        let todas: Vec<ChatStories> = serde_json::from_value(valor).map_err(ModuloError::from)?;
        for de in todas {
            poner_historias(&viva, de);
        }
        viva.con_historias.store(true, Ordering::SeqCst);
        (interno.avisar)(Aviso::Historias { cuenta: cuenta.clone() });
        Ok::<_, NucleoError>(())
    };
    if let Err(e) = pedir.await {
        eprintln!("[nucleo] {cuenta}: no se pudieron pedir los estados: {e}");
    }
}

/// Con la app cerrada se puede haber salido de un grupo desde el móvil. Que un chat guardado no
/// venga en la lista no basta (los servicios solo dan los más recientes): se pregunta por ellos.
async fn quitar_los_dejados(viva: &CuentaViva, cuenta: &str, lista: &[ChatSummary]) -> Result<(), NucleoError> {
    let de_la_lista: std::collections::HashSet<&str> = lista.iter().map(|c| c.id.as_str()).collect();
    let mut chat_ids = viva.almacen().ids_en_la_lista()?;
    chat_ids.retain(|id| !de_la_lista.contains(id.as_str()));
    if chat_ids.is_empty() {
        return Ok(());
    }
    match viva.cuenta.llamar(methods::CHECK_CHATS, json!(CheckChatsParams { chat_ids })).await {
        Ok(valor) => {
            let dejados: Vec<String> = serde_json::from_value(valor).map_err(ModuloError::from)?;
            for chat in dejados {
                viva.almacen().sacar_de_la_lista(&chat)?;
            }
        }
        // Un módulo que no lo sabe hacer: se quedan como estaban.
        Err(e) => eprintln!("[nucleo] {cuenta}: no se sabe si siguen los chats que faltan: {e}"),
    }
    Ok(())
}

async fn sincronizar(interno: Arc<Interno>, cuenta: String) {
    let resultado: Result<(), NucleoError> = async {
        let viva = interno.cuenta(&cuenta)?;
        // Vinculada de nuevo: lo que llegó mientras tanto no ha venido por eventos.
        viva.al_dia.lock().unwrap_or_else(|e| e.into_inner()).clear();
        renovar_ids_de_ficheros(&viva, &cuenta).await?;
        let valor = viva.cuenta.llamar(methods::LIST_CHATS, Value::Null).await?;
        let chats: Vec<ChatSummary> = serde_json::from_value(valor).map_err(ModuloError::from)?;
        viva.almacen().guardar_chats(&chats)?;
        quitar_los_dejados(&viva, &cuenta, &chats).await?;
        (interno.avisar)(Aviso::Chats { cuenta: cuenta.clone() });

        // Aparte: los estados no deben retrasar los mensajes, ni al revés.
        tokio::spawn(sincronizar_historias(interno.clone(), cuenta.clone()));

        // Los que ya están abiertos (el módulo acaba de arrancar y no lo sabe).
        let abiertos: Vec<String> = {
            let abiertos = interno.abiertos.lock().unwrap_or_else(|e| e.into_inner());
            abiertos.keys().filter(|(c, _)| *c == cuenta).map(|(_, chat)| chat.clone()).collect()
        };
        for chat_id in abiertos {
            let _ = viva.cuenta.llamar(methods::SET_CHAT_OPEN, json!(SetChatOpenParams { chat_id, open: true })).await;
        }

        // Los chats más recientes, al día (los demás, al abrirlos).
        for chat in chats.iter().take(CHATS_CON_HISTORIAL) {
            al_dia(&viva, &chat.id).await?;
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
