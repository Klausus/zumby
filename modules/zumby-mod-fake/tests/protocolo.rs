//! Prueba de punta a punta: el core arranca el módulo de pruebas y habla con él.

use std::path::Path;

use serde_json::Value;
use zumby_core::modulo::{Modulo, ModuloError};
use zumby_core::protocolo::{ChatSummary, PROTOCOL_VERSION, events, methods};

fn binario() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_zumby-mod-fake"))
}

#[tokio::test]
async fn saludo_lista_de_chats_y_eventos() {
    let (modulo, mut eventos) = Modulo::arrancar(binario(), &[], "fake-1").unwrap();

    let hola = modulo.saludar("fake-1", &std::env::temp_dir(), None).await.unwrap();
    assert_eq!(hola.module, "fake");
    assert_eq!(hola.protocol_version, PROTOCOL_VERSION);
    assert!(hola.capabilities.qr_login);

    let chats: Vec<ChatSummary> =
        serde_json::from_value(modulo.llamar(methods::LIST_CHATS, Value::Null).await.unwrap()).unwrap();
    assert!(chats.iter().any(|c| c.title == "Ana García" && c.unread == 2));

    modulo.llamar(methods::LOGIN, Value::Null).await.unwrap();
    let evento = eventos.recv().await.unwrap();
    assert_eq!(evento.method, events::LOGGED_IN);

    modulo.parar().await.unwrap();
}

#[tokio::test]
async fn metodo_desconocido_devuelve_error() {
    let (modulo, _eventos) = Modulo::arrancar(binario(), &[], "fake-1").unwrap();
    let error = modulo.llamar("no_existe", Value::Null).await.unwrap_err();
    assert!(matches!(error, ModuloError::Rpc(e) if e.code == -32601));
}
