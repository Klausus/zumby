//! El supervisor con el módulo de pruebas: conectar, reiniciar tras caídas, pausar y reanudar.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::timeout;
use zumby_core::modulo::ModuloError;
use zumby_core::protocolo::methods;
use zumby_core::supervisor::{ConfigCuenta, Cuenta, EstadoCuenta, Evento, EventoCuenta, Politica};

fn config(args: &[&str]) -> ConfigCuenta {
    ConfigCuenta {
        id: "fake-1".into(),
        binario: PathBuf::from(env!("CARGO_BIN_EXE_zumby-mod-fake")),
        args: args.iter().map(|a| a.to_string()).collect(),
        carpeta_datos: std::env::temp_dir(),
        clave: None,
        pausada: false,
    }
}

/// Pausar a mano: el módulo se para (sin proceso) y no vuelve hasta reanudar.
#[tokio::test]
async fn pausar_y_reanudar_a_mano() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cuenta = Cuenta::lanzar(config(&[]), rapida(), tx);
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
    assert!(cuenta.pid().is_some());

    cuenta.pausar();
    assert_eq!(estado(&mut rx).await, EstadoCuenta::EnPausa);
    assert_eq!(cuenta.pid(), None);
    let error = cuenta.llamar(methods::LIST_CHATS, Value::Null).await.unwrap_err();
    assert!(matches!(error, ModuloError::NoConectada));

    cuenta.reanudar();
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
    cuenta.parar().await;
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Parada);
}

/// Una cuenta guardada en pausa no arranca su módulo hasta reanudar.
#[tokio::test]
async fn empieza_en_pausa() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cuenta = Cuenta::lanzar(ConfigCuenta { pausada: true, ..config(&[]) }, rapida(), tx);
    assert_eq!(estado(&mut rx).await, EstadoCuenta::EnPausa);
    assert_eq!(cuenta.pid(), None);
    cuenta.reanudar();
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
    cuenta.parar().await;
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Parada);
}

/// Política rápida para los tests: 50 ms, 100 ms… y pausa tras 2 reintentos.
fn rapida() -> Politica {
    Politica {
        espera_inicial: Duration::from_millis(50),
        espera_maxima: Duration::from_millis(200),
        max_reintentos: 2,
        estable_tras: Duration::from_secs(60),
    }
}

/// Siguiente cambio de estado (salta los eventos del módulo).
async fn estado(rx: &mut mpsc::UnboundedReceiver<Evento>) -> EstadoCuenta {
    loop {
        let evento = timeout(Duration::from_secs(10), rx.recv()).await.expect("sin eventos").expect("canal cerrado");
        assert_eq!(evento.cuenta, "fake-1");
        if let EventoCuenta::Estado(e) = evento.evento {
            return e;
        }
    }
}

#[tokio::test]
async fn conecta_llama_y_para() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cuenta = Cuenta::lanzar(config(&[]), rapida(), tx);
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { modulo, .. } if modulo == "fake"));

    let chats = cuenta.llamar(methods::LIST_CHATS, Value::Null).await.unwrap();
    assert_eq!(chats.as_array().unwrap().len(), 8);

    // Los eventos del módulo llegan por el mismo canal.
    cuenta.llamar(methods::LOGIN, Value::Null).await.unwrap();
    let evento = timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
    assert!(matches!(evento.evento, EventoCuenta::Modulo(n) if n.method == "logged_in"));

    cuenta.parar().await;
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Parada);
}

#[tokio::test]
async fn reinicia_con_espera_y_pausa_tras_demasiados_fallos() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cuenta = Cuenta::lanzar(config(&["--caer-tras", "100"]), rapida(), tx);

    // Dos caídas: se reinicia con 50 ms y luego 100 ms de espera.
    for (intento, ms) in [(1, 50), (2, 100)] {
        assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
        assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
        assert_eq!(estado(&mut rx).await, EstadoCuenta::Reiniciando { intento, espera: Duration::from_millis(ms) });
    }
    // La tercera caída supera el máximo: pausada, y no se reintenta.
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Pausada { .. }));
    assert!(timeout(Duration::from_millis(400), rx.recv()).await.is_err(), "pausada no debe reintentar");
    assert!(matches!(cuenta.llamar(methods::LIST_CHATS, Value::Null).await, Err(ModuloError::NoConectada)));

    // Al reanudar vuelve a arrancar.
    cuenta.reanudar();
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Conectada { .. }));
    cuenta.parar().await;
}

#[tokio::test]
async fn version_incompatible_pausa_sin_reintentar() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let cuenta = Cuenta::lanzar(config(&["--version-protocolo", "99"]), rapida(), tx);
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    let pausada = estado(&mut rx).await;
    assert!(matches!(&pausada, EstadoCuenta::Pausada { motivo } if motivo.contains("versión")), "{pausada:?}");
    cuenta.parar().await;
}

#[tokio::test]
async fn binario_que_no_existe_reintenta_y_pausa() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut mala = config(&[]);
    mala.binario = PathBuf::from("/no/existe/zumby-mod-nada");
    let cuenta = Cuenta::lanzar(mala, rapida(), tx);
    for _ in 0..2 {
        assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
        assert!(matches!(estado(&mut rx).await, EstadoCuenta::Reiniciando { .. }));
    }
    assert_eq!(estado(&mut rx).await, EstadoCuenta::Arrancando);
    assert!(matches!(estado(&mut rx).await, EstadoCuenta::Pausada { .. }));
    cuenta.parar().await;
}
