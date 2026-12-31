//! Mide el almacén con un historial grande: guardar, pedir páginas y buscar.
//!
//!   cargo run --release -p zumby-core --example medir_almacen [-- MENSAJES]

use std::time::Instant;

use zumby_core::almacen::Almacen;
use zumby_core::protocolo::{ChatKind, ChatMessage, ChatSummary, FormattedText, MessageContent};

const FRASES: &[&str] = &[
    "¿Café mañana a las 9?",
    "Vale, nos vemos en la plaza",
    "El deploy en PREPRO está OK",
    "Mira esta foto de la playa 😄",
    "¿Quién trae el postre el domingo?",
    "Te paso el documento luego",
    "Jajaja qué bueno",
    "Llego en 10 minutos, hay atasco",
];

fn main() {
    let total: usize = std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(100_000);
    let chats = 50;
    let carpeta = std::env::temp_dir().join(format!("zumby-medir-{}", std::process::id()));
    std::fs::create_dir_all(&carpeta).unwrap();
    let ruta = carpeta.join("cuenta.sqlite");
    let clave = zumby_core::clave::Clave::generar().unwrap();
    let inicio = Instant::now();
    let mut a = Almacen::abrir(&ruta, &clave).unwrap();
    println!("abrir la base cifrada: {:.1?}", inicio.elapsed());

    let lista: Vec<ChatSummary> = (0..chats)
        .map(|c| ChatSummary {
            id: c.to_string(),
            title: format!("Chat {c}"),
            kind: ChatKind::Direct,
            unread: 0,
            last_message: None,
            last_activity: None,
            encryption: None,
            muted: false,
            members: None,
            read_only: false,
            not_joined: false,
            comments: false,
            photo: None,
        })
        .collect();
    a.guardar_chats(&lista).unwrap();

    // Uno a uno, como llegan en directo (cada uno en su transacción).
    let inicio = Instant::now();
    for i in 0..total {
        let texto = format!("{} (#{i})", FRASES[i % FRASES.len()]);
        a.guardar_mensaje(&ChatMessage {
            id: i.to_string(),
            chat_id: (i % chats).to_string(),
            sender_id: "ana".into(),
            sender_name: None,
            outgoing: i % 3 == 0,
            date: 1_700_000_000 + i as i64,
            edit_date: None,
            reply_to: None,
            forwarded: false,
            forwarded_from: None,
            status: None,
            reactions: Vec::new(),
            views: None,
            comments: None,
            album: None,
            buttons: Vec::new(),
            content: MessageContent::plain_text(FormattedText { text: texto, entities: vec![] }),
        })
        .unwrap();
    }
    let guardar = inicio.elapsed();
    println!("guardar {total} mensajes uno a uno: {guardar:.2?} ({:.0?} por mensaje)", guardar / total as u32);

    // En bloque, como la sincronización inicial del historial.
    let lote: Vec<ChatMessage> = (0..10_000)
        .map(|i| ChatMessage {
            id: format!("sync-{i}"),
            chat_id: (i % chats).to_string(),
            sender_id: "marc".into(),
            sender_name: None,
            outgoing: false,
            date: 1_600_000_000 + i as i64,
            edit_date: None,
            reply_to: None,
            forwarded: false,
            forwarded_from: None,
            status: None,
            reactions: Vec::new(),
            views: None,
            comments: None,
            album: None,
            buttons: Vec::new(),
            content: MessageContent::plain_text(FormattedText::plain(FRASES[i % FRASES.len()])),
        })
        .collect();
    let inicio = Instant::now();
    a.guardar_mensajes(&lote).unwrap();
    println!("guardar 10000 mensajes en bloque: {:.2?}", inicio.elapsed());

    let veces: u32 = 200;
    let inicio = Instant::now();
    for c in 0..veces {
        let pagina = a.historial(&(c as usize % chats).to_string(), None, 50).unwrap();
        assert_eq!(pagina.len(), 50);
    }
    println!("última página de 50: {:.0?}", inicio.elapsed() / veces);

    let inicio = Instant::now();
    let mut antes = a.historial("7", None, 50).unwrap()[0].mensaje.id.clone();
    let mut paginas = 1;
    loop {
        let pagina = a.historial("7", Some(&antes), 50).unwrap();
        let Some(primero) = pagina.first() else { break };
        antes = primero.mensaje.id.clone();
        paginas += 1;
    }
    println!(
        "recorrer un chat entero hacia atrás ({paginas} páginas de 50): {:.0?} por página",
        inicio.elapsed() / paginas
    );

    for consulta in ["cafe", "postre domingo", "atasco"] {
        let inicio = Instant::now();
        let r = a.buscar(consulta, None, 50).unwrap();
        println!("buscar «{consulta}»: {} resultados en {:.1?}", r.len(), inicio.elapsed());
    }
    let inicio = Instant::now();
    let lista = a.chats().unwrap();
    println!("lista de {} chats: {:.0?}", lista.len(), inicio.elapsed());

    drop(a);
    let tamano: u64 = std::fs::read_dir(&carpeta).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
    println!("tamaño en disco: {:.1} MB", tamano as f64 / 1e6);
    std::fs::remove_dir_all(&carpeta).unwrap();
}
