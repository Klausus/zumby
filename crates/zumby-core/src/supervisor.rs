//! Supervisor de módulos (CLAUDE.md §3): un proceso por cuenta, vigilado.
//!
//! - Arranca el módulo, lo saluda (`hello`) y pasa la cuenta a "conectada".
//! - Si el módulo se cae, lo reinicia con **espera exponencial** (1 s, 2 s, 4 s… hasta 60 s).
//! - Tras demasiados fallos seguidos, la cuenta queda **pausada** hasta que el usuario la
//!   reanude: un módulo de WhatsApp o Signal que se reconecta en bucle parece actividad
//!   sospechosa y puede acabar en baneo (CLAUDE.md §12).
//! - Si el módulo aguanta un rato sin caerse, el contador de fallos vuelve a cero.
//! - Si la versión del protocolo no es compatible, la cuenta se pausa sin reintentar.
//!
//! Cada cuenta es una tarea de tokio. Sus cambios de estado y los eventos del módulo llegan por
//! un único canal, etiquetados con el id de la cuenta.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use zumby_protocol::Notification;

use crate::modulo::{Modulo, ModuloError};

/// Cuándo y cuántas veces se reintenta.
#[derive(Clone, Debug)]
pub struct Politica {
    /// Espera antes del primer reintento; se dobla en cada fallo seguido.
    pub espera_inicial: Duration,
    pub espera_maxima: Duration,
    /// Fallos seguidos que se toleran antes de pausar la cuenta.
    pub max_reintentos: u32,
    /// Si el módulo aguanta esto sin caerse, el contador de fallos vuelve a cero.
    pub estable_tras: Duration,
}

impl Default for Politica {
    fn default() -> Self {
        Self {
            espera_inicial: Duration::from_secs(1),
            espera_maxima: Duration::from_secs(60),
            max_reintentos: 5,
            estable_tras: Duration::from_secs(120),
        }
    }
}

impl Politica {
    /// Espera antes del reintento número `intento` (empieza en 1).
    pub fn espera(&self, intento: u32) -> Duration {
        let factor = 2u32.saturating_pow(intento.saturating_sub(1));
        self.espera_inicial.saturating_mul(factor).min(self.espera_maxima)
    }
}

/// Lo que hace falta para arrancar el módulo de una cuenta.
#[derive(Clone, Debug)]
pub struct ConfigCuenta {
    /// Id de la cuenta (p. ej. `tg-1`).
    pub id: String,
    pub binario: PathBuf,
    pub args: Vec<String>,
    /// Carpeta de datos de la cuenta (sesión del protocolo, multimedia).
    pub carpeta_datos: PathBuf,
    /// Clave para que el módulo cifre su almacén (se le pasa en el saludo, por stdin).
    pub clave: Option<crate::clave::Clave>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EstadoCuenta {
    Arrancando,
    Conectada {
        modulo: String,
        version: String,
    },
    /// Esperando para volver a arrancar tras una caída.
    Reiniciando {
        intento: u32,
        espera: Duration,
    },
    /// Demasiados fallos (o protocolo incompatible): no se reintenta hasta `reanudar`.
    Pausada {
        motivo: String,
    },
    /// Parada a petición de la app (módulo desactivado o app cerrándose).
    Parada,
}

#[derive(Debug)]
pub enum EventoCuenta {
    Estado(EstadoCuenta),
    /// Un evento del módulo (`message`, `presence`…).
    Modulo(Notification),
}

#[derive(Debug)]
pub struct Evento {
    pub cuenta: String,
    pub evento: EventoCuenta,
}

enum Orden {
    Llamar { metodo: String, params: Value, respuesta: oneshot::Sender<Result<Value, ModuloError>> },
    Reanudar,
    Parar,
}

/// Una cuenta vigilada por el supervisor.
pub struct Cuenta {
    id: String,
    ordenes: mpsc::UnboundedSender<Orden>,
    tarea: JoinHandle<()>,
}

impl Cuenta {
    /// Lanza la tarea que vigila la cuenta. Hay que llamarlo dentro de un runtime de tokio.
    pub fn lanzar(config: ConfigCuenta, politica: Politica, eventos: mpsc::UnboundedSender<Evento>) -> Self {
        let (ordenes, rx_ordenes) = mpsc::unbounded_channel();
        let id = config.id.clone();
        let tarea = tokio::spawn(vigilar(config, politica, rx_ordenes, eventos));
        Self { id, ordenes, tarea }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Envía un comando al módulo. Si la cuenta no está conectada, `ModuloError::NoConectada`.
    pub async fn llamar(&self, metodo: &str, params: Value) -> Result<Value, ModuloError> {
        let (respuesta, rx) = oneshot::channel();
        let orden = Orden::Llamar { metodo: metodo.into(), params, respuesta };
        self.ordenes.send(orden).map_err(|_| ModuloError::NoConectada)?;
        rx.await.map_err(|_| ModuloError::NoConectada)?
    }

    /// Vuelve a intentarlo con una cuenta pausada (o adelanta un reintento pendiente).
    pub fn reanudar(&self) {
        let _ = self.ordenes.send(Orden::Reanudar);
    }

    /// Para el módulo y espera a que la tarea termine.
    /// Pide que pare sin esperar (el módulo se cierra y la tarea termina sola).
    pub fn detener(&self) {
        let _ = self.ordenes.send(Orden::Parar);
    }

    pub async fn parar(self) {
        let _ = self.ordenes.send(Orden::Parar);
        let _ = self.tarea.await;
    }
}

/// Cómo acabó una sesión del módulo.
enum FinSesion {
    /// Se cayó (o no llegó a arrancar).
    Caida {
        motivo: String,
        duracion: Duration,
    },
    /// Incompatible: no tiene sentido reintentar.
    Incompatible(String),
    Parada,
}

async fn vigilar(
    config: ConfigCuenta,
    politica: Politica,
    mut ordenes: mpsc::UnboundedReceiver<Orden>,
    eventos: mpsc::UnboundedSender<Evento>,
) {
    let avisar = |estado: EstadoCuenta| {
        let _ = eventos.send(Evento { cuenta: config.id.clone(), evento: EventoCuenta::Estado(estado) });
    };
    let mut fallos = 0u32;
    loop {
        avisar(EstadoCuenta::Arrancando);
        let motivo = match sesion(&config, &mut ordenes, &eventos, &avisar).await {
            FinSesion::Parada => break,
            FinSesion::Incompatible(motivo) => {
                fallos = politica.max_reintentos;
                motivo
            }
            FinSesion::Caida { motivo, duracion } => {
                if duracion >= politica.estable_tras {
                    fallos = 0;
                }
                motivo
            }
        };
        eprintln!("[supervisor] {}: {motivo}", config.id);
        fallos += 1;

        if fallos > politica.max_reintentos {
            avisar(EstadoCuenta::Pausada { motivo });
            // Pausada: no se reintenta hasta que la app lo pida.
            loop {
                match ordenes.recv().await {
                    Some(Orden::Reanudar) => {
                        fallos = 0;
                        break;
                    }
                    Some(Orden::Llamar { respuesta, .. }) => {
                        let _ = respuesta.send(Err(ModuloError::NoConectada));
                    }
                    Some(Orden::Parar) | None => {
                        avisar(EstadoCuenta::Parada);
                        return;
                    }
                }
            }
            continue;
        }

        let espera = politica.espera(fallos);
        avisar(EstadoCuenta::Reiniciando { intento: fallos, espera });
        let hasta = Instant::now() + espera;
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(hasta) => break,
                orden = ordenes.recv() => match orden {
                    Some(Orden::Reanudar) => break,
                    Some(Orden::Llamar { respuesta, .. }) => {
                        let _ = respuesta.send(Err(ModuloError::NoConectada));
                    }
                    Some(Orden::Parar) | None => {
                        avisar(EstadoCuenta::Parada);
                        return;
                    }
                },
            }
        }
    }
    avisar(EstadoCuenta::Parada);
}

