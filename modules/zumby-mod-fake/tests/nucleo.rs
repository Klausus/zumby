//! El núcleo con el módulo de pruebas: sincronizar, guardar, enviar y recibir.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use zumby_core::clave::Clave;
use zumby_core::nucleo::{Aviso, DescripcionCuenta, Nucleo};
use zumby_core::protocolo::ChatKind;
use zumby_core::protocolo::{ButtonAction, FormattedText, MessageStatus, SendInlineResultParams};
use zumby_core::protocolo::{SendWebAppDataParams, WebAppRequestParams, WebAppSource};
use zumby_core::supervisor::EstadoCuenta;

fn cuenta(args: &[&str]) -> DescripcionCuenta {
    DescripcionCuenta {
        id: "fake-1".into(),
        binario: PathBuf::from(env!("CARGO_BIN_EXE_zumby-mod-fake")),
        args: args.iter().map(|a| a.to_string()).collect(),
        pausada: false,
    }
}

fn carpeta(nombre: &str) -> PathBuf {
    let c = std::env::temp_dir().join(format!("zumby-test-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&c);
    c
}

/// Espera a un aviso que cumpla `condicion` (descarta los demás).
fn esperar(rx: &mpsc::Receiver<Aviso>, condicion: impl Fn(&Aviso) -> bool) -> Aviso {
    let limite = Instant::now() + Duration::from_secs(15);
    loop {
        let quedan = limite.saturating_duration_since(Instant::now());
        let aviso = rx.recv_timeout(quedan).expect("no llegó el aviso esperado");
        if condicion(&aviso) {
            return aviso;
        }
    }
}

/// Una web mínima en este ordenador: `/a` redirige a la página, con su portada (la cabecera de un
/// PNG de 1200×630) en una dirección relativa.
fn servidor_web() -> String {
    use std::io::{BufRead, BufReader, Write};
    let servidor = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let direccion = format!("http://{}", servidor.local_addr().unwrap());
    std::thread::spawn(move || {
        for conexion in servidor.incoming() {
            let Ok(mut c) = conexion else { return };
            let mut lineas = BufReader::new(c.try_clone().unwrap()).lines().map_while(Result::ok);
            let peticion = lineas.next().unwrap_or_default();
            lineas.take_while(|l| !l.is_empty()).for_each(drop);
            let (cabeceras, cuerpo): (&str, Vec<u8>) = match peticion.split(' ').nth(1) {
                Some("/a") => ("302 Found\r\nLocation: /pagina", Vec::new()),
                Some("/pagina") => (
                    "200 OK\r\nContent-Type: text/html; charset=utf-8",
                    br#"<title>No</title><meta property="og:title" content="Mi web">
                        <meta property="og:description" content="Hecha &amp; probada">
                        <meta property="og:image" content="portada.png">"#
                        .to_vec(),
                ),
                Some("/portada.png") => {
                    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
                    png.extend(1200u32.to_be_bytes());
                    png.extend(630u32.to_be_bytes());
                    png.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
                    ("200 OK\r\nContent-Type: image/png", png)
                }
                _ => ("404 Not Found", Vec::new()),
            };
            let _ = write!(c, "HTTP/1.1 {cabeceras}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", cuerpo.len());
            let _ = c.write_all(&cuerpo);
        }
    });
    direccion
}

#[test]
fn sincroniza_envia_y_recibe() {
    let datos = carpeta("nucleo");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();

    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    // Dos avisos de chats: tras la lista y tras el historial inicial.
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));

    let chats = nucleo.chats().unwrap();
    assert_eq!(chats.len(), 8);
    assert!(chats.iter().any(|(c, chat)| c == "fake-1" && chat.title == "Ana García" && chat.unread == 2));
    let pagina = nucleo.historial("fake-1", "1", None, 50).unwrap();
    assert_eq!(pagina.len(), 50);
    assert_eq!(pagina[49].mensaje.id, "400");
    let anterior = nucleo.historial("fake-1", "1", Some("351"), 50).unwrap();
    assert_eq!(anterior[49].mensaje.id, "350");
    assert_eq!(nucleo.nombre_propio("fake-1").as_deref(), Some("Joan"));

    // Lo anterior a lo sincronizado (los 100 últimos) se pide al módulo y queda en la base.
    assert!(nucleo.historial("fake-1", "1", Some("301"), 50).unwrap().is_empty());
    nucleo.pedir_anteriores("fake-1", "1", Some("301".into()));
    let llegados = esperar(&rx, |a| matches!(a, Aviso::Anteriores { .. }));
    assert!(matches!(llegados, Aviso::Anteriores { cuantos: 50, .. }));
    let antiguos = nucleo.historial("fake-1", "1", Some("301"), 50).unwrap();
    assert_eq!((antiguos[0].mensaje.id.as_str(), antiguos[49].mensaje.id.as_str()), ("251", "300"));
    nucleo.pedir_anteriores("fake-1", "1", Some("1".into()));
    let fin = esperar(&rx, |a| matches!(a, Aviso::Anteriores { .. }));
    assert!(matches!(fin, Aviso::Anteriores { cuantos: 0, .. }), "antes del primero no hay nada");

    // Enviar (respondiendo al 399): llega el propio, enviado (✓), y lo leen (✓✓) antes de
    // contestar; tras "escribiendo", la respuesta (en directo).
    nucleo.enviar_texto("fake-1", "1", FormattedText::plain("📳"), Some("399".into()));
    let propio = esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if mensaje.outgoing));
    let Aviso::Mensaje { mensaje: enviado, nuevo: true, .. } = propio else { panic!("no es nuevo") };
    assert_eq!(enviado.reply_to.as_deref(), Some("399"));
    assert_eq!(enviado.status, Some(MessageStatus::Sent));
    let leido = esperar(&rx, |a| matches!(a, Aviso::Confirmados { .. }));
    let Aviso::Confirmados { ids, estado, .. } = leido else { unreachable!() };
    assert!(ids.contains(&enviado.id) && estado == MessageStatus::Read, "{ids:?}");
    let guardado = nucleo.mensaje("fake-1", "1", &enviado.id).unwrap().unwrap();
    assert_eq!(guardado.mensaje.status, Some(MessageStatus::Read));
    esperar(&rx, |a| matches!(a, Aviso::Escribiendo { evento, .. } if evento.typing));
    let respuesta = esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if !mensaje.outgoing));
    let Aviso::Mensaje { mensaje, en_directo, .. } = respuesta else { unreachable!() };
    assert!(en_directo);
    assert_eq!(mensaje.content.text(), "📳");

    // Todo queda en la base: el chat sube arriba con un no leído más.
    let ultimos = nucleo.historial("fake-1", "1", None, 2).unwrap();
    assert_eq!(ultimos.len(), 2);
    assert!(ultimos[0].mensaje.outgoing && !ultimos[1].mensaje.outgoing);
    let (_, ana) = &nucleo.chats().unwrap()[0];
    assert_eq!((ana.title.as_str(), ana.unread), ("Ana García", 3));
    nucleo.marcar_leido("fake-1", "1");
    assert_eq!(nucleo.chat("fake-1", "1").unwrap().unwrap().unread, 0);

    nucleo.guardar_borrador("fake-1", "1", Some("hola")).unwrap();
    drop(nucleo);

    // Al volver a abrir, lo guardado sigue ahí y no se vuelve a pedir el historial.
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    assert_eq!(nucleo.historial("fake-1", "1", None, 1).unwrap()[0].mensaje.content.text(), "📳");
    assert_eq!(nucleo.borrador("fake-1", "1").unwrap().as_deref(), Some("hola"));
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    drop(nucleo);
    std::fs::remove_dir_all(&datos).unwrap();
}

