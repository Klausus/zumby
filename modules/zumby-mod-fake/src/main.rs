//! Módulo de pruebas: habla el protocolo de Zumby con datos falsos.
//!
//! Sirve para desarrollar la interfaz y el supervisor sin arriesgar cuentas reales (CLAUDE.md §3).
//! Termina cuando se cierra su stdin (es decir, cuando el core se cierra o lo suelta).
//!
//! Opciones para probar el supervisor:
//!   --caer-tras MS        termina con error a los MS milisegundos (simula una caída)
//!   --version-protocolo N responde al saludo con otra versión del protocolo

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};
use zumby_protocol::{
    self as proto, Capabilities, ChatKind, ChatSummary, HelloParams, HelloResult, Message, Notification,
    PROTOCOL_VERSION, Response, RpcError, events, methods,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opcion = |nombre: &str| -> Option<u64> {
        let i = args.iter().position(|a| a == nombre)?;
        args.get(i + 1)?.parse().ok()
    };
    if let Some(ms) = opcion("--caer-tras") {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            eprintln!("[mod-fake] caída simulada");
            std::process::exit(1);
        });
    }
    let version = opcion("--version-protocolo").map_or(PROTOCOL_VERSION, |v| v as u32);

    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();

    for linea in stdin.lock().lines() {
        let Ok(linea) = linea else { break };
        let peticion = match proto::decode(&linea) {
            Ok(Message::Request(peticion)) => peticion,
            Ok(_) => continue,
            Err(e) => {
                eprintln!("[mod-fake] línea no válida: {e}");
                continue;
            }
        };

        let respuesta = match atender(&peticion.method, peticion.params, version) {
            Ok(resultado) => Response::ok(peticion.id, resultado),
            Err(error) => Response::err(peticion.id, error),
        };
        escribir(&mut stdout, &Message::Response(respuesta));

        if peticion.method == methods::LOGIN {
            let evento = Notification::new(events::LOGGED_IN, json!({ "display_name": "Joan (pruebas)" }));
            escribir(&mut stdout, &Message::Notification(evento));
        }
    }
}

fn atender(metodo: &str, params: Value, version: u32) -> Result<Value, RpcError> {
    match metodo {
        methods::HELLO => {
            let hola: HelloParams =
                serde_json::from_value(params).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))?;
            eprintln!("[mod-fake] hola, cuenta {} (protocolo v{})", hola.account_id, hola.protocol_version);
            Ok(json!(HelloResult {
                protocol_version: version,
                module: "fake".into(),
                module_version: env!("CARGO_PKG_VERSION").into(),
                capabilities: capacidades(),
            }))
        }
        methods::GET_CAPABILITIES => Ok(json!(capacidades())),
        methods::LOGIN | methods::LOGOUT => Ok(Value::Null),
        methods::LIST_CHATS => Ok(json!(chats())),
        otro => Err(RpcError::method_not_found(otro)),
    }
}

fn capacidades() -> Capabilities {
    Capabilities {
        qr_login: true,
        reactions: true,
        edit: true,
        delete: true,
        presence: true,
        typing: true,
        receipts: true,
        ..Capabilities::default()
    }
}

/// Los mismos chats que salen en los mockups (`docs/mockup/Main.dc.html`).
fn chats() -> Vec<ChatSummary> {
    let chat = |id: &str, titulo: &str, tipo, no_leidos, ultimo: &str| ChatSummary {
        id: id.into(),
        title: titulo.into(),
        kind: tipo,
        unread: no_leidos,
        last_message: Some(ultimo.into()),
        last_activity: None,
    };
    vec![
        chat("1", "Ana García", ChatKind::Direct, 2, "¿Café mañana?"),
        chat("2", "Marc Puig", ChatKind::Direct, 0, "Escuchando: Daft Punk"),
        chat("3", "Mamá", ChatKind::Direct, 0, "sin estado disponible"),
        chat("4", "Familia", ChatKind::Group, 12, "Tía Rosa: ¿quién trae el postre?"),
        chat("5", "Equipo Backend", ChatKind::Group, 3, "Laura: deploy en PREPRO OK"),
        chat("6", "Despliegues", ChatKind::Bot, 0, "Desplegando v2.14.0 en PREPRO… 60 %"),
        chat("7", "Noticias Tech", ChatKind::Channel, 0, "Consejo del día: activa la verificación…"),
    ]
}

fn escribir(stdout: &mut impl Write, mensaje: &Message) {
    let linea = proto::encode(mensaje).expect("los mensajes propios siempre se serializan");
    // Si el core ha cerrado la tubería no hay nada más que hacer.
    if stdout.write_all(linea.as_bytes()).and_then(|()| stdout.flush()).is_err() {
        std::process::exit(0);
    }
}
