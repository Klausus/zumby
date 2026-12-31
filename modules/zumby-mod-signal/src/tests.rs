//! El módulo entero menos la red: una cuenta inventada en una base temporal.

use chrono::DateTime;
use presage::libsignal_service::content::Metadata;
use presage::libsignal_service::prelude::phonenumber;
use presage::libsignal_service::protocol::DeviceId;
use presage::manager::RegistrationData;
use presage::model::contacts::Contact;
use presage::model::groups::Group;
use presage::proto::{EditMessage, TypingMessage, typing_message};

use libsignal_message_backup::proto::backup as pb;
use protobuf::{Message as _, MessageField};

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
        // Sin cerrar la base, el proceso de los tests se cae a veces al terminar. Para cerrarla, el
        // hilo del test no puede ser el único (`multi_thread`): aquí está parado.
        if let Some(almacen) = self.m.almacen.borrow().clone() {
            let cerrar = std::thread::spawn(move || {
                let r = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                r.block_on(async { tokio::time::timeout(Duration::from_secs(3), almacen.close()).await }).is_ok()
            });
            assert!(cerrar.join().unwrap_or(false) || std::thread::panicking(), "la base no se ha cerrado");
        }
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
                inbox_position: 1,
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
        MessageContent::Photo { .. } => "(foto)",
        _ => "",
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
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
    assert!(
        eventos
            .iter()
            .all(|e| e.0 == events::MESSAGE_EDITED && e.1["message_id"] == json!(convertir::id_mensaje(T, 0)))
    );
    let h = p.historial(&id, None, 50).await;
    assert_eq!((h.len(), dice(&h[0]), h[0].edit_date.is_some()), (1, "tres", true));

    // Nadie borra lo de otro; un borrado puede apuntar a una edición.
    p.llega(&ana, sobre(MARC, YO, T + 35, borra(T))).await;
    assert!(p.eventos().is_empty());
    p.llega(&ana, sobre(ANA, YO, T + 40, borra(T + 20))).await;
    let eventos = p.eventos();
    assert_eq!((eventos.len(), eventos[0].0.as_str()), (1, events::MESSAGE_DELETED));
    assert_eq!(eventos[0].1["message_ids"], json!([convertir::id_mensaje(T, 0)]));
    assert!(eventos[0].1.get("gone").is_none());
    assert!(p.historial(&id, None, 50).await.is_empty());
    // No queda nada de lo que decía.
    let quedan = p.m.almacen().unwrap().messages(&ana, ..).await.unwrap().flatten();
    assert!(
        quedan
            .filter_map(|c| convertir::escrito(&c, &p.m.yo().unwrap()).map(|e| e.datos.body.clone()))
            .all(|b| b.is_none_or(|b| b == "trampa"))
    );
}

fn borra(ts: u64) -> DataMessage {
    DataMessage { delete: Some(data_message::Delete { target_sent_timestamp: Some(ts) }), ..Default::default() }
}

