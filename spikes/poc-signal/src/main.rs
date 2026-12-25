//! Prueba de concepto de Signal con presage (CLAUDE.md §13, fase 8).
//!
//! poc-signal CARPETA vincular     enseña el QR en CARPETA/qr.html y espera a que se escanee
//! poc-signal CARPETA estado [S]   sincroniza y cuenta lo que hay, S segundos (30 por defecto)
//! poc-signal CARPETA nota TEXTO   envía TEXTO a «Notas personales»
//!
//! poc-signal CARPETA ver          enseña los contactos, los grupos y lo escrito en ellos y en
//!                                 «Notas personales»
//!
//! Salvo `ver`, solo escribe recuentos: ni nombres, ni teléfonos, ni mensajes.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use futures::channel::oneshot;
use futures::{StreamExt, future, pin_mut};
use presage::Manager;
use presage::libsignal_service::configuration::SignalServers;
use presage::libsignal_service::content::{ContentBody, DataMessage};
use presage::manager::Registered;
use presage::model::identity::OnNewIdentity;
use presage::model::messages::Received;
use presage::proto::sync_message;
use presage::store::{ContentsStore, Thread};
use presage_store_sqlite::SqliteStore;

type Cuenta = Manager<SqliteStore, Registered>;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "error".into()))
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [carpeta, orden, resto @ ..] = &args[..] else { bail!("uso: poc-signal CARPETA vincular|estado|nota") };
    let carpeta = PathBuf::from(carpeta);
    std::fs::create_dir_all(&carpeta)?;
    // El almacén de presage no es `Send`: todo en un hilo.
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let almacen = abrir(&carpeta).await?;
            let resultado = match orden.as_str() {
                "vincular" => vincular(&carpeta, almacen.clone()).await,
                "estado" => {
                    let segundos = resto.first().and_then(|s| s.parse().ok()).unwrap_or(30);
                    estado(almacen.clone(), Duration::from_secs(segundos)).await
                }
                "ver" => ver(almacen.clone()).await,
                "nota" => nota(almacen.clone(), resto.join(" ")).await,
                otra => bail!("orden desconocida: {otra}"),
            };
            // Sin cerrarla, el hilo de SQLite sigue vivo al terminar el proceso y se cae (SIGSEGV).
            presage::store::Store::close(&almacen).await?;
            resultado
        })
        .await
}

/// La base, cifrada con una clave aleatoria guardada al lado (solo para la prueba; el módulo usará
/// la que le da el núcleo).
async fn abrir(carpeta: &Path) -> Result<SqliteStore> {
    let fichero = carpeta.join("clave-dev");
    if !fichero.exists() {
        let clave: String = rand::random::<[u8; 32]>().iter().map(|b| format!("{b:02x}")).collect();
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&fichero)?;
        f.write_all(clave.as_bytes())?;
    }
    let clave = std::fs::read_to_string(&fichero)?;
    let url = format!("sqlite://{}", carpeta.join("signal.sqlite").display());
    Ok(SqliteStore::open_with_passphrase(&url, Some(clave.trim()), OnNewIdentity::Trust).await?)
}