/// Con la app cerrada llegan 300 mensajes a Ana (`--historial-extra`): al volver, el núcleo
/// baja los últimos 250 y deja un hueco con lo que falta, que se rellena al pedir lo anterior.
#[test]
fn huecos_del_historial() {
    let datos = carpeta("huecos");
    let clave = Clave::generar().unwrap();
    let arrancar = |args: &[&str]| {
        let (tx, rx) = mpsc::channel();
        let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(args)], move |a| {
            let _ = tx.send(a);
        })
        .unwrap();
        esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
        esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
        (nucleo, rx)
    };
    let ids = |p: &[zumby_core::almacen::MensajeGuardado]| -> Vec<u32> {
        p.iter().map(|m| m.mensaje.id.parse().unwrap()).collect()
    };

    // Primera vez: los 100 últimos (301 a 400).
    let (nucleo, _rx) = arrancar(&[]);
    assert_eq!(ids(&nucleo.historial("fake-1", "1", None, 50).unwrap()).last(), Some(&400));
    drop(nucleo);

    // Vuelve con 300 más (401 a 700): baja 5 páginas (446 a 700) y no enlaza.
    let (nucleo, rx) = arrancar(&["--historial-extra", "300"]);
    let ultima = ids(&nucleo.historial("fake-1", "1", None, 50).unwrap());
    assert_eq!((ultima[0], ultima[49]), (651, 700));
    // Subiendo, la página se para en el hueco (446) en lugar de saltar a 400.
    assert_eq!(ids(&nucleo.historial("fake-1", "1", Some("447"), 50).unwrap()), [446]);
    assert!(nucleo.historial("fake-1", "1", Some("446"), 50).unwrap().is_empty());

    // Al pedir lo anterior al hueco llega lo que falta (y uno de los guardados): se cierra.
    nucleo.pedir_anteriores("fake-1", "1", Some("446".into()));
    esperar(&rx, |a| matches!(a, Aviso::Anteriores { .. }));
    let relleno = ids(&nucleo.historial("fake-1", "1", Some("446"), 50).unwrap());
    assert_eq!((relleno[0], relleno[49]), (396, 445));
    assert_eq!(ids(&nucleo.historial("fake-1", "1", Some("396"), 50).unwrap()).len(), 50, "de seguido hasta 301");

    // Abrir el chat otra vez en la misma sesión no vuelve a pedir nada.
    nucleo.ponerse_al_dia("fake-1", "1");
    let otra_vez = esperar(&rx, |a| matches!(a, Aviso::AlDia { .. }));
    assert!(matches!(otra_vez, Aviso::AlDia { nuevos: None, .. }), "{otra_vez:?}");
    drop(nucleo);
    let _ = std::fs::remove_dir_all(&datos);
}

/// Un mensaje que no está guardado lo encuentra el servicio y se puede ver lo de alrededor.
#[test]
fn buscar_en_los_mensajes_y_saltar_a_uno_antiguo() {
    let datos = carpeta("buscar");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    let en_ana = Some(("fake-1".to_string(), "1".to_string()));

    // Guardados están del 301 al 400.
    nucleo.buscar_mensajes("NOSTALG", en_ana, 50, 7);
    let Aviso::MensajesEncontrados { turno: 7, resultados } =
        esperar(&rx, |a| matches!(a, Aviso::MensajesEncontrados { .. }))
    else {
        panic!("otro turno")
    };
    assert!(!resultados.is_empty());
    assert!(resultados.iter().all(|(c, e)| c == "fake-1" && e.chat == "1" && e.id.parse::<u32>().unwrap() > 300));

    assert_eq!(nucleo.cuentas_que_buscan(), ["fake-1"]);
    nucleo.buscar_mensajes_en_el_servicio("fake-1", "nostalgia", Some("1"), "", 8);
    let a = esperar(&rx, |a| matches!(a, Aviso::MensajesDelServicio { .. }));
    let Aviso::MensajesDelServicio { turno: 8, resultado: Ok(f), .. } = a else { panic!("{a:?}") };
    let id = f.messages.iter().map(|m| m.message.id.parse::<u32>().unwrap()).min().unwrap();
    assert!(id < 300 && f.next_offset.is_some());

    let centro = id.to_string();
    assert!(nucleo.historial_alrededor("fake-1", "1", &centro, 50).unwrap().0.is_empty(), "aún no está");
    nucleo.pedir_alrededor("fake-1", "1", &centro);
    esperar(&rx, |a| matches!(a, Aviso::Alrededor { hay: true, .. }));
    let (trozo, fin) = nucleo.historial_alrededor("fake-1", "1", &centro, 50).unwrap();
    let ids: Vec<u32> = trozo.iter().map(|m| m.mensaje.id.parse().unwrap()).collect();
    assert!(ids.contains(&id) && ids.windows(2).all(|p| p[1] == p[0] + 1) && !fin, "{ids:?}");
    // Lo de siempre sigue empezando donde empezaba.
    assert!(nucleo.historial("fake-1", "1", Some("301"), 50).unwrap().is_empty());

    nucleo.pedir_alrededor("fake-1", "1", "999999");
    esperar(&rx, |a| matches!(a, Aviso::Alrededor { hay: false, .. }));
    drop(nucleo);
    let _ = std::fs::remove_dir_all(&datos);
}