fn reaccion(a: u128, de: u64, emoji: &str, remove: bool) -> DataMessage {
    let reaccion = data_message::Reaction {
        emoji: Some(emoji.into()),
        remove: Some(remove),
        target_author_aci: Some(quien(a).service_id_string()),
        target_sent_timestamp: Some(de),
        ..Default::default()
    };
    DataMessage { reaction: Some(reaccion), ..Default::default() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn reacciones() {
    let p = Prueba::nueva("reacciones").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    let vistas = |m: &ChatMessage| -> Vec<(String, u32, bool)> {
        m.reactions.iter().map(|r| (r.emoji.clone(), r.count, r.chosen)).collect()
    };
    p.llega(&ana, sobre(ANA, YO, T, texto(T, "uno"))).await;
    let e = EditMessage { target_sent_timestamp: Some(T), data_message: Some(texto(T + 10, "dos")) };
    p.llega(&ana, sobre(ANA, YO, T + 10, e)).await;
    p.eventos();
    // A la edición o al original, da igual.
    p.llega(&ana, sobre(ANA, YO, T + 20, reaccion(ANA, T, "👍", false))).await;
    p.llega(&ana, desde_el_movil(ANA, T + 30, reaccion(ANA, T + 10, "👍", false))).await;
    let eventos = p.eventos();
    assert_eq!(eventos.len(), 2);
    assert_eq!(
        (eventos[1].0.as_str(), &eventos[1].1["message_id"]),
        (events::MESSAGE_REACTIONS, &json!(convertir::id_mensaje(T, 0)))
    );
    assert_eq!(eventos[1].1["reactions"][0]["count"], 2);
    // Ana la cambia.
    p.llega(&ana, sobre(ANA, YO, T + 40, reaccion(ANA, T + 10, "😂", false))).await;
    let h = p.historial(&id, None, 50).await;
    assert_eq!((h.len(), dice(&h[0])), (1, "dos"));
    assert_eq!(vistas(&h[0]), [("👍".to_string(), 1, true), ("😂".to_string(), 1, false)]);
    // Y la quita; una antigua que llega tarde no la devuelve.
    p.llega(&ana, sobre(ANA, YO, T + 60, reaccion(ANA, T + 10, "😂", true))).await;
    p.llega(&ana, sobre(ANA, YO, T + 50, reaccion(ANA, T + 10, "😮", false))).await;
    // En una página anterior también cuentan, aunque hayan llegado después.
    p.llega(&ana, sobre(ANA, YO, T + 70, texto(T + 70, "tres"))).await;
    let h = p.historial(&id, Some(T + 70), 50).await;
    assert_eq!((h.len(), vistas(&h[0])), (1, vec![("👍".to_string(), 1, true)]));
    // A un mensaje que no está o de otro autor, nada.
    p.eventos();
    p.llega(&ana, sobre(ANA, YO, T + 80, reaccion(MARC, T, "👍", false))).await;
    assert!(p.eventos().is_empty());
    assert_eq!(p.m.sin_leer(&ana).await.unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn que_se_puede_hacer() {
    let p = Prueba::nueva("acciones").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    let ahora = ahora_ms() - 60_000;
    let hacer = |ts: u64| p.m.acciones(&id, convertir::id_mensaje(ts, 0).leak());
    p.llega(&ana, desde_el_movil(ANA, T, texto(T, "antiguo"))).await;
    p.llega(&ana, desde_el_movil(ANA, ahora, texto(ahora, "mío"))).await;
    p.llega(&ana, sobre(ANA, YO, ahora + 1, texto(ahora + 1, "suyo"))).await;
    let foto = DataMessage { attachments: vec![adjunto("image/jpeg"), adjunto("image/jpeg")], ..texto(ahora + 2, "") };
    p.llega(&ana, desde_el_movil(ANA, ahora + 2, foto)).await;
    let ver = |a: MessageActions| (a.can_edit, a.can_delete_for_me, a.can_delete_for_all, a.can_forward);
    assert_eq!(ver(hacer(T).await.unwrap()), (false, true, false, true));
    assert_eq!(ver(hacer(ahora).await.unwrap()), (true, true, true, true));
    assert_eq!(ver(hacer(ahora + 1).await.unwrap()), (false, true, false, true));
    assert_eq!(ver(hacer(ahora + 2).await.unwrap()), (true, true, true, true));
    let segunda = p.m.acciones(&id, &convertir::id_mensaje(ahora + 2, 1)).await.unwrap();
    assert_eq!(ver(segunda), (false, true, true, true));
    assert_eq!(hacer(ahora + 9).await.unwrap(), MessageActions::default());
    // Lo que no se puede no llega a enviarse.
    let edita = zumby_protocol::EditParams {
        chat_id: id.clone(),
        message_id: convertir::id_mensaje(T, 0),
        text: zumby_protocol::FormattedText::plain("no"),
    };
    assert!(p.m.editar(edita).await.unwrap_err().message.contains("editar"));
    let suyo = zumby_protocol::DeleteParams {
        chat_id: id.clone(),
        message_ids: vec![convertir::id_mensaje(ahora + 1, 0)],
        for_all: true,
    };
    assert!(p.m.borrar(suyo).await.unwrap_err().message.contains("para todos"));
    assert_eq!(p.historial(&id, None, 50).await.len(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn borrado_en_el_movil_o_por_un_administrador() {
    let p = Prueba::nueva("administrador").await;
    let ana = Thread::Contact(quien(ANA));
    p.llega(&ana, sobre(ANA, YO, T, texto(T, "uno"))).await;
    let e = EditMessage { target_sent_timestamp: Some(T), data_message: Some(texto(T + 10, "dos")) };
    p.llega(&ana, sobre(ANA, YO, T + 10, e)).await;
    // Quitado solo para mí en el móvil, que nombra la edición.
    let grupo = sync_message::delete_for_me::MessageDeletes {
        conversation: Some(ConversationIdentifier { identifier: Some(conversacion(&ana)) }),
        messages: vec![AddressableMessage {
            author: Some(addressable_message::Author::AuthorServiceIdBinary(quien(ANA).service_id_binary())),
            sent_timestamp: Some(T + 10),
        }],
    };
    let borrado = sync_message::DeleteForMe { message_deletes: vec![grupo], ..Default::default() };
    let content = Some(sync_message::Content::DeleteForMe(borrado));
    p.eventos();
    p.entrega(sincronizado(T + 20, SyncMessage { content, ..Default::default() })).await;
    let eventos = p.eventos();
    assert_eq!((eventos[0].0.as_str(), &eventos[0].1["gone"]), (events::MESSAGE_DELETED, &json!(true)));
    assert!(p.historial(&id_chat(&ana), None, 50).await.is_empty());

    // En un grupo, solo quien lo administra borra lo de otros.
    let almacen = p.m.almacen().unwrap();
    let mut g = almacen.group(GRUPO).await.unwrap().unwrap();
    use presage::libsignal_service::groups_v2::Role;
    for (n, role) in [(ANA, Role::Default), (MARC, Role::Administrator)] {
        g.members.push(presage::model::groups::Member {
            aci: Uuid::from_u128(n).into(),
            role,
            profile_key: ProfileKey::create([0; 32]),
            joined_at_revision: 0,
            label: None,
            label_emoji: None,
        });
    }
    almacen.save_group(GRUPO, g).await.unwrap();
    let hilo = Thread::Group(GRUPO);
    p.llega(&hilo, desde_el_grupo(YO, T)).await;
    p.eventos();
    let admin = |ts| {
        let b = data_message::AdminDelete {
            target_author_aci_binary: Some(Uuid::from_u128(YO).as_bytes().to_vec()),
            target_sent_timestamp: Some(T),
        };
        DataMessage { admin_delete: Some(b), body: None, ..en_grupo(ts, "") }
    };
    p.llega(&hilo, sobre(ANA, YO, T + 1, admin(T + 1))).await;
    assert!(p.eventos().iter().all(|e| e.0 != events::MESSAGE_DELETED));
    p.llega(&hilo, sobre(MARC, YO, T + 2, admin(T + 2))).await;
    assert_eq!(p.eventos()[0].0, events::MESSAGE_DELETED);
    assert!(p.historial(&id_grupo(GRUPO), None, 50).await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn estados() {
    use presage::proto::{StoryMessage, TextAttachment, story_message, text_attachment};
    use presage::store::StoriesStore;
    let p = Prueba::nueva("estados").await;
    let de = zumby_protocol::StoryRef { chat_id: String::new(), story_id: String::new() };
    let de = |s: &Value| zumby_protocol::StoryRef { story_id: s["id"].as_str().unwrap().into(), ..de.clone() };
    let ahora = ahora_ms();
    let guardar = async |autor: u128, ts: u64, message: StoryMessage| {
        let sender = Uuid::from_u128(autor).into();
        let s = presage::model::stories::Story { sender, timestamp: ts, message: message.clone(), viewed: false };
        p.m.almacen().unwrap().save_story(&s).await.unwrap();
        p.entrega(sobre(autor, YO, ts, message)).await;
    };
    let texto_en_color = TextAttachment {
        text: Some("¡Vacaciones!".into()),
        background: Some(text_attachment::Background::Color(0xFF12_3456)),
        ..Default::default()
    };
    let texto_en_color = StoryMessage {
        attachment: Some(story_message::Attachment::TextAttachment(texto_en_color)),
        allows_replies: Some(true),
        ..Default::default()
    };
    guardar(ANA, ahora - 5000, texto_en_color).await;
    let eventos = p.eventos();
    assert_eq!((eventos.len(), eventos[0].0.as_str()), (1, events::STORIES));
    assert_eq!((&eventos[0].1["title"], &eventos[0].1["stories"][0]["seen"]), (&json!("Ana"), &json!(false)));
    let s = p.m.estado_entero(de(&eventos[0].1["stories"][0])).await.unwrap();
    let fondo = zumby_protocol::StoryContent::Text { text: "¡Vacaciones!".into(), background: Some(0x12_3456) };
    assert_eq!((s.content, s.can_reply, s.reactions.is_empty(), s.chosen_reaction), (fondo, true, false, None));

    // Los de un grupo, juntos, y sin contestar.
    let foto = AttachmentPointer { caption: Some("la cena".into()), ..adjunto("image/jpeg") };
    let grupo = presage::proto::GroupContextV2 { master_key: Some(GRUPO.to_vec()), ..Default::default() };
    let en_el_grupo = StoryMessage {
        attachment: Some(story_message::Attachment::FileAttachment(foto)),
        group: Some(grupo),
        allows_replies: Some(true),
        ..Default::default()
    };
    guardar(ANA, ahora - 4000, en_el_grupo.clone()).await;
    guardar(MARC, ahora - 3000, en_el_grupo).await;
    let eventos = p.eventos();
    let ultimo = &eventos[1].1;
    assert_eq!((&ultimo["chat_id"], ultimo["stories"].as_array().unwrap().len()), (&json!(id_grupo(GRUPO)), 2));
    let s = p.m.estado_entero(de(&ultimo["stories"][0])).await.unwrap();
    assert!(matches!(&s.content, zumby_protocol::StoryContent::Photo { file } if file.id.starts_with("estado:")));
    assert_eq!((s.caption.text.as_str(), s.can_reply), ("la cena", false));

    // Los míos llegan del móvil.
    let mio = sync_message::Sent {
        timestamp: Some(ahora),
        story_message: Some(StoryMessage::default()),
        ..Default::default()
    };
    let content = Some(sync_message::Content::Sent(mio));
    p.entrega(sincronizado(ahora, SyncMessage { content, ..Default::default() })).await;
    assert_eq!(p.eventos()[0].1["is_self"], true);

    // Alguien reacciona al mío: sale en su chat, no en un mensaje.
    let contexto = data_message::StoryContext { sent_timestamp: Some(ahora), ..Default::default() };
    let r = DataMessage { story_context: Some(contexto), ..reaccion(YO, ahora, "🔥", false) };
    p.llega(&Thread::Contact(quien(ANA)), sobre(ANA, YO, ahora + 1, r)).await;
    let eventos = p.eventos();
    assert_eq!(eventos.last().unwrap().0, events::MESSAGE);
    assert_eq!(dice(&p.historial(&id_chat(&Thread::Contact(quien(ANA))), None, 5).await[0]), "🔥");

    // Ana elimina el suyo.
    p.m.almacen().unwrap().delete_story(&Uuid::from_u128(ANA).into(), ahora - 5000).await.unwrap();
    p.entrega(sobre(ANA, YO, ahora + 9, borra(ahora - 5000))).await;
    let eventos = p.eventos();
    assert_eq!((eventos.len(), eventos[0].1["stories"].as_array().unwrap().len()), (1, 0));
    assert_eq!(p.m.lista_estados().await.unwrap().len(), 2);
}

/// A quién le llegan los estados, según lo que hay en el móvil.
#[test]
fn quien_ve_los_estados() {
    use historias::publico;
    use presage::manager::StoryRecords;
    use presage::proto::{AccountRecord, ContactRecord, StoryDistributionListRecord};
    let contacto = |n: u128| ContactRecord {
        aci_binary: Uuid::from_u128(n).as_bytes().to_vec(),
        whitelisted: true,
        ..Default::default()
    };
    let lista = |es_exclusion: bool, quienes: &[u128]| StoryDistributionListRecord {
        identifier: vec![0; 16],
        is_block_list: es_exclusion,
        recipient_service_ids: quienes.iter().map(|n| Uuid::from_u128(*n).to_string()).collect(),
        ..Default::default()
    };
    let registros = |lista: StoryDistributionListRecord| StoryRecords {
        account: Some(AccountRecord { has_set_my_stories_privacy: true, ..Default::default() }),
        lists: vec![StoryDistributionListRecord { identifier: vec![9; 16], ..lista.clone() }, lista],
        contacts: vec![
            contacto(YO),
            contacto(ANA),
            // Guardado en la agenda, con el id como texto.
            ContactRecord {
                aci: Uuid::from_u128(MARC).to_string(),
                system_given_name: "Marc".into(),
                ..Default::default()
            },
            ContactRecord { blocked: true, ..contacto(4) },
            ContactRecord { hidden: true, ..contacto(5) },
            ContactRecord { unregistered_at_timestamp: 1, ..contacto(6) },
            // Solo se conoce de un grupo.
            ContactRecord { whitelisted: false, ..contacto(7) },
        ],
    };
    let yo = Uuid::from_u128(YO).into();
    let ven = |r: &StoryRecords| {
        publico(r, &yo).map(|p| (p.para.iter().map(|a| Uuid::from(*a).as_u128()).collect::<Vec<_>>(), p.texto))
    };
    let todos = "Todos tus contactos de Signal (2)";
    assert_eq!(ven(&registros(lista(true, &[]))), Ok((vec![ANA, MARC], todos.into())));
    assert_eq!(ven(&registros(lista(true, &[ANA]))), Ok((vec![MARC], "Tus contactos de Signal, menos 1 (1)".into())));
    // Un bloqueado no lo ve aunque esté elegido.
    assert_eq!(ven(&registros(lista(false, &[ANA, 4]))), Ok((vec![ANA], "Solo 1 persona".into())));
    assert_eq!(ven(&registros(lista(false, &[ANA, 7]))), Ok((vec![ANA, 7], "Solo 2 personas".into())));

    // Ante la duda, a nadie.
    assert!(ven(&registros(lista(false, &[]))).is_err());
    assert!(ven(&StoryRecords { lists: Vec::new(), ..registros(lista(true, &[])) }).is_err());
    assert!(ven(&StoryRecords { account: None, ..registros(lista(true, &[])) }).is_err());
    let rara = StoryDistributionListRecord { recipient_service_ids: vec!["¿?".into()], ..lista(true, &[]) };
    assert!(ven(&registros(rara)).is_err());
    for cuenta in [
        AccountRecord::default(),
        AccountRecord { has_set_my_stories_privacy: true, stories_disabled: true, ..Default::default() },
    ] {
        assert!(ven(&StoryRecords { account: Some(cuenta), ..registros(lista(true, &[])) }).is_err());
    }
}

/// Los míos: a quién le han llegado, quién los ha visto y eliminarlos en el móvil.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn mis_estados() {
    use presage::proto::sync_message::sent::StoryMessageRecipient;
    use presage::proto::{StoryMessage, TextAttachment, story_message};
    let p = Prueba::nueva("mis-estados").await;
    let ts = ahora_ms() - 1000;
    let para = |quienes: &[u128], listas: &[&str]| -> Vec<StoryMessageRecipient> {
        let de = |n: &u128| StoryMessageRecipient {
            destination_service_id: Some(Uuid::from_u128(*n).to_string()),
            distribution_list_ids: listas.iter().map(|l| l.to_string()).collect(),
            ..Default::default()
        };
        quienes.iter().map(de).collect()
    };
    let enviado = async |s: sync_message::Sent| {
        let s = sync_message::Sent { timestamp: Some(ts), ..s };
        let content = Some(sync_message::Content::Sent(s));
        p.entrega(sincronizado(ts, SyncMessage { content, ..Default::default() })).await;
    };
    let mi_historia = Uuid::nil().to_string();
    let texto = TextAttachment { text: Some("hola".into()), ..Default::default() };
    let estado =
        StoryMessage { attachment: Some(story_message::Attachment::TextAttachment(texto)), ..Default::default() };
    enviado(sync_message::Sent {
        story_message: Some(estado),
        story_message_recipients: para(&[ANA, MARC], &[&mi_historia]),
        ..Default::default()
    })
    .await;
    let eventos = p.eventos();
    let id = eventos[0].1["stories"][0]["id"].as_str().unwrap().to_string();
    let entero = async || {
        p.m.estado_entero(zumby_protocol::StoryRef { chat_id: String::new(), story_id: id.clone() }).await.unwrap()
    };
    assert_eq!((entero().await.views, entero().await.can_reply), (Some(0), false));

    // Ana lo ve (dos veces) y reacciona. Quien no lo ha recibido no cuenta.
    let visto = |n| {
        let r = ReceiptMessage { r#type: Some(receipt_message::Type::Viewed as i32), timestamp: vec![ts] };
        sobre(n, YO, ts + 5, r)
    };
    for n in [ANA, ANA, 8] {
        p.entrega(visto(n)).await;
    }
    let contexto = data_message::StoryContext { sent_timestamp: Some(ts), ..Default::default() };
    let r = DataMessage { story_context: Some(contexto), ..reaccion(YO, ts, "🔥", false) };
    p.llega(&Thread::Contact(quien(ANA)), sobre(ANA, YO, ts + 6, r)).await;
    assert_eq!(entero().await.views, Some(1));
    let de = zumby_protocol::StoryViewersParams { story_id: id.clone(), offset: String::new() };
    let vistos = p.m.espectadores(de).await.unwrap();
    assert_eq!((vistos.total, vistos.viewers[0].name.as_str()), (1, "Ana"));
    assert_eq!(vistos.viewers[0].reaction.as_deref(), Some("🔥"));
    p.eventos();

    // En el móvil deja de llegarle a Marc, y después se elimina.
    let quitar = |story_message_recipients| sync_message::Sent {
        is_recipient_update: Some(true),
        story_message_recipients,
        ..Default::default()
    };
    enviado(quitar([para(&[ANA], &[&mi_historia]), para(&[MARC], &[])].concat())).await;
    assert_eq!(p.m.datos(|d| d.publicados[&ts].para.clone()), [Uuid::from_u128(ANA)]);
    enviado(quitar(para(&[ANA], &[]))).await;
    assert!(p.m.datos(|d| d.publicados.is_empty()));
    assert_eq!(p.eventos()[0].1["stories"], json!([]));
}

/// Un mensaje mío en el grupo, enviado desde el móvil.
fn desde_el_grupo(autor: u128, ts: u64) -> Content {
    let enviado = sync_message::Sent { timestamp: Some(ts), message: Some(en_grupo(ts, "mío")), ..Default::default() };
    sobre(autor, YO, ts, SyncMessage { content: Some(sync_message::Content::Sent(enviado)), ..Default::default() })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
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

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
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

/// Los contactos sin número (casi todos) salen; los ocultos y quien solo se conoce de un grupo, no.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn que_contactos_salen() {
    let p = Prueba::nueva("contactos").await;
    let mut almacen = p.m.almacen().unwrap();
    for (n, nombre, inbox_position) in
        [(10, "Sin número", 1), (11, "De un grupo", 0), (12, "Sin aceptar", 0), (13, "Oculto", 2)]
    {
        let mut c = almacen.contact_by_id(&quien(ANA)).await.unwrap().unwrap();
        (c.uuid, c.name, c.phone_number, c.inbox_position) = (Uuid::from_u128(n), nombre.into(), None, inbox_position);
        almacen.save_contact(&c).await.unwrap();
    }
    let mut grupo = almacen.group(GRUPO).await.unwrap().unwrap();
    grupo.members.push(presage::model::groups::Member {
        aci: Uuid::from_u128(11).into(),
        role: presage::libsignal_service::groups_v2::Role::Default,
        profile_key: ProfileKey::create([0; 32]),
        joined_at_revision: 0,
        label: None,
        label_emoji: None,
    });
    almacen.save_group(GRUPO, grupo).await.unwrap();
    let titulos: Vec<String> = p.m.chats().await.unwrap().into_iter().map(|c| c.title).collect();
    let sale = |t: &str| titulos.iter().any(|x| x == t);
    assert!(sale("Sin número") && sale("Sin aceptar"));
    assert!(!sale("De un grupo") && !sale("Oculto"));
}

fn adjunto(tipo: &str) -> AttachmentPointer {
    AttachmentPointer { content_type: Some(tipo.into()), ..Default::default() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn fotos_y_sus_ficheros() {
    let p = Prueba::nueva("fotos").await;
    let ana = Thread::Contact(quien(ANA));
    let id = id_chat(&ana);
    p.llega(&ana, sobre(ANA, YO, T - 1000, texto(T - 1000, "antes"))).await;
    p.eventos();
    let fotos = DataMessage { attachments: vec![adjunto("image/jpeg"), adjunto("image/png")], ..texto(T, "la playa") };
    p.llega(&ana, sobre(ANA, YO, T, fotos)).await;

    // Un mensaje de Signal son dos en Zumby, del mismo álbum, y cuentan los dos.
    let nuevos: Vec<_> = p.eventos().into_iter().filter(|e| e.0 == events::MESSAGE).map(|e| e.1).collect();
    assert_eq!(nuevos.len(), 2);
    assert_eq!((&nuevos[0]["album"], &nuevos[1]["album"]), (&json!(T.to_string()), &json!(T.to_string())));
    assert_eq!(p.m.resumen(&ana).await.unwrap().unwrap().unread, 3);
    // Una página no lo parte, y la siguiente sigue por donde toca.
    let h = p.historial(&id, None, 1).await;
    let ids: Vec<_> = h.iter().map(|m| m.id.clone()).collect();
    assert_eq!(ids, [convertir::id_mensaje(T, 0), convertir::id_mensaje(T, 1)]);
    let h = p.historial(&id, Some(marca_de(&ids[0]).unwrap()), 5).await;
    assert_eq!(h.iter().map(dice).collect::<Vec<_>>(), ["antes"]);

    // Al cambiar el pie, las fotos siguen siendo las suyas.
    let e = EditMessage { target_sent_timestamp: Some(T), data_message: Some(texto(T + 10, "el campo")) };
    p.llega(&ana, sobre(ANA, YO, T + 10, e)).await;
    let eventos = p.eventos();
    assert_eq!((eventos.len(), &eventos[0].1["message_id"]), (1, &json!(ids[0])));
    let h = p.historial(&id, None, 2).await;
    let MessageContent::Photo { file, caption } = &h[0].content else { panic!("{h:?}") };
    assert_eq!((caption.text.as_str(), h[1].id.as_str()), ("el campo", ids[1].as_str()));

    // Lo que ya está en el disco no se vuelve a bajar.
    let ruta = ficheros::ruta(&p.m.ficheros(), &id, T, "a0", &adjunto("image/jpeg"));
    ficheros::guardar(&ruta, b"foto").unwrap();
    assert_eq!(p.m.descargar(&file.id).await.unwrap(), ruta);
    for malo in ["", "x", "a/b/c", &format!("{id}/{T}/a7"), &format!("{id}/{T}/../../x")] {
        assert!(p.m.descargar(malo).await.is_err(), "{malo}");
    }
    // Al desaparecer el mensaje, su foto también.
    p.m.olvidar(&id, &[T]).await;
    assert!(!ruta.exists());
    assert!(p.m.descargar(&file.id).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn el_movil_vuelve_a_subir_un_fichero() {
    use sync_message::attachment_backfill_response::{AttachmentData, AttachmentDataList, Data, attachment_data};
    let p = Prueba::nueva("resubir").await;
    let ana = Thread::Contact(quien(ANA));
    let respuesta = |datos: Vec<attachment_data::Data>| {
        let attachments = datos.into_iter().map(|d| AttachmentData { data: Some(d) }).collect();
        let r = sync_message::AttachmentBackfillResponse {
            target_message: Some(AddressableMessage { sent_timestamp: Some(T), ..Default::default() }),
            data: Some(Data::Attachments(AttachmentDataList { attachments, long_text: None })),
            ..Default::default()
        };
        let content = Some(sync_message::Content::AttachmentBackfillResponse(r));
        sincronizado(T, SyncMessage { content, ..Default::default() })
    };
    let estado = |s: attachment_data::Status| attachment_data::Data::Status(s as i32);
    // Ya pedido: sin red no se puede mandar la petición.
    p.m.descargas.pedidos.borrow_mut().insert(T, None);
    let contestar = async {
        // Primero dice que lo está subiendo y después dónde está.
        let (sube, nada) = (estado(attachment_data::Status::Pending), estado(attachment_data::Status::TerminalError));
        p.entrega(respuesta(vec![nada.clone(), sube])).await;
        tokio::task::yield_now().await;
        p.entrega(respuesta(vec![nada, attachment_data::Data::Attachment(adjunto("image/png"))])).await;
    };
    let (segundo, primero, ()) =
        tokio::join!(p.m.pedir_al_movil(&ana, quien(ANA), T, 1), p.m.pedir_al_movil(&ana, quien(ANA), T, 0), contestar);
    assert_eq!(segundo.unwrap().content_type(), "image/png");
    assert!(primero.is_none());
    assert_eq!(chat_de(&ConversationIdentifier { identifier: Some(conversacion(&ana)) }), Some(id_chat(&ana)));
    let grupo = Thread::Group(GRUPO);
    assert_eq!(chat_de(&ConversationIdentifier { identifier: Some(conversacion(&grupo)) }), Some(id_grupo(GRUPO)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn encuestas_y_contactos() {
    let p = Prueba::nueva("encuestas").await;
    let grupo = Thread::Group(GRUPO);
    let id = id_grupo(GRUPO);
    let crear = data_message::PollCreate {
        question: Some("¿Cuándo?".into()),
        allow_multiple: Some(false),
        options: vec!["Hoy".into(), "Mañana".into()],
    };
    p.llega(&grupo, sobre(ANA, YO, T, DataMessage { poll_create: Some(crear), ..en_grupo(T, "") })).await;
    let voto = |quien: u128, ts: u64, vez: u32, opciones: &[u32]| {
        let v = data_message::PollVote {
            target_author_aci_binary: Some(Uuid::from_u128(ANA).as_bytes().to_vec()),
            target_sent_timestamp: Some(T),
            option_indexes: opciones.to_vec(),
            vote_count: Some(vez),
        };
        sobre(quien, YO, ts, DataMessage { poll_vote: Some(v), body: None, ..en_grupo(ts, "") })
    };
    // Mucho después, y Marc cambia de idea.
    let tarde = T + 30 * 24 * 3600 * 1000;
    p.llega(&grupo, voto(MARC, tarde, 1, &[0])).await;
    p.llega(&grupo, voto(MARC, tarde + 1, 2, &[1])).await;
    p.llega(&grupo, voto(YO, tarde + 2, 1, &[1])).await;
    // Dos a la vez, cuando solo se puede una, no cuenta.
    p.llega(&grupo, voto(ANA, tarde + 3, 1, &[0, 1])).await;
    let MessageContent::Poll(e) = &p.historial(&id, None, 5).await[0].content else { panic!() };
    let votos: Vec<_> = e.options.iter().map(|o| (o.votes, o.chosen)).collect();
    assert_eq!((votos, e.voters, e.can_vote), (vec![(Some(0), false), (Some(2), true)], 2, true));
    // El núcleo se entera de cada voto, y los votos no son mensajes.
    let eventos = p.eventos();
    let cambio = &eventos.last().unwrap().1;
    assert_eq!((&cambio["content"]["voters"], cambio.get("edit_date").is_none_or(Value::is_null)), (&json!(2), true));
    assert_eq!(eventos.iter().filter(|e| e.0 == events::MESSAGE).count(), 1);
    assert_eq!(p.m.sin_leer(&grupo).await.unwrap().len(), 1);

    // Solo la cierra quien la hizo.
    let cerrar = |quien: u128, ts: u64| {
        let fin = data_message::PollTerminate { target_sent_timestamp: Some(T) };
        sobre(quien, YO, ts, DataMessage { poll_terminate: Some(fin), body: None, ..en_grupo(ts, "") })
    };
    p.llega(&grupo, cerrar(MARC, tarde + 4)).await;
    assert_eq!(p.eventos().last().unwrap().1["content"]["closed"], json!(false));
    p.llega(&grupo, cerrar(ANA, tarde + 5)).await;
    assert_eq!(p.eventos().last().unwrap().1["content"]["closed"], json!(true));
    let otro = VoteParams { chat_id: id.clone(), message_id: convertir::id_mensaje(T, 0), option: 0, add: true };
    assert!(p.m.votar(otro).await.unwrap_err().message.contains("cerrada"));

    let c = data_message::Contact {
        name: Some(data_message::contact::Name {
            given_name: Some("Lucía".into()),
            family_name: Some("Ferrer".into()),
            ..Default::default()
        }),
        number: vec![data_message::contact::Phone { value: Some("+34600000000".into()), ..Default::default() }],
        ..Default::default()
    };
    let ana = Thread::Contact(quien(ANA));
    p.llega(&ana, sobre(ANA, YO, T, DataMessage { contact: vec![c], ..Default::default() })).await;
    let h = p.historial(&id_chat(&ana), None, 5).await;
    let MessageContent::Contact { name, phones, .. } = &h[0].content else { panic!("{h:?}") };
    assert_eq!((name.as_str(), phones[0].as_str()), ("Lucía Ferrer", "+34600000000"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn contactos_para_enviar() {
    let p = Prueba::nueva("agenda").await;
    let mut agenda = p.m.agenda().await.unwrap();
    agenda.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(agenda.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Ana", "Marc"]);
    assert_eq!(agenda[0].phones, ["+34 600 00 00 02"]);
    let c = ContactCard {
        id: None,
        name: "Lucía Ferrer Mas".into(),
        organization: Some("Taller".into()),
        phones: vec!["+34600000000".into()],
        emails: vec!["lucia@ejemplo.dev".into()],
    };
    let d = DataMessage { contact: vec![convertir::contacto_signal(&c)], ..Default::default() };
    let v = convertir::contenidos(&d, &Nombres::new(), "");
    let ContactCard { name, organization, phones, emails, .. } = c;
    assert_eq!(v, [MessageContent::Contact { name, organization, phones, emails }]);

    // Solo se cierra una encuesta propia.
    let ana = Thread::Contact(quien(ANA));
    let encuesta = data_message::PollCreate { options: vec!["a".into(), "b".into()], ..Default::default() };
    let suya = DataMessage { poll_create: Some(encuesta), ..texto(T, "") };
    p.llega(&ana, sobre(ANA, YO, T, suya)).await;
    assert!(p.m.cerrar_encuesta(&id_chat(&ana), T).await.unwrap_err().message.contains("tuya"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn encuesta_del_historial() {
    let p = Prueba::nueva("encuesta-historial").await;
    let ana = Thread::Contact(quien(ANA));
    // Como la dejaba la versión anterior: sin opciones. Al volver a vincular se completa.
    let vieja = data_message::PollCreate { question: Some("¿Cuándo?".into()), ..Default::default() };
    p.llega(&ana, sobre(ANA, YO, T, DataMessage { poll_create: Some(vieja), ..Default::default() })).await;
    let opcion = |t: &str, votos: &[u64]| pb::poll::PollOption {
        option: t.into(),
        votes: votos
            .iter()
            .map(|v| pb::poll::poll_option::PollVote { voterId: *v, voteCount: 3, ..Default::default() })
            .collect(),
        ..Default::default()
    };
    let poll = pb::Poll {
        question: "¿Cuándo?".into(),
        allowMultiple: true,
        options: vec![opcion("Hoy", &[1]), opcion("Mañana", &[1, 2])],
        ..Default::default()
    };
    let m = pb::ChatItem { item: Some(pb::chat_item::Item::Poll(poll)), ..recibido(1, 2, T, "", true) };
    let sucesos = vec![persona(1, YO), persona(2, ANA), chat(1, 2), Suceso::ChatItem(m)];
    assert_eq!(p.m.importar(futures::io::Cursor::new(copia(sucesos))).await.unwrap(), 1);
    let ver = async || match p.historial(&id_chat(&ana), None, 5).await.remove(0).content {
        MessageContent::Poll(e) => (e.options.iter().map(|o| (o.votes, o.chosen)).collect::<Vec<_>>(), e.voters),
        otro => panic!("{otro:?}"),
    };
    assert_eq!(ver().await, (vec![(Some(1), true), (Some(2), true)], 2));
    // Un voto posterior sustituye al del historial.
    let v = data_message::PollVote {
        target_author_aci_binary: Some(Uuid::from_u128(ANA).as_bytes().to_vec()),
        target_sent_timestamp: Some(T),
        option_indexes: vec![],
        vote_count: Some(4),
    };
    p.llega(&ana, sobre(ANA, YO, T + 5, DataMessage { poll_vote: Some(v), ..Default::default() })).await;
    assert_eq!(ver().await, (vec![(Some(1), true), (Some(1), true)], 1));
}

// ───────────────────────────── La copia del móvil ─────────────────────────────

type Suceso = pb::frame::Item;

fn persona(id: u64, n: u128) -> Suceso {
    let aci = Some(Uuid::from_u128(n).as_bytes().to_vec());
    let c = pb::Contact { aci, ..Default::default() };
    let d = if n == YO {
        pb::recipient::Destination::Self_(Default::default())
    } else {
        pb::recipient::Destination::Contact(c)
    };
    Suceso::Recipient(pb::Recipient { id, destination: Some(d), ..Default::default() })
}

fn chat(id: u64, recipient: u64) -> Suceso {
    Suceso::Chat(pb::Chat { id, recipientId: recipient, ..Default::default() })
}

fn dicho(t: &str) -> Option<pb::chat_item::Item> {
    let text = MessageField::some(pb::Text { body: t.into(), ..Default::default() });
    Some(pb::chat_item::Item::StandardMessage(pb::StandardMessage { text, ..Default::default() }))
}

fn recibido(chat: u64, autor: u64, ts: u64, t: &str, read: bool) -> pb::ChatItem {
    let i = pb::chat_item::IncomingMessageDetails { read, ..Default::default() };
    pb::ChatItem {
        chatId: chat,
        authorId: autor,
        dateSent: ts,
        directionalDetails: Some(pb::chat_item::DirectionalDetails::Incoming(i)),
        item: dicho(t),
        ..Default::default()
    }
}

fn enviado(chat: u64, ts: u64, t: &str) -> pb::ChatItem {
    let leido = pb::SendStatus {
        deliveryStatus: Some(pb::send_status::DeliveryStatus::Read(Default::default())),
        ..Default::default()
    };
    let o = pb::chat_item::OutgoingMessageDetails { sendStatus: vec![leido], ..Default::default() };
    pb::ChatItem {
        directionalDetails: Some(pb::chat_item::DirectionalDetails::Outgoing(o)),
        ..recibido(chat, 1, ts, t, false)
    }
}

fn con_reacciones(mut m: pb::ChatItem, de: &[(u64, &str, u64)]) -> pb::ChatItem {
    let Some(pb::chat_item::Item::StandardMessage(s)) = &mut m.item else { panic!() };
    s.reactions = de
        .iter()
        .map(|(quien, emoji, ts)| pb::Reaction {
            emoji: (*emoji).into(),
            authorId: *quien,
            sentTimestamp: *ts,
            ..Default::default()
        })
        .collect();
    m
}

fn copia(sucesos: Vec<Suceso>) -> Vec<u8> {
    let info = pb::BackupInfo { version: 1, ..Default::default() };
    let mut v = info.write_length_delimited_to_bytes().unwrap();
    for item in sucesos {
        let f = pb::Frame { item: Some(item), ..Default::default() };
        v.extend(f.write_length_delimited_to_bytes().unwrap());
    }
    v
}

/// Cifrada como la sube el móvil.
fn cifrar(copia: Vec<u8>, clave: [u8; 32]) -> Vec<u8> {
    use libsignal_message_backup::export::{aes_cbc_encrypt, gzip_compress, hmac_checksum};
    use presage::libsignal_service::libsignal_account_keys::BackupKey;
    let clave: BackupKey = BackupKey(clave);
    let id = clave.derive_backup_id(&Uuid::from_u128(YO).into());
    let claves = libsignal_message_backup::key::MessageBackupKey::derive(&clave, &id, None);
    let mut v = gzip_compress(futures::io::Cursor::new(copia));
    let iv = [3; 16];
    aes_cbc_encrypt(&claves.aes_key, &iv, &mut v);
    let suma = hmac_checksum(&claves.hmac_key, &iv, &v);
    [&iv[..], &v, &suma].concat()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn historial_del_movil() {
    let p = Prueba::nueva("historial").await;
    let ana = id_chat(&Thread::Contact(quien(ANA)));
    // Este ya había llegado: no se repite ni cambia.
    p.llega(&Thread::Contact(quien(ANA)), sobre(ANA, YO, T + 5000, texto(T + 5000, "nuevo"))).await;
    let grupo = pb::Group { masterKey: GRUPO.to_vec(), ..Default::default() };
    let grupo =
        pb::Recipient { id: 4, destination: Some(pb::recipient::Destination::Group(grupo)), ..Default::default() };
    let editado = pb::ChatItem {
        revisions: vec![recibido(1, 2, T + 1000, "antes", true)],
        ..recibido(1, 2, T + 1500, "después", true)
    };
    let foto = pb::FilePointer { contentType: Some("image/jpeg".into()), ..Default::default() };
    let foto = pb::MessageAttachment { pointer: MessageField::some(foto), ..Default::default() };
    let foto = pb::StandardMessage { attachments: vec![foto], ..Default::default() };
    let foto =
        pb::ChatItem { item: Some(pb::chat_item::Item::StandardMessage(foto)), ..recibido(2, 3, T + 3000, "", false) };
    let caducado = pb::ChatItem {
        expiresInMs: Some(60_000),
        expireStartDate: Some(T),
        ..recibido(1, 2, T + 100, "caducado", true)
    };
    let temporal = pb::ChatItem {
        expiresInMs: Some(3_600_000),
        expireStartDate: Some(ahora_ms()),
        ..recibido(1, 2, T + 200, "temporal", true)
    };
    let sucesos = vec![
        persona(1, YO),
        persona(2, ANA),
        persona(3, MARC),
        Suceso::Recipient(grupo),
        chat(1, 2),
        chat(2, 4),
        chat(3, 1),
        Suceso::ChatItem(recibido(1, 2, T, "hola", true)),
        Suceso::ChatItem(caducado),
        Suceso::ChatItem(temporal),
        Suceso::ChatItem(editado),
        Suceso::ChatItem(con_reacciones(enviado(1, T + 2000, "mío"), &[(2, "👍", T + 2500), (1, "👍", T + 2600)])),
        // Justo después: no se pierde aunque la confirmación del anterior ocupe su sitio.
        Suceso::ChatItem(recibido(1, 2, T + 2001, "seguido", true)),
        Suceso::ChatItem(foto),
        Suceso::ChatItem(enviado(3, T + 4000, "nota")),
        Suceso::ChatItem(con_reacciones(recibido(1, 2, T + 5000, "otro", false), &[(1, "❤️", T + 5500)])),
        // En el chat de Ana no escribe Marc.
        Suceso::ChatItem(recibido(1, 3, T + 6000, "intruso", false)),
    ];
    let clave = [9; 32];
    let fichero = p.carpeta.join("historial.tmp");
    let yo = p.m.yo().unwrap();
    std::fs::write(&fichero, cifrar(copia(sucesos), clave)).unwrap();
    assert!(historial::abrir(&fichero, [8; 32], &yo).await.is_err(), "otra clave no la abre");
    let abierta = historial::abrir(&fichero, clave, &yo).await.unwrap();
    assert_eq!(p.m.importar(abierta).await.unwrap(), 7);

    let h = p.historial(&ana, None, 50).await;
    let dicen: Vec<_> = h.iter().map(dice).collect();
    assert_eq!(dicen, ["hola", "temporal", "después", "mío", "seguido", "nuevo"]);
    assert!(h[2].edit_date.is_some() && h[2].id == convertir::id_mensaje(T + 1000, 0));
    assert!(h[3].outgoing && !h[4].outgoing);
    let reacciones =
        |m: &ChatMessage| m.reactions.iter().map(|r| (r.emoji.clone(), r.count, r.chosen)).collect::<Vec<_>>();
    assert_eq!(reacciones(&h[3]), [("👍".to_string(), 2, true)]);
    // También las de los mensajes que ya estaban.
    assert_eq!(reacciones(&h[5]), [("❤️".to_string(), 1, true)]);
    assert_eq!(p.historial(&id_chat(&Thread::Contact(quien(YO))), None, 50).await[0].status, None);
    assert_eq!(p.historial(&id_grupo(GRUPO), None, 50).await.iter().map(dice).collect::<Vec<_>>(), ["(foto)"]);
    // Leído hasta donde lo estaba en el móvil.
    assert_eq!(p.m.sin_leer(&Thread::Contact(quien(ANA))).await.unwrap().len(), 1);
    assert_eq!(p.m.sin_leer(&Thread::Group(GRUPO)).await.unwrap().len(), 1);
    assert_eq!(p.m.datos(|d| d.caducan.len()), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn paginas_de_un_chat_largo() {
    let p = Prueba::nueva("largo").await;
    let ana = id_chat(&Thread::Contact(quien(ANA)));
    let mut sucesos = vec![persona(1, YO), persona(2, ANA), chat(1, 2)];
    let total = 1200;
    for i in 0..total {
        let ts = T + i * 10;
        let m = if i % 3 == 0 { enviado(1, ts, &i.to_string()) } else { recibido(1, 2, ts, &i.to_string(), true) };
        sucesos.push(Suceso::ChatItem(m));
    }
    p.m.importar(futures::io::Cursor::new(copia(sucesos))).await.unwrap();
    let mut todos = Vec::new();
    let mut antes = None;
    loop {
        let pagina = p.historial(&ana, antes, 50).await;
        let Some(primero) = pagina.first() else { break };
        antes = Some(marca_de(&primero.id).unwrap());
        assert!(pagina.iter().all(|m| !m.outgoing || m.status == Some(MessageStatus::Read)));
        todos.splice(0..0, pagina.iter().map(|m| dice(m).to_string()));
    }
    assert_eq!(todos, (0..total).map(|i| i.to_string()).collect::<Vec<_>>());
}

/// Una copia sin cifrar: `ZUMBY_COPIA_PRUEBA=fichero.binproto … test copia_de_verdad -- --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn copia_de_verdad() {
    let Ok(fichero) = std::env::var("ZUMBY_COPIA_PRUEBA") else { return };
    let p = Prueba::nueva("copia").await;
    let bytes = std::fs::read(fichero).unwrap();
    let n = p.m.importar(futures::io::Cursor::new(bytes)).await.unwrap();
    println!("{n} mensajes");
    assert!(n > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_silenciados() {
    let p = Prueba::nueva("silenciados").await;
    p.m.repasar_chats().await.unwrap();
    p.eventos();
    let mut almacen = p.m.almacen().unwrap();
    let mut ajustes = p.m.cuenta().unwrap().settings();
    let ana = quien(ANA).service_id_string();
    ajustes.muted.insert(ana.clone(), ahora_ms() + 300);
    ajustes.muted.insert(hex::encode(GRUPO), i64::MAX as u64);
    ajustes.muted.insert(quien(MARC).service_id_string(), 5);
    almacen.save_settings(&ajustes).await.unwrap();
    *p.m.cuenta.borrow_mut() = Some(Manager::load_registered(almacen).await.unwrap());
    let silencios = |eventos: Vec<(String, Value)>| -> Vec<(String, bool)> {
        let chats = eventos.into_iter().filter(|(n, _)| n == events::CHAT_UPDATED);
        let mut v: Vec<_> =
            chats.map(|(_, c)| (c["title"].as_str().unwrap().into(), c["muted"] == Value::Bool(true))).collect();
        v.sort();
        v
    };
    // El de Marc ya ha pasado; el de Ana se acaba solo.
    p.m.repasar_chats().await.unwrap();
    assert_eq!(silencios(p.eventos()), [("Ana".into(), true), ("Grupo de pruebas".into(), true)]);
    tokio::time::sleep(Duration::from_millis(350)).await;
    p.m.repasar_chats().await.unwrap();
    assert_eq!(silencios(p.eventos()), [("Ana".into(), false)]);
}