async fn vincular(carpeta: &Path, almacen: SqliteStore) -> Result<()> {
    if Manager::load_registered(almacen.clone()).await.is_ok() {
        bail!("ya está vinculada");
    }
    let limite = Instant::now() + Duration::from_secs(9 * 60);
    pagina(carpeta, "Preparando el código…", None)?;
    // Cada código caduca al poco: si nadie lo escanea, otro.
    while Instant::now() < limite {
        let (tx, rx) = oneshot::channel();
        let (resultado, _) = future::join(
            Manager::link_secondary_device(almacen.clone(), SignalServers::Production, "Zumby".into(), tx),
            async {
                if let Ok(url) = rx.await {
                    let qr =
                        qrcode::QrCode::new(url.as_str()).map(|q| q.render::<qrcode::render::svg::Color>().build());
                    if let Ok(svg) = qr {
                        let _ =
                            pagina(carpeta, "Escanéalo desde Signal › Ajustes › Dispositivos vinculados", Some(&svg));
                        println!("código listo");
                    }
                }
            },
        )
        .await;
        match resultado {
            Ok(_) => {
                pagina(carpeta, "Vinculado. Ya puedes cerrar esta página.", None)?;
                println!("vinculado");
                return Ok(());
            }
            Err(e) => {
                println!("código sin usar o fallo: {e}");
                pagina(carpeta, "El código ha caducado. Preparando otro…", None)?;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    pagina(carpeta, "Se ha acabado el tiempo.", None)?;
    bail!("nadie ha escaneado el código")
}

fn pagina(carpeta: &Path, texto: &str, svg: Option<&str>) -> Result<()> {
    let html = format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=refresh content=2><title>Zumby · Signal</title>\
         <body style='font:18px sans-serif;text-align:center;padding:40px;background:#fff;color:#16406f'>\
         <p>{texto}</p>{}</body>",
        svg.unwrap_or("")
    );
    std::fs::write(carpeta.join("qr.html"), html)?;
    Ok(())
}

/// Recibe hasta `tiempo` y cuenta. Devuelve cuando la cola se queda vacía, como mínimo.
async fn recibir(cuenta: &mut Cuenta, tiempo: Duration) -> Result<()> {
    let inicio = Instant::now();
    let mut tipos: BTreeMap<String, usize> = BTreeMap::new();
    let mensajes = cuenta.receive_messages().await.context("al empezar a recibir")?;
    pin_mut!(mensajes);
    while let Ok(Some(r)) = tokio::time::timeout(tiempo.saturating_sub(inicio.elapsed()), mensajes.next()).await {
        let tipo = match r {
            Received::QueueEmpty => {
                println!("cola vacía a los {:.1} s", inicio.elapsed().as_secs_f32());
                continue;
            }
            Received::DecryptionError(_) => "sin descifrar".to_string(),
            Received::Content(c) => tipo(&c.body),
        };
        *tipos.entry(tipo).or_default() += 1;
    }
    println!("recibido: {tipos:?}");
    Ok(())
}

fn tipo(cuerpo: &ContentBody) -> String {
    // El nombre de la variante, sin su contenido.
    let nombre = match cuerpo {
        ContentBody::NullMessage(_) => "nulo",
        ContentBody::DataMessage(_) => "mensaje",
        ContentBody::SynchronizeMessage(_) => "sincronización",
        ContentBody::CallMessage(_) => "llamada",
        ContentBody::ReceiptMessage(_) => "confirmación",
        ContentBody::TypingMessage(_) => "escribiendo",
        ContentBody::StoryMessage(_) => "estado",
        ContentBody::EditMessage(_) => "edición",
        _ => "otro",
    };
    nombre.into()
}

async fn estado(almacen: SqliteStore, tiempo: Duration) -> Result<()> {
    let mut cuenta = Manager::load_registered(almacen.clone()).await.context("sin vincular")?;
    recibir(&mut cuenta, tiempo).await?;
    let contactos: Vec<_> = almacen.contacts().await?.flatten().collect();
    let con_nombre = contactos.iter().filter(|c| !c.name.trim().is_empty()).count();
    let grupos: Vec<_> = almacen.groups().await?.flatten().collect();
    let miembros: usize = grupos.iter().map(|(_, g)| g.members.len()).sum();
    println!("contactos: {} ({con_nombre} con nombre)", contactos.len());
    println!("grupos: {} ({miembros} miembros en total)", grupos.len());
    Ok(())
}

async fn nota(almacen: SqliteStore, texto: String) -> Result<()> {
    let mut cuenta = Manager::load_registered(almacen).await.context("sin vincular")?;
    // Antes de enviar hay que tener la cola al día (lo pide presage).
    recibir(&mut cuenta, Duration::from_secs(10)).await?;
    let yo = cuenta.registration_data().service_ids.aci();
    let ahora = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let mensaje = DataMessage { body: Some(texto), timestamp: Some(ahora), ..Default::default() };
    let inicio = Instant::now();
    cuenta.send_message(yo, mensaje, ahora).await?;
    println!("nota enviada en {:.2} s", inicio.elapsed().as_secs_f32());
    Ok(())
}

async fn ver(almacen: SqliteStore) -> Result<()> {
    let mut cuenta = Manager::load_registered(almacen.clone()).await.context("sin vincular")?;
    recibir(&mut cuenta, Duration::from_secs(15)).await?;
    let yo = cuenta.registration_data().service_ids.aci();
    println!("\nContactos:");
    for c in almacen.contacts().await?.flatten() {
        println!("  {}{}", c.name, if c.uuid.to_string() == yo.service_id_string() { " (tú)" } else { "" });
    }
    println!("\nNotas personales:");
    mensajes(&almacen, &Thread::Contact(yo.into())).await?;
    for (clave, g) in almacen.groups().await?.flatten() {
        println!("\nGrupo «{}» ({} miembros):", g.title, g.members.len());
        mensajes(&almacen, &Thread::Group(clave)).await?;
    }
    Ok(())
}

async fn mensajes(almacen: &SqliteStore, hilo: &Thread) -> Result<()> {
    for m in almacen.messages(hilo, ..).await? {
        let m = m?;
        // Lo enviado desde el móvil llega como sincronización.
        let (desde, datos) = match &m.body {
            ContentBody::DataMessage(d) => ("recibido", Some(d)),
            ContentBody::SynchronizeMessage(s) => match &s.content {
                Some(sync_message::Content::Sent(e)) => ("enviado", e.message.as_ref()),
                _ => continue,
            },
            otro => {
                println!("  [{}]", tipo(otro));
                continue;
            }
        };
        let Some(d) = datos else { continue };
        let aparato = u32::from(m.metadata.sender_device);
        let texto = d.body.as_deref().unwrap_or("(sin texto: aviso del grupo, adjunto…)");
        let cita = if d.quote.is_some() { " (respuesta)" } else { "" };
        println!("  {desde}, dispositivo {aparato}{cita}: {texto}");
    }
    Ok(())
}
