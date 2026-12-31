//! Conexión con un módulo (un proceso hijo por cuenta) por JSON-RPC sobre stdio.
//!
//! Es la base del supervisor (`supervisor.rs`), que lo arranca, lo vigila y lo reinicia.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use zumby_protocol::{
    self as proto, HelloParams, HelloResult, Message, Notification, PROTOCOL_VERSION, Request, Response, RpcError,
    methods,
};

#[derive(Debug, thiserror::Error)]
pub enum ModuloError {
    #[error("no se pudo arrancar el módulo: {0}")]
    Arranque(#[source] std::io::Error),
    #[error("error de E/S con el módulo: {0}")]
    Io(#[from] std::io::Error),
    #[error("el módulo ha cerrado la conexión")]
    Cerrado,
    #[error("{}", texto_rpc(.0))]
    Rpc(RpcError),
    #[error("JSON no válido: {0}")]
    Json(#[from] serde_json::Error),
    #[error("versión de protocolo incompatible: core {core}, módulo {modulo}")]
    Version { core: u32, modulo: u32 },
    #[error("la cuenta no está conectada")]
    NoConectada,
}

type Pendientes = Arc<Mutex<HashMap<u64, oneshot::Sender<Response>>>>;

/// Un módulo en marcha. Al soltarlo se mata el proceso.
pub struct Modulo {
    hijo: Mutex<Child>,
    /// Id del proceso (para medir su memoria).
    pid: Option<u32>,
    stdin: Mutex<ChildStdin>,
    siguiente_id: AtomicU64,
    pendientes: Pendientes,
    /// Pasa a `true` cuando el módulo cierra su salida (ha terminado o se ha caído).
    cerrado: watch::Receiver<bool>,
}

impl Modulo {
    /// Arranca el binario del módulo. Devuelve el módulo y el canal por el que llegan sus eventos.
    /// `etiqueta` (normalmente el id de la cuenta) encabeza sus registros.
    ///
    /// Hay que llamarlo dentro de un runtime de tokio.
    pub fn arrancar(
        binario: &Path,
        args: &[&str],
        etiqueta: &str,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Notification>), ModuloError> {
        let mut hijo = Command::new(binario)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(ModuloError::Arranque)?;

        let stdin = hijo.stdin.take().expect("stdin configurado como pipe");
        let stdout = hijo.stdout.take().expect("stdout configurado como pipe");
        let stderr = hijo.stderr.take().expect("stderr configurado como pipe");
        let pendientes: Pendientes = Arc::default();
        let (tx_eventos, rx_eventos) = mpsc::unbounded_channel();
        let (tx_cerrado, cerrado) = watch::channel(false);
        tokio::spawn(leer(stdout, pendientes.clone(), tx_eventos, tx_cerrado));
        tokio::spawn(registros(stderr, etiqueta.to_string()));

        let pid = hijo.id();
        let modulo = Self {
            hijo: Mutex::new(hijo),
            pid,
            stdin: Mutex::new(stdin),
            siguiente_id: AtomicU64::new(1),
            pendientes,
            cerrado,
        };
        Ok((modulo, rx_eventos))
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Espera a que el módulo termine (por sí solo, porque se cae o porque se le para).
    pub async fn esperar_cierre(&self) {
        let mut cerrado = self.cerrado.clone();
        let _ = cerrado.wait_for(|c| *c).await;
    }

    /// Envía un comando y espera su respuesta.
    pub async fn llamar(&self, metodo: &str, params: Value) -> Result<Value, ModuloError> {
        let id = self.siguiente_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pendientes.lock().await.insert(id, tx);

        if let Err(e) = self.escribir(&Message::Request(Request::new(id, metodo, params))).await {
            self.pendientes.lock().await.remove(&id);
            return Err(e);
        }

        let respuesta = rx.await.map_err(|_| ModuloError::Cerrado)?;
        match (respuesta.result, respuesta.error) {
            (_, Some(error)) => Err(ModuloError::Rpc(error)),
            (resultado, None) => Ok(resultado.unwrap_or(Value::Null)),
        }
    }

    /// Saludo inicial: intercambia la versión del protocolo y las capacidades.
    pub async fn saludar(
        &self,
        cuenta: &str,
        carpeta_datos: &Path,
        clave: Option<&crate::clave::Clave>,
    ) -> Result<HelloResult, ModuloError> {
        let params = HelloParams {
            protocol_version: PROTOCOL_VERSION,
            account_id: cuenta.into(),
            data_dir: carpeta_datos.to_string_lossy().into_owned(),
            data_key: clave.map(|c| c.hex()),
        };
        let valor = self.llamar(methods::HELLO, serde_json::to_value(params)?).await?;
        let hola: HelloResult = serde_json::from_value(valor)?;
        if hola.protocol_version != PROTOCOL_VERSION {
            return Err(ModuloError::Version { core: PROTOCOL_VERSION, modulo: hola.protocol_version });
        }
        Ok(hola)
    }

    /// Mata el proceso y espera a que termine.
    pub async fn parar(&self) -> Result<(), ModuloError> {
        self.hijo.lock().await.kill().await?;
        Ok(())
    }

    async fn escribir(&self, mensaje: &Message) -> Result<(), ModuloError> {
        let linea = proto::encode(mensaje)?;
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(linea.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }
}

/// Lee las líneas del módulo: las respuestas despiertan a quien las espera y los eventos van al canal.
async fn leer(
    stdout: ChildStdout,
    pendientes: Pendientes,
    eventos: mpsc::UnboundedSender<Notification>,
    cerrado: watch::Sender<bool>,
) {
    let mut lineas = BufReader::new(stdout).lines();
    while let Ok(Some(linea)) = lineas.next_line().await {
        match proto::decode(&linea) {
            Ok(Message::Response(respuesta)) => {
                if let Some(tx) = pendientes.lock().await.remove(&respuesta.id) {
                    let _ = tx.send(respuesta);
                }
            }
            Ok(Message::Notification(evento)) => {
                let _ = eventos.send(evento);
            }
            Ok(Message::Request(peticion)) => {
                eprintln!("[core] el módulo ha enviado una petición, que no se admite: {}", peticion.method);
            }
            Err(e) => eprintln!("[core] línea no válida del módulo: {e}"),
        }
    }
    // El módulo ha terminado: quien espere una respuesta recibe `ModuloError::Cerrado`.
    pendientes.lock().await.clear();
    let _ = cerrado.send(true);
}

/// Los registros del módulo (su stderr), con la etiqueta delante. Más adelante irán a un fichero.
async fn registros(stderr: ChildStderr, etiqueta: String) {
    let mut lineas = BufReader::new(stderr).lines();
    while let Ok(Some(linea)) = lineas.next_line().await {
        eprintln!("[{etiqueta}] {linea}");
    }
}

/// Los errores del servicio (código 1000 o más) ya están escritos para el usuario; los demás son
/// fallos entre el core y el módulo.
fn texto_rpc(e: &RpcError) -> String {
    if e.code >= 1000 {
        e.message.clone()
    } else {
        format!("el módulo respondió con un error {}: {e}", e.code, e = e.message)
    }
}