#[test]
fn mensajes_espontaneos() {
    let datos = carpeta("espontaneos");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let _nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--mensajes-cada", "1"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    let llegado = esperar(&rx, |a| matches!(a, Aviso::Mensaje { .. }));
    assert!(matches!(llegado, Aviso::Mensaje { en_directo: true, nuevo: true, .. }));
    drop(_nucleo);

    // Con la misma base, otra sesión: sus mensajes también son nuevos (antes repetían los ids de
    // la sesión anterior y no avisaban).
    let (tx, rx) = mpsc::channel();
    let _nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--mensajes-cada", "1"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    let llegado = esperar(&rx, |a| matches!(a, Aviso::Mensaje { .. }));
    assert!(matches!(llegado, Aviso::Mensaje { en_directo: true, nuevo: true, .. }), "{llegado:?}");
}

/// Pausar deja la cuenta sin proceso pero con sus chats; cerrar sesión la quita con sus datos.
#[test]
fn pausar_y_cerrar_sesion() {
    let datos = carpeta("sesion");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--mensajes-cada", "0"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    assert!(nucleo.pid("fake-1").is_some());

    nucleo.pausar("fake-1");
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::EnPausa, .. }));
    assert_eq!(nucleo.pid("fake-1"), None);
    assert!(!nucleo.chats().unwrap().is_empty(), "en pausa se siguen viendo sus chats");
    nucleo.reanudar("fake-1");
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));

    let carpeta_cuenta = datos.join("cuentas").join("fake-1");
    assert!(carpeta_cuenta.exists());
    nucleo.cerrar_sesion("fake-1");
    assert!(nucleo.chats().unwrap().is_empty(), "la cuenta sale al momento");
    let fin = esperar(&rx, |a| matches!(a, Aviso::SesionCerrada { .. }));
    assert!(matches!(fin, Aviso::SesionCerrada { en_servicio: true, .. }));
    assert!(!carpeta_cuenta.exists(), "sus datos se borran");
}

#[test]
fn vincular_con_numero_codigo_y_contrasena() {
    use zumby_core::nucleo::EstadoLogin;
    let datos = carpeta("vincular");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let login = |a: &Aviso| matches!(a, Aviso::Login { .. });
    let estado = |a: Aviso| match a {
        Aviso::Login { estado, .. } => estado,
        _ => unreachable!(),
    };
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--sin-vincular"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();

    assert_eq!(estado(esperar(&rx, login)), EstadoLogin::SinVincular);
    nucleo.vincular("fake-1");
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Qr(q) if q.starts_with("zumby-fake://")));

    // Un número sin prefijo no vale; con él llega el código. Acaba en 0: pide contraseña.
    nucleo.vincular_con_numero("fake-1", "600 000 000".into());
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Error(e) if e.contains("PHONE_NUMBER_INVALID")));
    nucleo.vincular_con_numero("fake-1", "+34 600 000 000".into());
    let EstadoLogin::Codigo(c) = estado(esperar(&rx, login)) else { panic!("se esperaba el código") };
    assert_eq!((c.phone_number.as_str(), c.delivery.as_str(), c.length), ("+34600000000", "app", Some(5)));
    nucleo.enviar_codigo("fake-1", "11111".into());
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Error(e) if e.contains("PHONE_CODE_INVALID")));
    nucleo.enviar_codigo("fake-1", "12345".into());
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Contrasena { reintento: false, .. }));
    nucleo.enviar_contrasena("fake-1", "zumby".into());
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Vinculada { nombre } if nombre == "Joan"));
    drop(nucleo);

    // Ya vinculada: al volver a arrancar no pide nada.
    let (tx, rx) = mpsc::channel();
    let _nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--sin-vincular"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    assert!(matches!(estado(esperar(&rx, login)), EstadoLogin::Vinculada { .. }));
    let _ = std::fs::remove_dir_all(&datos);
}

#[test]
fn enviar_un_fichero() {
    use zumby_core::nucleo::Saliente;
    use zumby_core::protocolo::{MediaKind, MessageContent};

    let datos = carpeta("enviar-medio");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));

    // Un "documento" fuera de la carpeta de datos: el núcleo lo copia a la de la cuenta.
    let origen = datos.with_extension("informe.pdf");
    std::fs::write(&origen, b"%PDF-1.4 prueba").unwrap();
    let saliente = Saliente {
        tipo: MediaKind::Document,
        origen: origen.clone(),
        pie: FormattedText::plain("El informe"),
        duracion: 0,
        onda: None,
        ancho: None,
        alto: None,
        mime: None,
        miniatura: None,
        respuesta: None,
    };
    nucleo.enviar_medio("fake-1", "1", saliente);
    let propio = esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if mensaje.outgoing));
    let Aviso::Mensaje { mensaje, nuevo: true, .. } = propio else { panic!("no es nuevo") };
    let MessageContent::Document { file, caption } = &mensaje.content else { panic!("{:?}", mensaje.content) };
    assert_eq!(caption.text, "El informe");
    assert_eq!(file.file_name.as_deref(), Some(origen.file_name().unwrap().to_str().unwrap()));
    let copia = PathBuf::from(file.path.as_deref().unwrap());
    assert!(copia.starts_with(datos.join("cuentas/fake-1/enviados")), "{}", copia.display());
    assert_eq!(std::fs::read(&copia).unwrap(), b"%PDF-1.4 prueba");
    let fin = esperar(&rx, |a| matches!(a, Aviso::Enviado { .. }));
    assert!(matches!(fin, Aviso::Enviado { error: None, .. }));
    // Queda guardado con la ruta de la copia.
    let ultimo = nucleo.historial("fake-1", "1", None, 1).unwrap();
    assert_eq!(ultimo[0].mensaje.id, mensaje.id);

    // Un fichero que no existe: llega el error.
    let saliente = Saliente { origen: datos.join("no-existe.png"), tipo: MediaKind::Photo, ..saliente_vacio() };
    nucleo.enviar_medio("fake-1", "1", saliente);
    let fallo = esperar(&rx, |a| matches!(a, Aviso::Enviado { .. }));
    assert!(matches!(fallo, Aviso::Enviado { error: Some(_), .. }));

    drop(nucleo);
    let _ = std::fs::remove_file(origen);
    let _ = std::fs::remove_dir_all(datos);
}

fn saliente_vacio() -> zumby_core::nucleo::Saliente {
    zumby_core::nucleo::Saliente {
        tipo: zumby_core::protocolo::MediaKind::Document,
        origen: PathBuf::new(),
        pie: FormattedText::default(),
        duracion: 0,
        onda: None,
        ancho: None,
        alto: None,
        mime: None,
        miniatura: None,
        respuesta: None,
    }
}