/// Arranca el módulo y lo atiende hasta que se cae o se para.
async fn sesion(
    config: &ConfigCuenta,
    ordenes: &mut mpsc::UnboundedReceiver<Orden>,
    eventos: &mpsc::UnboundedSender<Evento>,
    avisar: &impl Fn(EstadoCuenta),
) -> FinSesion {
    let inicio = Instant::now();
    let caida = |motivo: String| FinSesion::Caida { motivo, duracion: inicio.elapsed() };

    let args: Vec<&str> = config.args.iter().map(String::as_str).collect();
    let (modulo, mut eventos_modulo) = match Modulo::arrancar(&config.binario, &args, &config.id) {
        Ok(arrancado) => arrancado,
        Err(e) => return caida(e.to_string()),
    };
    let modulo = Arc::new(modulo);
    let hola = match modulo.saludar(&config.id, &config.carpeta_datos, config.clave.as_ref()).await {
        Ok(hola) => hola,
        Err(e @ ModuloError::Version { .. }) => {
            let _ = modulo.parar().await;
            return FinSesion::Incompatible(e.to_string());
        }
        Err(e) => return caida(format!("falló el saludo: {e}")),
    };
    avisar(EstadoCuenta::Conectada { modulo: hola.module, version: hola.module_version });

    loop {
        tokio::select! {
            orden = ordenes.recv() => match orden {
                Some(Orden::Llamar { metodo, params, respuesta }) => {
                    // Cada llamada en su tarea: una respuesta lenta no frena los eventos.
                    let modulo = modulo.clone();
                    tokio::spawn(async move {
                        let _ = respuesta.send(modulo.llamar(&metodo, params).await);
                    });
                }
                Some(Orden::Reanudar) => {}
                Some(Orden::Parar) | None => {
                    let _ = modulo.parar().await;
                    return FinSesion::Parada;
                }
            },
            Some(evento) = eventos_modulo.recv() => {
                let _ = eventos.send(Evento { cuenta: config.id.clone(), evento: EventoCuenta::Modulo(evento) });
            }
            () = modulo.esperar_cierre() => {
                // Puede quedar algún evento en el canal: se entrega antes de dar la sesión por cerrada.
                while let Ok(evento) = eventos_modulo.try_recv() {
                    let _ = eventos.send(Evento { cuenta: config.id.clone(), evento: EventoCuenta::Modulo(evento) });
                }
                return caida("el módulo ha terminado".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn espera_exponencial_con_tope() {
        let p = Politica::default();
        let esperas: Vec<u64> = (1..=8).map(|i| p.espera(i).as_secs()).collect();
        assert_eq!(esperas, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(p.espera(1000), Duration::from_secs(60));
    }
}
