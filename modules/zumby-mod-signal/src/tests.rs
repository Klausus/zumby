//! El módulo entero menos la red: una cuenta inventada en una base temporal.

use chrono::DateTime;
use presage::libsignal_service::content::Metadata;
use presage::libsignal_service::prelude::phonenumber;
use presage::libsignal_service::protocol::DeviceId;
use presage::manager::RegistrationData;
use presage::model::contacts::Contact;
use presage::model::groups::Group;
use presage::proto::{EditMessage, NullMessage, TypingMessage, typing_message};

use super::*;

const YO: u128 = 1;
const ANA: u128 = 2;
const MARC: u128 = 3;
const GRUPO: GroupMasterKeyBytes = [7; 32];
/// Una fecha cualquiera, en milisegundos.
const T: u64 = 1_700_000_000_000;

fn quien(n: u128) -> ServiceId {
    Aci::from(Uuid::from_u128(n)).into()
}

struct Prueba {
    m: Modulo,
    carpeta: PathBuf,
}

impl Drop for Prueba {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.carpeta);
    }
}

impl Prueba {
    async fn nueva(nombre: &str) -> Self {
        let carpeta = std::env::temp_dir().join(format!("zumby-signal-{nombre}-{}", std::process::id()));
        let m = Modulo::default();
        m.abrir(&carpeta, "clave de prueba").await.unwrap();
        m.cambiar(|d| d.nombre = Some("Yo Mismo".into()));
        let mut almacen = m.almacen().unwrap();
        let telefono = phonenumber::parse(None, "+34600000001").unwrap();
        let registro: RegistrationData = serde_json::from_str(
            &json!({
                "signal_servers": "Staging",
                "device_name": "Zumby",
                "phone_number": telefono,
                "uuid": Uuid::from_u128(YO),
                "pni": Uuid::from_u128(99),
                "password": "",
                "device_id": 2,
                "registration_id": 1,
                "profile_key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            })
            .to_string(),
        )
        .unwrap();
        almacen.save_registration_data(&registro).await.unwrap();
        for (n, nombre) in [(ANA, "Ana"), (MARC, "Marc")] {
            let contacto = Contact {
                uuid: Uuid::from_u128(n),
                phone_number: Some(phonenumber::parse(None, format!("+3460000000{n}")).unwrap()),
                name: nombre.into(),
                verified: Default::default(),
                profile_key: Vec::new(),
                expire_timer: 0,
                expire_timer_version: 1,
                inbox_position: 0,
                avatar: None,
            };
            almacen.save_contact(&contacto).await.unwrap();
        }
        let grupo = Group {
            title: "Grupo de pruebas".into(),
            avatar: String::new(),
            disappearing_messages_timer: None,
            access_control: None,
            revision: 0,
            members: Vec::new(),
            pending_members: Vec::new(),
            requesting_members: Vec::new(),
            invite_link_password: Vec::new(),
            description: None,
        };
        almacen.save_group(GRUPO, grupo).await.unwrap();
        *m.cuenta.borrow_mut() = Some(Manager::load_registered(almacen).await.unwrap());
        Self { m, carpeta }
    }

    /// Como presage: primero lo guarda y después lo entrega.
    async fn llega(&self, hilo: &Thread, c: Content) {
        self.m.almacen().unwrap().save_message(hilo, c.clone()).await.unwrap();
        self.entrega(c).await;
    }

    async fn entrega(&self, c: Content) {
        self.m.tratar(Received::Content(Box::new(c))).await.unwrap();
    }

    /// Los eventos desde la última vez: su nombre y sus datos.
    fn eventos(&self) -> Vec<(String, Value)> {
        let escrito = self.m.salida.escrito.take();
        escrito
            .into_iter()
            .filter_map(|e| match e {
                Message::Notification(n) => Some((n.method, n.params)),
                _ => None,
            })
            .collect()
    }

    async fn historial(&self, chat: &str, antes: Option<u64>, limite: usize) -> Vec<ChatMessage> {
        let hilo = self.m.hilo(chat).await.unwrap();
        self.m.mensajes(&hilo, antes, limite, None).await.unwrap()
    }
}

fn sobre(autor: u128, destino: u128, ts: u64, body: impl Into<ContentBody>) -> Content {
    let fecha = DateTime::from_timestamp_millis(ts as i64).unwrap();
    Content {
        metadata: Metadata {
            sender: quien(autor),
            destination: quien(destino),
            sender_device: DeviceId::new(1).unwrap(),
            pni_verified: None,
            client_timestamp: fecha,
            server_timestamp: fecha,
            needs_receipt: false,
            unidentified_sender: false,
            was_plaintext: false,
            server_guid: None,
        },
        body: body.into(),
    }
}

fn texto(ts: u64, t: &str) -> DataMessage {
    DataMessage { body: Some(t.into()), timestamp: Some(ts), ..Default::default() }
}

fn en_grupo(ts: u64, t: &str) -> DataMessage {
    let grupo = presage::proto::GroupContextV2 { master_key: Some(GRUPO.to_vec()), ..Default::default() };
    DataMessage { group_v2: Some(grupo), ..texto(ts, t) }
}

/// Lo que manda el móvil al enviar algo a alguien.
fn desde_el_movil(destino: u128, ts: u64, d: DataMessage) -> Content {
    let enviado = sync_message::Sent {
        destination_service_id: Some(quien(destino).service_id_string()),
        timestamp: Some(ts),
        message: Some(d),
        ..Default::default()
    };
    sincronizado(ts, SyncMessage { content: Some(sync_message::Content::Sent(enviado)), ..Default::default() })
}

fn sincronizado(ts: u64, s: SyncMessage) -> Content {
    sobre(YO, YO, ts, s)
}

fn dice(m: &ChatMessage) -> &str {
    match &m.content {
        MessageContent::Text { text, .. } => &text.text,
        MessageContent::Unsupported { description } => description,
        _ => "",
    }
}

#[tokio::test]
async fn lista_de_chats_e_historial() {
    let p = Prueba::nueva("lista").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    for i in 0..5 {
        p.llega(&ana, sobre(ANA, YO, T + i * 1000, texto(T + i * 1000, &format!("hola {i}")))).await;
    }
    p.llega(&ana, desde_el_movil(ANA, T + 9000, texto(T + 9000, "adiós"))).await;
    p.llega(&Thread::Group(GRUPO), sobre(MARC, YO, T + 20_000, en_grupo(T + 20_000, "📳"))).await;

    let chats = p.m.chats().await.unwrap();
    let visto: Vec<_> = chats.iter().map(|c| (c.title.as_str(), c.unread)).collect();
    assert_eq!(visto[..2], [("Grupo de pruebas", 1), ("Ana", 5)]);
    assert!(visto.contains(&("Marc", 0)) && visto.contains(&("Notas personales", 0)));
    assert_eq!(chats[0].id, id_grupo(GRUPO));
    // La clave del grupo da acceso a él: no sale del módulo.
    assert!(!serde_json::to_string(&chats).unwrap().contains(&hex::encode(GRUPO)));

    let todo = p.historial(&id, None, 50).await;
    assert_eq!(todo.iter().map(dice).collect::<Vec<_>>(), ["hola 0", "hola 1", "hola 2", "hola 3", "hola 4", "adiós"]);
    assert_eq!(todo[0].sender_name.as_deref(), Some("Ana"));
    assert_eq!((todo[5].outgoing, todo[5].status), (true, Some(MessageStatus::Sent)));
    // Por páginas, sin repetir ni saltar ninguno.
    let pagina = p.historial(&id, Some(T + 3000), 2).await;
    assert_eq!(pagina.iter().map(dice).collect::<Vec<_>>(), ["hola 1", "hola 2"]);

    // Cada mensaje sale una vez como evento, y el chat antes que el suyo.
    let eventos = p.eventos();
    assert_eq!(eventos.iter().filter(|e| e.0 == events::MESSAGE).count(), 7);
    assert_eq!(eventos[0].0, events::CHAT_UPDATED);
    // El núcleo suma él el mensaje que viene detrás.
    assert_eq!(eventos[0].1["unread"], 0);
}

#[tokio::test]
async fn editar_y_borrar() {
    let p = Prueba::nueva("editar").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    let edicion = |autor, de: u64, ts: u64, t: &str| {
        let e = EditMessage { target_sent_timestamp: Some(de), data_message: Some(texto(ts, t)) };
        sobre(autor, YO, ts, e)
    };
    p.llega(&ana, sobre(ANA, YO, T, texto(T, "uno"))).await;
    p.eventos();
    p.llega(&ana, edicion(ANA, T, T + 10, "dos")).await;
    // Una edición de la edición también es del mensaje original.
    p.llega(&ana, edicion(ANA, T + 10, T + 20, "tres")).await;
    // Nadie edita lo de otro.
    p.llega(&ana, edicion(MARC, T, T + 30, "trampa")).await;
    let eventos = p.eventos();
    assert_eq!(eventos.len(), 2);
    assert!(eventos.iter().all(|e| e.0 == events::MESSAGE_EDITED && e.1["message_id"] == json!(T.to_string())));
    let h = p.historial(&id, None, 50).await;
    assert_eq!((h.len(), dice(&h[0]), h[0].edit_date.is_some()), (1, "tres", true));

    // Borrado para todos: presage deja un hueco en su sitio.
    let borrado = data_message::Delete { target_sent_timestamp: Some(T) };
    let borra = DataMessage { delete: Some(borrado), ..Default::default() };
    p.m.almacen().unwrap().save_message(&ana, sobre(ANA, YO, T, NullMessage::default())).await.unwrap();
    p.entrega(sobre(ANA, YO, T + 40, borra)).await;
    let eventos = p.eventos();
    assert_eq!(eventos[0].0, events::MESSAGE_DELETED);
    assert!(eventos[0].1.get("gone").is_none());
    assert!(p.historial(&id, None, 50).await.is_empty());
}

#[tokio::test]
async fn leidos_y_confirmaciones() {
    let p = Prueba::nueva("leidos").await;
    let ana = Thread::Contact(quien(ANA));
    p.llega(&ana, sobre(ANA, YO, T, texto(T, "uno"))).await;
    p.llega(&ana, sobre(ANA, YO, T + 5, texto(T + 5, "dos"))).await;
    p.llega(&ana, desde_el_movil(ANA, T + 10, texto(T + 10, "vale"))).await;
    assert_eq!(p.m.sin_leer(&ana).await.unwrap().len(), 2);
    p.eventos();

    // Leído el primero en el móvil.
    let read = sync_message::Read {
        sender_aci: Some(quien(ANA).service_id_string()),
        timestamp: Some(T),
        ..Default::default()
    };
    p.entrega(sincronizado(T + 20, SyncMessage { read: vec![read], ..Default::default() })).await;
    let eventos = p.eventos();
    assert_eq!((eventos[0].0.as_str(), &eventos[0].1["unread"]), (events::CHAT_UPDATED, &json!(1)));

    // Ana lee lo mío; quien no pinta nada en el chat no confirma nada.
    let leido = ReceiptMessage { r#type: Some(receipt_message::Type::Read as i32), timestamp: vec![T + 10] };
    p.llega(&ana, sobre(ANA, YO, T + 30, leido)).await;
    let eventos = p.eventos();
    assert_eq!((eventos[0].0.as_str(), &eventos[0].1["status"]), (events::RECEIPT, &json!("read")));
    let h = p.historial(&id_chat(&ana), None, 50).await;
    assert_eq!(h.last().unwrap().status, Some(MessageStatus::Read));

    // Escribiendo, en el grupo.
    let grupo = hex::decode(id_grupo(GRUPO)).unwrap();
    let t = TypingMessage {
        timestamp: Some(T),
        action: Some(typing_message::Action::Started as i32),
        group_id: Some(grupo),
    };
    p.entrega(sobre(MARC, YO, T + 40, t)).await;
    let eventos = p.eventos();
    assert_eq!((&eventos[0].1["chat_id"], &eventos[0].1["sender_name"]), (&json!(id_grupo(GRUPO)), &json!("Marc")));
}

#[tokio::test]
async fn los_temporales_desaparecen() {
    let p = Prueba::nueva("temporales").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    let temporal = DataMessage { expire_timer: Some(60), ..texto(T, "secreto") };
    p.llega(&ana, sobre(ANA, YO, T, temporal)).await;
    // Sin leer todavía no cuenta.
    assert!(p.m.datos(|d| d.caducan.is_empty()));
    let read = sync_message::Read {
        sender_aci: Some(quien(ANA).service_id_string()),
        timestamp: Some(T),
        ..Default::default()
    };
    p.entrega(sincronizado(T + 20, SyncMessage { read: vec![read], ..Default::default() })).await;
    assert_eq!(p.m.datos(|d| d.caducan.len()), 1);
    // Leerlo otra vez no alarga la cuenta.
    p.m.contar(&id, [(T, 60)], u64::MAX / 2);
    assert!(p.m.datos(|d| d.caducan.len() == 1 && d.caducan[0].cuando < u64::MAX / 2));
    p.eventos();
    p.m.olvidar(&id, &[T]).await;
    let eventos = p.eventos();
    assert_eq!((eventos[0].0.as_str(), &eventos[0].1["gone"]), (events::MESSAGE_DELETED, &json!(true)));
    assert!(p.historial(&id, None, 50).await.is_empty());
}