#[test]
fn editar_y_borrar() {
    let datos = carpeta("editar");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&["--previas-locales"])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));

    nucleo.enviar_texto("fake-1", "2", FormattedText::plain("Hola Marc"), None);
    let propio = esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if mensaje.outgoing));
    let Aviso::Mensaje { mensaje, .. } = propio else { unreachable!() };

    // Lo propio se puede editar y borrar para todos.
    nucleo.acciones("fake-1", "2", &mensaje.id);
    let Aviso::Acciones { acciones, .. } = esperar(&rx, |a| matches!(a, Aviso::Acciones { .. })) else {
        unreachable!()
    };
    let acciones = acciones.unwrap();
    assert!(acciones.can_edit && acciones.can_delete_for_all && acciones.can_delete_for_me);

    nucleo.editar("fake-1", "2", &mensaje.id, FormattedText::plain("Hola, Marc"));
    let Aviso::Editado { evento, .. } = esperar(&rx, |a| matches!(a, Aviso::Editado { .. })) else { unreachable!() };
    assert_eq!(evento.content.unwrap().text(), "Hola, Marc");
    let guardado = nucleo.mensaje("fake-1", "2", &mensaje.id).unwrap().unwrap();
    assert_eq!(guardado.mensaje.content.text(), "Hola, Marc");

    // Un enlace: se lee la web, y la vista previa llega después y no cuenta como edición.
    let web = servidor_web();
    nucleo.enviar_texto("fake-1", "2", FormattedText::plain(format!("Mira {web}/a")), None);
    let Aviso::Editado { evento, .. } = esperar(&rx, |a| matches!(a, Aviso::Editado { .. })) else { unreachable!() };
    let m = nucleo.mensaje("fake-1", "2", &evento.message_id).unwrap().unwrap().mensaje;
    assert_eq!(m.edit_date, None);
    let zumby_protocol::MessageContent::Text { preview: Some(p), .. } = m.content else { panic!("sin vista previa") };
    assert_eq!(p.url, format!("{web}/a"));
    assert_eq!((p.title.as_deref(), p.description.as_deref()), (Some("Mi web"), Some("Hecha & probada")));
    let imagen = p.image.expect("sin imagen");
    assert_eq!((imagen.width, imagen.height, p.large), (Some(1200), Some(630), true));
    assert!(std::path::Path::new(imagen.path.as_deref().unwrap()).exists());

    // Para todos: se queda como borrado. Solo para mí (uno de Marc): fuera de la base.
    nucleo.borrar("fake-1", "2", vec![mensaje.id.clone()], true);
    esperar(&rx, |a| matches!(a, Aviso::Borrado { .. }));
    assert!(nucleo.mensaje("fake-1", "2", &mensaje.id).unwrap().unwrap().borrado);
    assert!(nucleo.mensaje("fake-1", "2", "60").unwrap().is_some());
    nucleo.borrar("fake-1", "2", vec!["60".into()], false);
    let quitados = esperar(&rx, |a| matches!(a, Aviso::Quitados { .. }));
    assert!(matches!(quitados, Aviso::Quitados { ids, .. } if ids == ["60"]));
    assert!(nucleo.mensaje("fake-1", "2", "60").unwrap().is_none());

    // Reaccionar: llega el cambio (ya guardado) y otra reacción sustituye a la tuya.
    nucleo.acciones("fake-1", "2", "59");
    let Aviso::Acciones { acciones, .. } = esperar(&rx, |a| matches!(a, Aviso::Acciones { .. })) else {
        unreachable!()
    };
    assert!(acciones.unwrap().reactions.contains(&"🔥".to_string()));
    nucleo.reaccionar("fake-1", "2", "59", "🔥", true);
    esperar(&rx, |a| matches!(a, Aviso::Reacciones { id, .. } if id == "59"));
    let mias = |n: &Nucleo| -> Vec<String> {
        let g = n.mensaje("fake-1", "2", "59").unwrap().unwrap();
        g.mensaje.reactions.into_iter().filter(|r| r.chosen).map(|r| r.emoji).collect()
    };
    assert_eq!(mias(&nucleo), ["🔥"]);
    nucleo.reaccionar("fake-1", "2", "59", "👍", true);
    esperar(&rx, |a| matches!(a, Aviso::Reacciones { id, .. } if id == "59"));
    assert_eq!(mias(&nucleo), ["👍"]);
    nucleo.reaccionar("fake-1", "2", "59", "👍", false);
    esperar(&rx, |a| matches!(a, Aviso::Reacciones { id, .. } if id == "59"));
    assert!(mias(&nucleo).is_empty());

    // Lo de otro no se edita: el módulo lo rechaza y llega el fallo.
    nucleo.editar("fake-1", "2", "58", FormattedText::plain("no"));
    let fallo = esperar(&rx, |a| matches!(a, Aviso::Fallo { .. }));
    assert!(matches!(fallo, Aviso::Fallo { error, .. } if error.starts_with("No se pudo editar")));

    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn mini_apps() {
    let datos = carpeta("miniapps");
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &Clave::generar().unwrap(), vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    let abrir = |origen: WebAppSource, confiados: &[&str]| {
        nucleo.abrir_miniapp("fake-1", "6", origen, confiados.iter().map(|b| b.to_string()).collect());
        let a = esperar(&rx, |a| matches!(a, Aviso::MiniApp { .. }));
        let Aviso::MiniApp { respuesta, .. } = a else { unreachable!() };
        respuesta.unwrap()
    };
    // Hasta que el usuario dice que sí, sin la dirección.
    let bot = abrir(WebAppSource::Menu, &["otro"]).unwrap();
    assert_eq!(bot.url, None);
    assert!(abrir(WebAppSource::Menu, &[&bot.bot_id]).unwrap().url.is_some());
    // Un botón que no es de una mini app.
    let boton = |text: &str| WebAppSource::Button { message_id: "40".into(), row: 2, column: 1, text: text.into() };
    assert_eq!(abrir(boton("Ver logs"), &[]), None);
    assert!(abrir(boton("Mini app"), &[]).is_some());

    let pedir = |id: &str, method: &str, params: &str| {
        let p = WebAppRequestParams { bot_id: bot.bot_id.clone(), method: method.into(), params: params.into() };
        nucleo.peticion_miniapp("fake-1", 7, id.into(), p);
        let a = esperar(&rx, |a| matches!(a, Aviso::PeticionMiniApp { ventana: 7, id: i, .. } if i == id));
        let Aviso::PeticionMiniApp { resultado, .. } = a else { unreachable!() };
        resultado
    };
    assert_eq!(pedir("1", "saveStorageValue", r#"{"key":"a","value":"b"}"#).unwrap(), "true");
    assert_eq!(pedir("2", "getStorageValues", r#"{"keys":["a"]}"#).unwrap(), r#"{"a":"b"}"#);
    assert!(pedir("3", "otraCosa", "{}").is_err());

    let p = SendWebAppDataParams { bot_id: bot.bot_id, button: "Abrir el panel".into(), data: "pedido 3".into() };
    nucleo.datos_de_miniapp("fake-1", p);
    let texto = |a: &Aviso| format!("{a:?}").contains("me ha mandado: pedido 3");
    esperar(&rx, |a| matches!(a, Aviso::Mensaje { .. }) && texto(a));
    drop(nucleo);
    let _ = std::fs::remove_dir_all(&datos);
}

#[test]
fn bot_con_botones_y_teclado() {
    let datos = carpeta("bot");
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &Clave::generar().unwrap(), vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    let guardado = |id: &str| nucleo.mensaje("fake-1", "6", id).unwrap();
    let limite = Instant::now() + Duration::from_secs(10);
    while guardado("40").is_none() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(50));
    }

    // Los botones se guardan con el mensaje.
    let botones = guardado("40").unwrap().mensaje.buttons;
    assert_eq!(botones[0][1].text, "Ver logs");
    assert!(matches!(botones[1][0].action, ButtonAction::Url { .. }));

    nucleo.pulsar_boton("fake-1", "6", "40", 0, 1, "Ver logs");
    let Aviso::Boton { respuesta, .. } = esperar(&rx, |a| matches!(a, Aviso::Boton { .. })) else { unreachable!() };
    assert!(respuesta.unwrap().alert);
    // Si en ese sitio hay otro botón, no se pulsa.
    nucleo.pulsar_boton("fake-1", "6", "40", 0, 0, "Ver logs");
    let Aviso::Boton { respuesta, .. } = esperar(&rx, |a| matches!(a, Aviso::Boton { .. })) else { unreachable!() };
    assert!(respuesta.is_err());

    // El teclado sale y se va al elegir; al terminar, el mensaje editado cambia de botones.
    let teclado =
        |hay: bool| move |a: &Aviso| matches!(a, Aviso::Teclado { evento, .. } if evento.keyboard.is_some() == hay);
    nucleo.enviar_texto("fake-1", "6", FormattedText::plain("/desplegar"), None);
    esperar(&rx, teclado(true));
    nucleo.enviar_texto("fake-1", "6", FormattedText::plain("DEV"), None);
    esperar(&rx, teclado(false));
    let fin = esperar(&rx, |a| matches!(a, Aviso::Editado { evento, .. } if evento.buttons.is_some()));
    let Aviso::Editado { evento, .. } = fin else { unreachable!() };
    assert_eq!(guardado(&evento.message_id).unwrap().mensaje.buttons[0][0].text, "Ver logs");

    // Buscar con el bot y enviar un resultado. Con quien no es un bot, nada.
    let buscar = |bot: &str, texto: &str, pagina: &str, turno: u64| {
        nucleo.buscar_con_bot("fake-1", "6", bot, texto, pagina, turno);
        let a = esperar(&rx, |a| matches!(a, Aviso::Encontrado { turno: t, .. } if *t == turno));
        let Aviso::Encontrado { resultados, .. } = a else { unreachable!() };
        resultados.unwrap()
    };
    assert_eq!(buscar("ana", "2.14", "", 1).query_id, "");
    let r = buscar("despliegues_bot", "2.14", "", 2);
    assert_eq!((r.results.len(), r.next_offset.as_str()), (1, ""));
    // Por páginas, hasta la última.
    let (mut ids, mut pagina) = (Vec::new(), String::new());
    for turno in 3..7 {
        let p = buscar("despliegues_bot", "", &pagina, turno);
        ids.extend(p.results.into_iter().map(|r| r.id));
        pagina = p.next_offset;
    }
    assert!(pagina.is_empty());
    assert_eq!((ids.len(), ids[0].as_str(), ids[37].as_str()), (38, "v2.37.0", "v2.0.0"));
    let params = SendInlineResultParams {
        chat_id: "6".into(),
        query_id: r.query_id,
        result_id: r.results[0].id.clone(),
        reply_to: None,
    };
    nucleo.enviar_encontrado("fake-1", params);
    esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if mensaje.content.text() == "Versión v2.14.0"));

    // Lo que borra un bot desaparece (en los demás chats queda «Se eliminó este mensaje»).
    nucleo.enviar_texto("fake-1", "6", FormattedText::plain("/video"), None);
    let Aviso::Quitados { ids, .. } = esperar(&rx, |a| matches!(a, Aviso::Quitados { .. })) else { unreachable!() };
    assert!(guardado(&ids[0]).is_none());

    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn descubrir_ver_y_seguir_un_canal() {
    let datos = carpeta("descubrir");
    let clave = Clave::generar().unwrap();
    let arrancar = || {
        let (tx, rx) = mpsc::channel();
        let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
            let _ = tx.send(a);
        })
        .unwrap();
        esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
        (nucleo, rx)
    };
    let (nucleo, rx) = arrancar();
    let buscar = |texto: &str, turno| {
        nucleo.buscar_publicos("fake-1", texto, turno);
        match esperar(&rx, |a| matches!(a, Aviso::Publicos { turno: t, .. } if *t == turno)) {
            Aviso::Publicos { resultados, .. } => resultados.unwrap(),
            _ => unreachable!(),
        }
    };
    assert_eq!(buscar("", 1).len(), 4);
    let encontrados = buscar("@rustal", 2);
    assert_eq!((encontrados.len(), encontrados[0].username.as_deref()), (1, Some("rustaldia")));
    let canal = encontrados[0].chat.clone();
    assert!(canal.not_joined && encontrados[0].verified);

    // Verlo sin seguirlo: tiene mensajes, pero no sale en la lista.
    let en_lista = |n: &Nucleo| n.chats().unwrap().iter().any(|(_, c)| c.id == canal.id);
    nucleo.ver_publico("fake-1", &canal).unwrap();
    nucleo.ponerse_al_dia("fake-1", &canal.id);
    esperar(&rx, |a| matches!(a, Aviso::AlDia { chat, nuevos, .. } if *chat == canal.id && *nuevos > Some(0)));
    assert!(!en_lista(&nucleo));
    assert!(!nucleo.historial("fake-1", &canal.id, None, 10).unwrap().is_empty());

    // También salen grupos, bots y personas, por su nombre o por su usuario.
    let tipos: Vec<ChatKind> = buscar("rust", 3).iter().map(|e| e.chat.kind).collect();
    for tipo in [ChatKind::Channel, ChatKind::Group, ChatKind::Bot, ChatKind::Direct] {
        assert!(tipos.contains(&tipo), "{tipo:?} en {tipos:?}");
    }
    let bot = buscar("@rust_docs_bot", 4).remove(0).chat;
    // Al escribirle pasa a la lista.
    nucleo.ver_publico("fake-1", &bot).unwrap();
    let bot_en_lista = || nucleo.chats().unwrap().iter().any(|(_, c)| c.id == bot.id);
    assert!(!bot_en_lista());
    nucleo.enviar_texto("fake-1", &bot.id, FormattedText::plain("/start"), None);
    let limite = Instant::now() + Duration::from_secs(5);
    while !bot_en_lista() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(bot_en_lista());

    // Un enlace de invitación dice de qué chat es, sin entrar; se entra al pedirlo.
    let enlace = "https://t.me/+zumbyPrueba";
    let privado = buscar(enlace, 5).remove(0);
    assert_eq!(privado.invite.as_deref(), Some(enlace));
    assert!(privado.chat.not_joined && buscar("montseny", 6).is_empty());
    nucleo.unirse_con_enlace("fake-1", enlace);
    let Aviso::Unido { chat: grupo, .. } = esperar(&rx, |a| matches!(a, Aviso::Unido { .. })) else { unreachable!() };
    assert!(nucleo.chats().unwrap().iter().any(|(_, c)| c.id == grupo.id));
    let ya_dentro = buscar(enlace, 7).remove(0);
    assert!(ya_dentro.invite.is_none() && !ya_dentro.chat.not_joined);
    // Con otro enlace tienen que aceptarte, y otro ha caducado.
    for (enlace, texto) in [("https://t.me/+zumbyPermiso", "Has pedido entrar"), ("https://t.me/+nada", "caducado")] {
        nucleo.unirse_con_enlace("fake-1", enlace);
        esperar(&rx, |a| matches!(a, Aviso::Fallo { error, .. } if error.contains(texto)));
    }
    // Y se sale.
    nucleo.dejar_chat("fake-1", &grupo.id);
    esperar(&rx, |a| matches!(a, Aviso::ChatQuitado { chat, .. } if *chat == grupo.id));
    assert!(nucleo.chat("fake-1", &grupo.id).unwrap().is_none());

    // Al volver a arrancar no queda nada suyo.
    drop(nucleo);
    let (nucleo, rx) = arrancar();
    assert!(nucleo.chat("fake-1", &canal.id).unwrap().is_none());

    nucleo.ver_publico("fake-1", &canal).unwrap();
    nucleo.unirse("fake-1", &canal.id);
    let limite = Instant::now() + Duration::from_secs(5);
    while !en_lista(&nucleo) && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(en_lista(&nucleo));
    // Verlo otra vez no lo saca de la lista.
    nucleo.ver_publico("fake-1", &canal).unwrap();
    assert!(en_lista(&nucleo));
    nucleo.unirse("fake-1", "1");
    esperar(&rx, |a| matches!(a, Aviso::Fallo { chat, .. } if chat == "1"));

    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn canal_vistas_silenciar_y_dejar() {
    let datos = carpeta("canal");
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &Clave::generar().unwrap(), vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    let vistas = |id: &str| nucleo.mensaje("fake-1", "7", id).unwrap().and_then(|g| g.mensaje.views);
    let limite = Instant::now() + Duration::from_secs(10);
    while vistas("30").is_none() && Instant::now() < limite {
        std::thread::sleep(Duration::from_millis(50));
    }

    // Verlas las cuenta, y después llega el cambio en directo.
    let antes = vistas("29").unwrap();
    let ultima = vistas("30").unwrap();
    nucleo.chat_abierto("fake-1", "7", true);
    nucleo.ver_mensajes("fake-1", "7", vec!["29".into(), "30".into()]);
    // La respuesta y el cambio en directo pueden llegar en cualquier orden.
    let limite = Instant::now() + Duration::from_secs(5);
    while (vistas("29"), vistas("30")) != (Some(antes + 1), Some(ultima + 6)) && Instant::now() < limite {
        esperar(&rx, |a| matches!(a, Aviso::Vistas { .. }));
    }
    assert_eq!((vistas("29"), vistas("30")), (Some(antes + 1), Some(ultima + 6)));

    let silenciado = || nucleo.chat("fake-1", "7").unwrap().unwrap().muted;
    let esperar_silencio = |estado: bool| {
        let limite = Instant::now() + Duration::from_secs(5);
        while silenciado() != estado && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(silenciado(), estado);
    };
    for estado in [true, false] {
        nucleo.silenciar("fake-1", "7", estado, None);
        esperar_silencio(estado);
    }
    // Un rato: vuelve solo.
    nucleo.silenciar("fake-1", "7", true, Some(1));
    esperar_silencio(true);
    esperar_silencio(false);

    // Si el servicio no deja, el chat se queda como estaba.
    nucleo.dejar_chat("fake-1", "1");
    esperar(&rx, |a| matches!(a, Aviso::Fallo { chat, .. } if chat == "1"));
    assert!(nucleo.chat("fake-1", "1").unwrap().is_some());
    nucleo.dejar_chat("fake-1", "7");
    esperar(&rx, |a| matches!(a, Aviso::ChatQuitado { chat, .. } if chat == "7"));
    assert!(nucleo.chat("fake-1", "7").unwrap().is_none() && vistas("30").is_none());

    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn estados() {
    use zumby_core::nucleo::HechoHistoria;
    use zumby_core::protocolo::{PostStoryParams, StoryAudience, StoryContent, StoryRef};
    let datos = carpeta("estados");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Historias { .. }));
    let de = |chat: &str| nucleo.historias().into_iter().map(|(_, h)| h).find(|h| h.chat_id == chat).unwrap();
    let vistos = |chat: &str| de(chat).stories.iter().filter(|s| s.seen).count();
    assert_eq!((de("1").stories.len(), vistos("1"), de("1").title.as_str()), (3, 0, "Ana García"));
    assert!(de("yo").is_self && de("pedro").hidden);

    // Pedirlo no lo marca como visto; abrirlo, sí.
    let una = StoryRef { chat_id: "1".into(), story_id: "1".into() };
    nucleo.pedir_historia("fake-1", una.clone());
    let Aviso::Historia { resultado, .. } = esperar(&rx, |a| matches!(a, Aviso::Historia { .. })) else {
        unreachable!()
    };
    let historia = resultado.unwrap();
    assert!(matches!(historia.content, StoryContent::Text { .. }) && historia.can_reply);
    assert_eq!(vistos("1"), 0);
    nucleo.historia_abierta("fake-1", una.clone(), true);
    esperar(&rx, |a| matches!(a, Aviso::Historias { .. }));
    assert_eq!(vistos("1"), 1);

    let hecho = || match esperar(&rx, |a| matches!(a, Aviso::HistoriaHecho { .. })) {
        Aviso::HistoriaHecho { resultado, .. } => resultado,
        _ => unreachable!(),
    };
    nucleo.reaccionar_historia("fake-1", una.clone(), Some("❤".into()));
    assert_eq!(hecho(), Ok(HechoHistoria::Reaccion(Some("❤".into()))));
    // La respuesta va al chat con quien lo publicó.
    nucleo.responder_historia("fake-1", una, FormattedText::plain("¡Qué envidia!"));
    assert_eq!(hecho(), Ok(HechoHistoria::Respondida));
    let ultimos = nucleo.historial("fake-1", "1", None, 5).unwrap();
    assert!(ultimos.iter().any(|m| m.mensaje.content.text() == "¡Qué envidia!"));
    nucleo.responder_historia(
        "fake-1",
        StoryRef { chat_id: "7".into(), story_id: "1".into() },
        FormattedText::plain("x"),
    );
    assert!(hecho().is_err());

    // Publicar, ver quién lo ha visto y eliminar.
    assert_eq!(nucleo.cuentas_con_historias(), ["fake-1"]);
    nucleo.permiso_historia("fake-1");
    esperar(&rx, |a| matches!(a, Aviso::PermisoHistoria { resultado: Ok(p), .. } if p.allowed));
    let foto = datos.join("preparada.jpg");
    std::fs::write(&foto, b"jpg").unwrap();
    let nueva = PostStoryParams {
        path: foto.display().to_string(),
        video: false,
        duration_ms: 0,
        caption: FormattedText::plain("De paseo"),
        audience: StoryAudience::Contacts,
        people: vec!["2".into()],
        text: None,
    };
    nucleo.publicar_historia("fake-1", nueva);
    // La respuesta y el evento pueden llegar en cualquier orden.
    let (mut publicada, mut en_la_lista) = (false, false);
    while !(publicada && en_la_lista) {
        match esperar(&rx, |a| matches!(a, Aviso::HistoriaPublicada { .. } | Aviso::Historias { .. })) {
            Aviso::HistoriaPublicada { error, .. } => {
                assert_eq!(error, None);
                publicada = true;
            }
            _ => en_la_lista |= de("yo").stories.len() == 2,
        }
    }
    let mia = StoryRef { chat_id: "yo".into(), story_id: de("yo").stories[1].id.clone() };
    nucleo.pedir_historia("fake-1", mia.clone());
    let Aviso::Historia { resultado, .. } = esperar(&rx, |a| matches!(a, Aviso::Historia { .. })) else {
        unreachable!()
    };
    let historia = resultado.unwrap();
    assert!(historia.can_see_viewers && historia.caption.text == "De paseo");
    let pagina = |id: &str, desde: &str| {
        nucleo.espectadores("fake-1", StoryRef { chat_id: "yo".into(), story_id: id.into() }, desde.into());
        match esperar(&rx, |a| matches!(a, Aviso::Espectadores { .. })) {
            Aviso::Espectadores { resultado, .. } => resultado.unwrap(),
            _ => unreachable!(),
        }
    };
    let primera = pagina("1", "");
    assert_eq!((primera.total, primera.viewers.len()), (14, 10));
    let segunda = pagina("1", &primera.next_offset);
    assert_eq!((segunda.viewers.len(), segunda.next_offset.as_str()), (4, ""));
    nucleo.eliminar_historia("fake-1", mia);
    assert_eq!(hecho(), Ok(HechoHistoria::Eliminada));
    nucleo.eliminar_historia("fake-1", StoryRef { chat_id: "1".into(), story_id: "1".into() });
    assert!(hecho().is_err(), "los de los demás no se pueden eliminar");
    nucleo.ocultar_historias("fake-1", StoryRef { chat_id: "1".into(), story_id: "1".into() }, true);
    assert_eq!(hecho(), Ok(HechoHistoria::Ocultas(true)));
    let limite = Instant::now() + Duration::from_secs(5);
    while !de("1").hidden || de("yo").stories.len() != 1 {
        assert!(Instant::now() < limite, "no han llegado los cambios");
        std::thread::sleep(Duration::from_millis(20));
    }

    // En pausa no hay estados.
    nucleo.pausar("fake-1");
    // En la cola puede quedar algún aviso de los cambios de antes.
    while !nucleo.historias().is_empty() {
        esperar(&rx, |a| matches!(a, Aviso::Historias { .. }));
    }
    assert!(nucleo.cuentas_con_historias().is_empty());
    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn salir_desde_otro_dispositivo() {
    use zumby_core::almacen::Almacen;
    use zumby_core::protocolo::ChatSummary;
    let datos = carpeta("salir-fuera");
    let clave = Clave::generar().unwrap();
    // De otra sesión quedan dos chats que ya no vienen en la lista: de uno se ha salido.
    let base = datos.join("cuentas/fake-1/zumby.sqlite");
    std::fs::create_dir_all(base.parent().unwrap()).unwrap();
    let viejo = |id: &str| ChatSummary::new(id.to_string(), id.to_string(), ChatKind::Group);
    Almacen::abrir(&base, &clave).unwrap().guardar_chats(&[viejo("de-antes"), viejo("poco-reciente")]).unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    let en_lista = |id: &str| nucleo.chats().unwrap().iter().any(|(_, c)| c.id == id);
    let esperar_a = |que: &dyn Fn() -> bool, porque: &str| {
        let limite = Instant::now() + Duration::from_secs(8);
        while !que() {
            assert!(Instant::now() < limite, "{porque}");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    esperar_a(&|| en_lista("4") && !en_lista("de-antes"), "sigue el grupo del que se salió");
    assert!(en_lista("poco-reciente"), "que no venga en la lista no basta para quitarlo");
    // Con la app abierta: sale de la lista, y lo guardado sigue ahí mientras tanto.
    nucleo.enviar_texto("fake-1", "4", FormattedText::plain("/salir-desde-el-movil"), None);
    esperar_a(&|| !en_lista("4"), "sigue en la lista");
    assert!(nucleo.chat("fake-1", "4").unwrap().is_some_and(|c| c.not_joined));
    drop((nucleo, rx));
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn reenviar_a_varios() {
    let datos = carpeta("reenviar");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    nucleo.ponerse_al_dia("fake-1", "1");
    let limite = Instant::now() + Duration::from_secs(10);
    let de_otro = loop {
        let guardados = nucleo.historial("fake-1", "1", None, 50).unwrap();
        if let Some(g) = guardados.into_iter().rev().find(|g| !g.mensaje.outgoing) {
            break g.mensaje;
        }
        assert!(Instant::now() < limite, "no ha llegado el historial");
        std::thread::sleep(Duration::from_millis(50));
    };
    nucleo.reenviar("fake-1", "1", vec![de_otro.id.clone()], vec!["2".into(), "3".into()]);
    let hecho = esperar(&rx, |a| matches!(a, Aviso::Reenviado { .. }));
    assert!(matches!(&hecho, Aviso::Reenviado { a, error: None, .. } if a.len() == 2), "{hecho:?}");
    for chat in ["2", "3"] {
        let guardados = nucleo.historial("fake-1", chat, None, 5).unwrap();
        let m = &guardados.iter().find(|g| g.mensaje.forwarded).expect("reenviado").mensaje;
        assert!(m.outgoing && m.content == de_otro.content);
        assert_eq!(m.forwarded_from, de_otro.sender_name);
    }
    // Uno que no existe: no llega a nadie y se dice por qué.
    nucleo.reenviar("fake-1", "1", vec!["999999".into()], vec!["2".into()]);
    let fallo = esperar(&rx, |a| matches!(a, Aviso::Reenviado { .. }));
    assert!(matches!(&fallo, Aviso::Reenviado { a, error: Some(_), .. } if a.is_empty()), "{fallo:?}");
    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn buscar_en_publicaciones() {
    let datos = carpeta("publicaciones");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    let turno = std::cell::Cell::new(0);
    let buscar = |texto: &str, desde: &str| {
        turno.set(turno.get() + 1);
        nucleo.buscar_publicaciones("fake-1", texto, desde, turno.get());
        match esperar(&rx, |a| matches!(a, Aviso::Publicaciones { turno: t, .. } if *t == turno.get())) {
            Aviso::Publicaciones { resultado, .. } => resultado.unwrap(),
            _ => unreachable!(),
        }
    };
    let quedan = |r: &zumby_core::protocolo::FoundPosts| r.limits.map(|l| l.remaining);
    // Sin consulta, solo dice cuántas quedan. Con una etiqueta no se gasta ninguna.
    let nada = buscar("", "");
    assert!(nada.posts.is_empty() && !nada.exceeded);
    assert_eq!(quedan(&nada), Some(3));
    let primera = buscar("#de", "");
    assert!(primera.posts.len() == 10 && primera.limits.is_none());
    let segunda = buscar("#de", primera.next_offset.as_deref().unwrap());
    assert!(segunda.posts.iter().all(|p| !primera.posts.contains(p)));
    assert_eq!(quedan(&buscar("", "")), Some(3));
    // Por palabras se gastan; repetir la misma, no.
    for (texto, esperadas) in [("uno", 2), ("dos", 1), ("dos", 1), ("tres", 0)] {
        assert_eq!(quedan(&buscar(texto, "")), Some(esperadas), "{texto}");
    }
    let agotada = buscar("cuatro", "");
    assert!(agotada.exceeded && agotada.posts.is_empty());
    assert!(!buscar("dos", "").exceeded);
    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn comentarios_de_un_canal() {
    let datos = carpeta("comentarios");
    let clave = Clave::generar().unwrap();
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    esperar(&rx, |a| matches!(a, Aviso::Estado { estado: EstadoCuenta::Conectada { .. }, .. }));
    nucleo.ponerse_al_dia("fake-1", "7");
    let limite = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while nucleo.historial("fake-1", "7", None, 30).unwrap().len() < 30 {
        assert!(std::time::Instant::now() < limite, "no ha llegado el historial del canal");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let publicaciones = nucleo.historial("fake-1", "7", None, 30).unwrap();
    let con = publicaciones.iter().find(|m| m.mensaje.comments.is_some_and(|n| n > 2)).unwrap().mensaje.clone();
    let sin = publicaciones.iter().find(|m| m.mensaje.comments.is_none()).unwrap().mensaje.clone();

    nucleo.abrir_comentarios("fake-1", "7", &con.id);
    let Aviso::ComentariosListos { hilo, .. } = esperar(&rx, |a| matches!(a, Aviso::ComentariosListos { .. })) else {
        unreachable!()
    };
    let chat = nucleo.chat("fake-1", &hilo).unwrap().unwrap();
    assert!(chat.comments && chat.not_joined && chat.muted);
    assert!(nucleo.chats().unwrap().iter().all(|(_, c)| c.id != hilo), "no sale en la lista");
    nucleo.ponerse_al_dia("fake-1", &hilo);
    esperar(&rx, |a| matches!(a, Aviso::AlDia { chat, .. } if *chat == hilo));
    // La publicación y sus comentarios, y lo que se escribe va con ellos.
    let todos = nucleo.historial("fake-1", &hilo, None, 50).unwrap();
    assert_eq!(todos.len() as u32, con.comments.unwrap() + 1);
    assert_eq!(todos[0].mensaje.content, con.content);
    nucleo.enviar_texto("fake-1", &hilo, FormattedText::plain("¡Enhorabuena!"), None);
    esperar(&rx, |a| matches!(a, Aviso::Mensaje { mensaje, .. } if mensaje.outgoing && mensaje.chat_id == hilo));
    assert_eq!(nucleo.historial("fake-1", "7", None, 50).unwrap().len(), publicaciones.len(), "en el canal, no");

    nucleo.abrir_comentarios("fake-1", "7", &sin.id);
    let fallo = esperar(&rx, |a| matches!(a, Aviso::Fallo { .. }));
    assert!(matches!(fallo, Aviso::Fallo { error, .. } if error.contains("no admite comentarios")));

    // Se olvidan al volver a arrancar.
    drop(nucleo);
    let nucleo = Nucleo::arrancar(&datos, &clave, vec![cuenta(&[])], |_| {}).unwrap();
    assert!(nucleo.chat("fake-1", &hilo).unwrap().is_none());
    drop(nucleo);
    let _ = std::fs::remove_dir_all(datos);
}

#[test]
fn mensaje_personal_y_en_linea() {
    let datos = carpeta("perfil");
    let (tx, rx) = mpsc::channel();
    let nucleo = Nucleo::arrancar(&datos, &Clave::generar().unwrap(), vec![cuenta(&[])], move |a| {
        let _ = tx.send(a);
    })
    .unwrap();
    nucleo.poner_en_linea(true);
    esperar(&rx, |a| matches!(a, Aviso::Chats { .. }));
    nucleo.poner_mensaje_personal("De viaje");
    esperar(&rx, |a| matches!(a, Aviso::Perfil { perfil, .. } if perfil.about.as_deref() == Some("De viaje")));
    nucleo.poner_mensaje_personal(&"a".repeat(71));
    let largo = |a: &Aviso| matches!(a, Aviso::MensajePersonal { error: Some(e), .. } if e.contains("70 letras"));
    esperar(&rx, largo);
    drop(nucleo);
    let _ = std::fs::remove_dir_all(&datos);
}
