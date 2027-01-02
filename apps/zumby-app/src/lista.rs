//! La lista de contactos (docs/mockup/Main.dc.html): agrupa y filtra los chats en filas para la
//! ventana principal, y guarda las preferencias de la lista (estado, mensaje personal,
//! favoritos y secciones plegadas) en `<datos>/preferencias.json`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::SharedString;
use unicode_normalization::UnicodeNormalization;
use zumby_core::protocolo::{ChatKind, ChatSummary, Encryption, PresenceStatus};

use crate::{FilaLista, FiltroCuenta, cuentas, presencia, texto};
use zumby_i18n::t;

/// Presencia de cada chat individual: (cuenta, chat) → estado.
pub type Presencias = HashMap<(String, String), PresenceStatus>;

/// Pestañas de la lista (la 0 es Contactos).
pub const ESTADOS: i32 = 1;
pub const CANALES: i32 = 2;

/// Lo que el usuario ha elegido (en la lista y en Ajustes) y se recuerda entre sesiones.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferencias {
    /// "disponible", "ausente", "ocupado" o "invisible".
    pub estado: String,
    pub mensaje_personal: String,
    /// "cuenta/chat".
    pub favoritos: BTreeSet<String>,
    /// Claves de las secciones plegadas.
    pub plegadas: BTreeSet<String>,
    /// Cómo avisar de los mensajes nuevos: "zumby" (aviso de la esquina), "sistema" o "ninguno".
    pub avisos: String,
    /// Sonido de cada momento (ver `sonidos.rs`): id de un incluido, "ninguno" o
    /// "propio:<fichero>"; vacío, el de por defecto.
    pub sonido_aviso: String,
    pub sonido_chat: String,
    pub sonido_zumbido: String,
    /// "es", "en" o vacío: el del sistema.
    pub idioma: String,
    /// Cómo abrir los vídeos: "integrado", "ventana", "vlc" o "navegador" (§5).
    pub video: String,
    /// Columna de imágenes de la conversación: "derecha" o "izquierda" (§5).
    pub imagenes: String,
    /// De quién se aceptan zumbidos: "todos", "favoritos" o "nadie" (§8). De los demás solo se
    /// ve la línea.
    pub zumbidos_de: String,
    /// Abrir la conversación si está cerrada (chats individuales).
    pub zumbido_abrir: bool,
    pub zumbido_grupos: bool,
    /// Renderizado: "cpu" o "gpu" (§2). Se aplica al reiniciar.
    pub render: String,
    /// Animar los stickers siempre, no solo 3 vueltas (§5).
    pub stickers_siempre: bool,
    /// La barra de formato del cuadro de escribir («Aa»), a la vista.
    pub barra_formato: bool,
    /// Los demás ven que estás escribiendo.
    pub avisar_escribiendo: bool,
    /// Tu estado y tu mensaje personal, también en los servicios que los admiten (`perfil.rs`).
    pub compartir_estado: bool,
    pub compartir_mensaje: bool,
    /// Lista del modo clásico: imágenes en lugar de iconos.
    pub imagenes_lista: bool,
    /// Los botones de las ventanas: "izquierda" (tres círculos, como en macOS), "derecha" (como en
    /// Windows y Linux) o vacío, como en el sistema.
    pub botones: String,
    /// Buscar actualizaciones al arrancar y cada día (`actualizar.rs`).
    pub buscar_actualizaciones: bool,
    /// Ya se ha puesto Zumby a abrirse al iniciar sesión la primera vez (o lo ha decidido el usuario):
    /// si se quita, no se vuelve a poner.
    pub al_iniciar_puesto: bool,
    /// El icono de la barra de menús; con él, cerrar la lista no cierra Zumby.
    pub icono_barra: bool,
    /// Lo último que se sabe del mensaje personal en el servicio, por cuenta.
    pub sobre_mi: BTreeMap<String, String>,
    /// Emoticonos de texto (`emoticonos.rs`): ver `:)` como 🙂, también los de letras (`(L)`), y
    /// enviarlos ya como emoji.
    pub emoticonos: bool,
    pub emoticonos_letras: bool,
    pub emoticonos_enviar: bool,
    /// Paquetes de emojis, del principal al último (`paquetes.rs`).
    pub paquetes: Vec<crate::paquetes::Elegido>,
    /// Bots cuyas mini apps se abren sin preguntar: "cuenta/bot".
    pub miniapps: BTreeSet<String>,
    /// Selector de emojis: los últimos usados y el tono de piel (de 1 a 5; 0, sin tono).
    pub emojis_recientes: Vec<String>,
    pub tono_piel: u8,
    /// Servicios desactivados en Ajustes ("telegram"…): sus cuentas no arrancan.
    pub servicios_desactivados: BTreeSet<String>,
    /// Modo de ventanas: "clasico" o "lite" (§5).
    pub modo: String,
    /// Visor de fotos: dejar las fotos pequeñas a su tamaño real en lugar de agrandarlas hasta
    /// llenar la ventana (lo normal, desde el 19/12/2026). Antes se guardaba al revés
    /// (`visor_ampliar`, por defecto no); ese valor se ignora y todos empiezan ajustando.
    pub visor_tamano_real: bool,
    /// Número de mensajes sin leer en el icono del Dock (Ajustes › Notificaciones): `no`, `todos`
    /// (los chats no silenciados) o `sin_grupos` (solo las conversaciones individuales no
    /// silenciadas: ni grupos, ni canales, ni bots). Se llama `contador` y no `contador_dock`
    /// porque este fue una casilla (sí o no) unas horas; su valor se ignora.
    pub contador: String,
    /// Quién ve tus estados, por cuenta: lo último que se eligió.
    pub estados_quien: BTreeMap<String, QuienVe>,
}

/// Quién ve los estados que publicas en una cuenta (`publicar.rs`). Las personas, por su id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuienVe {
    /// Como en `publicar.slint`: 0 todo el mundo, 1 mis contactos, 2 amigos íntimos, 3 solo algunas.
    pub quien: u8,
    /// Los que no los ven, con «Todo el mundo» y con «Mis contactos».
    pub menos_todos: Vec<String>,
    pub menos_contactos: Vec<String>,
    pub solo: Vec<String>,
}

impl Default for QuienVe {
    fn default() -> Self {
        Self { quien: 1, menos_todos: Vec::new(), menos_contactos: Vec::new(), solo: Vec::new() }
    }
}

/// Lo que elige el menú de silenciar: segundos, 0 (dejar de silenciar) o -1 (para siempre).
pub fn silencio(segundos: i32) -> (bool, Option<u32>) {
    (segundos != 0, u32::try_from(segundos).ok().filter(|s| *s > 0))
}

impl Default for Preferencias {
    fn default() -> Self {
        Self {
            estado: "disponible".into(),
            mensaje_personal: String::new(),
            favoritos: BTreeSet::new(),
            plegadas: BTreeSet::new(),
            avisos: "zumby".into(),
            sonido_aviso: String::new(),
            sonido_chat: String::new(),
            sonido_zumbido: String::new(),
            idioma: String::new(),
            video: "ventana".into(),
            imagenes: "izquierda".into(),
            zumbidos_de: "todos".into(),
            zumbido_abrir: true,
            zumbido_grupos: true,
            render: "cpu".into(),
            stickers_siempre: false,
            barra_formato: false,
            avisar_escribiendo: true,
            compartir_estado: true,
            compartir_mensaje: true,
            imagenes_lista: false,
            botones: String::new(),
            buscar_actualizaciones: true,
            al_iniciar_puesto: false,
            icono_barra: true,
            sobre_mi: BTreeMap::new(),
            emoticonos: true,
            emoticonos_letras: true,
            emoticonos_enviar: true,
            paquetes: Vec::new(),
            miniapps: BTreeSet::new(),
            emojis_recientes: Vec::new(),
            tono_piel: 0,
            servicios_desactivados: BTreeSet::new(),
            modo: "clasico".into(),
            visor_tamano_real: false,
            contador: "grupos_pequenos".into(),
            estados_quien: BTreeMap::new(),
        }
    }
}

/// Los grupos de más de este número de participantes son **salas** (grupos grandes): van en su
/// propia sección y no cuentan en el Dock con «individuales y grupos».
pub const GRUPO_PEQUENO: u32 = 50;

/// Grupo de más de 50 participantes. Uno de tamaño desconocido es un grupo normal.
pub fn es_sala(c: &ChatSummary) -> bool {
    c.kind == ChatKind::Group && c.members.is_some_and(|n| n > GRUPO_PEQUENO)
}

/// Mensajes sin leer para el contador del Dock, según la preferencia `contador`: `no`, `todos`
/// (no silenciados), `sin_grupos` (solo conversaciones individuales) o `grupos_pequenos`
/// (individuales y grupos, sin las salas; un grupo del que no se sabe el tamaño, cuenta).
pub fn sin_leer(chats: &[(String, ChatSummary)], modo: &str) -> u64 {
    chats.iter().filter(|(_, c)| cuenta_para(c, modo)).map(|(_, c)| u64::from(c.unread)).sum()
}

/// ¿Cuentan los mensajes de este chat?
pub fn cuenta_para(c: &ChatSummary, modo: &str) -> bool {
    !c.muted
        && match modo {
            "no" => false,
            "sin_grupos" => c.kind == ChatKind::Direct,
            "grupos_pequenos" => c.kind == ChatKind::Direct || (c.kind == ChatKind::Group && !es_sala(c)),
            _ => true,
        }
}

impl Preferencias {
    fn ruta(datos: &Path) -> PathBuf {
        datos.join("preferencias.json")
    }

    pub fn cargar(datos: &Path) -> Self {
        std::fs::read(Self::ruta(datos)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn guardar(&self, datos: &Path) {
        let resultado = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|json| std::fs::write(Self::ruta(datos), json));
        if let Err(e) = resultado {
            eprintln!("[zumby] no se pudieron guardar las preferencias: {e}");
        }
    }

    /// ¿Los botones de las ventanas, como en macOS?
    pub fn botones_mac(&self) -> bool {
        match self.botones.as_str() {
            "izquierda" => true,
            "derecha" => false,
            _ => cfg!(target_os = "macos"),
        }
    }

    pub fn es_favorito(&self, cuenta: &str, chat: &str) -> bool {
        self.favoritos.contains(&clave(cuenta, chat))
    }

    pub fn alternar_favorito(&mut self, cuenta: &str, chat: &str) {
        let k = clave(cuenta, chat);
        if !self.favoritos.remove(&k) {
            self.favoritos.insert(k);
        }
    }

    /// ¿Se aceptan zumbidos de este chat? Si no, solo se ve la línea (§8).
    pub fn acepta_zumbido(&self, cuenta: &str, chat: &str) -> bool {
        match self.zumbidos_de.as_str() {
            "nadie" => false,
            "favoritos" => self.es_favorito(cuenta, chat),
            _ => true,
        }
    }

    pub fn alternar_plegada(&mut self, seccion: &str) {
        if !self.plegadas.remove(seccion) {
            self.plegadas.insert(seccion.to_string());
        }
    }
}

fn clave(cuenta: &str, chat: &str) -> String {
    format!("{cuenta}/{chat}")
}

/// Lo que se está viendo ahora (no se guarda).
#[derive(Debug, Default)]
pub struct Vista {
    pub pestana: i32,
    /// Solo los chats de esta cuenta.
    pub filtro: Option<String>,
    pub busqueda: String,
    pub seleccion: Option<(String, String)>,
}

/// Una sección de la lista: clave (para plegarla), título y sus chats.
type Seccion<'a> = (String, String, Vec<&'a (String, ChatSummary)>);

/// Las filas de la pestaña actual y el texto para cuando no hay ninguna.
/// Filas de la lista. Los contactos que se sabe que no están van a «Sin conexión» (como en
/// el MSN), salvo los favoritos; los de presencia desconocida se quedan en su cuenta.
pub fn filas(
    chats: &[(String, ChatSummary)],
    vista: &Vista,
    prefs: &Preferencias,
    presencias: &Presencias,
    ahora: i64,
) -> (Vec<FilaLista>, String) {
    if vista.pestana == ESTADOS {
        // Tienen su propia lista (`historias.rs`).
        return (Vec::new(), String::new());
    }
    let buscando = normalizar(vista.busqueda.trim());
    let visibles = chats.iter().filter(|(cuenta, c)| {
        let canal = c.kind == ChatKind::Channel;
        (canal == (vista.pestana == CANALES))
            && vista.filtro.as_ref().is_none_or(|f| f == cuenta)
            && (buscando.is_empty() || normalizar(&c.title).contains(&buscando))
    });

    let estado = |cuenta: &String, c: &ChatSummary| {
        (c.kind == ChatKind::Direct).then(|| presencias.get(&(cuenta.clone(), c.id.clone())).copied()).flatten()
    };
    // Secciones en orden: favoritos, grupos, salas (grupos de más de 50), una por cuenta, bots y
    // «Sin conexión» (en Canales, solo por cuenta).
    let mut secciones: Vec<Seccion> = Vec::new();
    let mut meter = |clave: String, titulo: String, chat| match secciones.iter_mut().find(|s| s.0 == clave) {
        Some(s) => s.2.push(chat),
        None => secciones.push((clave, titulo, vec![chat])),
    };
    for chat in visibles {
        let (cuenta, c) = chat;
        if vista.pestana == CANALES {
            meter(format!("canales:{cuenta}"), cuentas::nombre(cuenta), chat);
        } else if prefs.es_favorito(cuenta, &c.id) {
            meter("favoritos".into(), t!("Favoritos").into(), chat);
        } else if es_sala(c) {
            meter("salas".into(), t!("Salas (grupos grandes)").into(), chat);
        } else if c.kind == ChatKind::Group {
            meter("grupos".into(), t!("Grupos").into(), chat);
        } else if c.kind == ChatKind::Bot {
            meter("bots".into(), t!("Bots").into(), chat);
        } else if presencia::desconectado(estado(cuenta, c), ahora) {
            meter("sin-conexion".into(), t!("Sin conexión").into(), chat);
        } else {
            meter(format!("cuenta:{cuenta}"), cuentas::nombre(cuenta), chat);
        }
    }
    let orden = |clave: &str| match clave {
        "favoritos" => 0,
        "grupos" => 1,
        "salas" => 2,
        "bots" => 4,
        "sin-conexion" => 5,
        _ => 3,
    };
    secciones.sort_by_key(|s| orden(&s.0));

    let mut filas = Vec::new();
    for (clave, titulo, chats) in secciones {
        // Buscando, todo abierto.
        let plegada = buscando.is_empty() && prefs.plegadas.contains(&clave);
        filas.push(FilaLista {
            cabecera: true,
            seccion: clave.as_str().into(),
            titulo: titulo.into(),
            cuantos: format!("({})", chats.len()).into(),
            plegada,
            ..Default::default()
        });
        if plegada {
            continue;
        }
        for (cuenta, c) in chats {
            let (etiqueta, color_etiqueta) = cuentas::etiqueta(cuenta);
            let (punto, anillo) = presencia::colores(estado(cuenta, c), ahora);
            let (fondo, tinta) = crate::conversacion::colores_avatar(&c.title);
            filas.push(FilaLista {
                cabecera: false,
                seccion: clave.as_str().into(),
                titulo: crate::texto::titulo(&c.title).into(),
                cuenta: cuenta.as_str().into(),
                id: c.id.as_str().into(),
                preview: texto::vista_previa(c.last_message.as_deref().unwrap_or_default()).into(),
                unread: c.unread.min(i32::MAX as u32) as i32,
                etiqueta: etiqueta.into(),
                color_etiqueta,
                grupo: c.kind == ChatKind::Group,
                bot: c.kind == ChatKind::Bot,
                punto,
                anillo,
                favorito: prefs.es_favorito(cuenta, &c.id),
                seleccionada: vista.seleccion.as_ref().is_some_and(|(a, b)| a == cuenta && b == &c.id),
                cifrado: c.encryption == Some(Encryption::EndToEnd),
                silenciado: c.muted,
                presencia: c.kind == ChatKind::Direct,
                foto: crate::fotos::clave(cuenta, c.photo.as_deref()),
                iniciales: crate::conversacion::iniciales(&c.title).into(),
                fondo,
                tinta,
                ..Default::default()
            });
        }
    }

    let vacio = if !buscando.is_empty() {
        t!("No hay nada que se llame «{}».", vista.busqueda.trim())
    } else if vista.pestana == CANALES {
        t!("No sigues ningún canal.").into()
    } else {
        t!("Todavía no hay chats. Añade una cuenta con el botón de la persona.").into()
    };
    (filas, vacio)
}

/// "Todas" y una ficha por cuenta.
pub fn filtros(cuentas_activas: &[String], filtro: Option<&str>) -> Vec<FiltroCuenta> {
    let mut v = vec![FiltroCuenta { id: SharedString::new(), texto: t!("Todas").into(), activo: filtro.is_none() }];
    v.extend(cuentas_activas.iter().map(|c| FiltroCuenta {
        id: c.as_str().into(),
        texto: cuentas::nombre(c).into(),
        activo: filtro == Some(c.as_str()),
    }));
    v
}

/// Para buscar: sin mayúsculas, sin acentos y con las letras "decorativas" como normales.
pub fn normalizar(texto: &str) -> String {
    texto.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Color;

    fn chat(id: &str, titulo: &str, kind: ChatKind, unread: u32) -> ChatSummary {
        ChatSummary {
            id: id.into(),
            title: titulo.into(),
            kind,
            unread,
            last_message: Some("hola".into()),
            last_activity: None,
            encryption: None,
            muted: false,
            members: None,
            read_only: false,
            not_joined: false,
            comments: false,
            photo: None,
        }
    }

    fn chats() -> Vec<(String, ChatSummary)> {
        vec![
            ("tg-1".into(), chat("1", "Ana García", ChatKind::Direct, 2)),
            ("tg-1".into(), chat("2", "Familia", ChatKind::Group, 0)),
            ("tg-1".into(), chat("3", "Noticias", ChatKind::Channel, 5)),
            ("fake-1".into(), chat("1", "Marc Puig", ChatKind::Direct, 0)),
        ]
    }

    fn titulos(filas: &[FilaLista]) -> Vec<String> {
        filas.iter().map(|f| format!("{}{}", if f.cabecera { "# " } else { "" }, f.titulo)).collect()
    }

    #[test]
    fn cuanto_se_silencia() {
        assert_eq!(silencio(0), (false, None));
        assert_eq!(silencio(-1), (true, None));
        assert_eq!(silencio(3600), (true, Some(3600)));
    }

    #[test]
    fn secciones_favoritos_y_busqueda() {
        let mut prefs = Preferencias::default();
        let mut vista = Vista::default();
        let (f, _) = filas(&chats(), &vista, &prefs, &Presencias::default(), 0);
        assert_eq!(titulos(&f), ["# Grupos", "Familia", "# Telegram", "Ana García", "# Pruebas", "Marc Puig"]);

        prefs.alternar_favorito("fake-1", "1");
        prefs.alternar_plegada("grupos");
        let (f, _) = filas(&chats(), &vista, &prefs, &Presencias::default(), 0);
        assert_eq!(titulos(&f), ["# Favoritos", "Marc Puig", "# Grupos", "# Telegram", "Ana García"]);
        assert!(f[1].favorito && f[2].plegada);

        // Buscando no importan acentos ni mayúsculas, y las secciones se abren.
        vista.busqueda = "GARCIA".into();
        let (f, _) = filas(&chats(), &vista, &prefs, &Presencias::default(), 0);
        assert_eq!(titulos(&f), ["# Telegram", "Ana García"]);
        vista.busqueda = "fam".into();
        assert_eq!(titulos(&filas(&chats(), &vista, &prefs, &Presencias::default(), 0).0), ["# Grupos", "Familia"]);
        vista.busqueda = "nadie".into();
        let (f, vacio) = filas(&chats(), &vista, &prefs, &Presencias::default(), 0);
        assert!(f.is_empty() && vacio.contains("nadie"));
    }

    #[test]
    fn contador_del_dock() {
        let mut chats = chats();
        let mut silenciado = chats[0].1.clone();
        silenciado.id = "9".into();
        silenciado.unread = 100;
        silenciado.muted = true;
        chats.push(("tg-1".into(), silenciado));
        let (directos, todos): (u64, u64) = (
            chats
                .iter()
                .filter(|(_, c)| c.kind == ChatKind::Direct && !c.muted)
                .map(|(_, c)| u64::from(c.unread))
                .sum(),
            chats.iter().filter(|(_, c)| !c.muted).map(|(_, c)| u64::from(c.unread)).sum(),
        );
        assert!(todos > directos, "los datos de prueba deben tener grupos o canales sin leer");
        assert_eq!(sin_leer(&chats, "todos"), todos);
        assert_eq!(sin_leer(&chats, "sin_grupos"), directos);
        assert_eq!(sin_leer(&chats, "no"), 0);
        // Individuales y grupos pequeños: Familia (sin tamaño conocido, cuenta) y, con 51
        // participantes, ya no.
        let familia = chats.iter().position(|(_, c)| c.kind == ChatKind::Group).unwrap();
        chats[familia].1.unread = 4;
        let de_familia = 4;
        assert_eq!(sin_leer(&chats, "grupos_pequenos"), directos + de_familia);
        chats[familia].1.members = Some(50);
        assert_eq!(sin_leer(&chats, "grupos_pequenos"), directos + de_familia);
        chats[familia].1.members = Some(51);
        assert_eq!(sin_leer(&chats, "grupos_pequenos"), directos);
        // Las preferencias antiguas, con la casilla, se leen sin perder lo demás.
        let p: Preferencias = serde_json::from_str(r#"{"contador_dock": false, "estado": "ausente"}"#).unwrap();
        assert_eq!((p.contador.as_str(), p.estado.as_str()), ("grupos_pequenos", "ausente"));
    }

    #[test]
    fn las_salas_van_aparte() {
        let mut chats = chats();
        let mut sala = chat("7", "Rust en español", ChatKind::Group, 9);
        sala.members = Some(51);
        let mut grupo = chat("8", "Amigos", ChatKind::Group, 1);
        grupo.members = Some(50);
        chats.push(("tg-1".into(), sala));
        chats.push(("tg-1".into(), grupo));
        chats.push(("tg-1".into(), chat("9", "Despliegues", ChatKind::Bot, 0)));
        let (f, _) = filas(&chats, &Vista::default(), &Preferencias::default(), &Presencias::default(), 0);
        // Los bots, en su sección, tras las cuentas.
        assert_eq!(titulos(&f)[f.len() - 2..], ["# Bots", "Despliegues"]);
        assert_eq!(
            titulos(&f)[..6],
            ["# Grupos", "Familia", "Amigos", "# Salas (grupos grandes)", "Rust en español", "# Telegram"]
        );
        // En el Dock, con «individuales y grupos», las salas no cuentan.
        assert_eq!(sin_leer(&chats, "grupos_pequenos"), 2 + 1);
        assert_eq!(sin_leer(&chats, "todos"), 2 + 5 + 9 + 1);
    }

    #[test]
    fn sin_conexion_con_la_presencia() {
        let mut prefs = Preferencias::default();
        let vista = Vista::default();
        let mut presencias = Presencias::default();
        presencias.insert(("tg-1".into(), "1".into()), PresenceStatus::Offline { last_seen: Some(50) });
        // Marc en línea hasta el segundo 200.
        presencias.insert(("fake-1".into(), "1".into()), PresenceStatus::Online { expires: Some(200) });
        let (f, _) = filas(&chats(), &vista, &prefs, &presencias, 100);
        assert_eq!(titulos(&f), ["# Grupos", "Familia", "# Pruebas", "Marc Puig", "# Sin conexión", "Ana García"]);
        assert_eq!(f[3].punto, Color::from_rgb_u8(0x2f, 0x9e, 0x44));
        // Pasado su `expires`, también desconectado; un favorito se queda en Favoritos.
        prefs.alternar_favorito("tg-1", "1");
        let (f, _) = filas(&chats(), &vista, &prefs, &presencias, 300);
        assert_eq!(titulos(&f), ["# Favoritos", "Ana García", "# Grupos", "Familia", "# Sin conexión", "Marc Puig"]);
    }

    #[test]
    fn preferencias_antiguas_y_zumbidos() {
        // Un fichero de antes de Ajustes: lo que falta toma el valor por defecto.
        let mut p: Preferencias = serde_json::from_str(r#"{"estado":"ausente","avisos":""}"#).unwrap();
        assert_eq!(p.estado, "ausente");
        assert!(p.sonido_aviso.is_empty() && p.zumbido_abrir && p.zumbido_grupos && !p.stickers_siempre);
        assert_eq!((p.video.as_str(), p.imagenes.as_str(), p.render.as_str()), ("ventana", "izquierda", "cpu"));

        assert!(p.acepta_zumbido("tg-1", "5"));
        p.zumbidos_de = "favoritos".into();
        assert!(!p.acepta_zumbido("tg-1", "5"));
        p.alternar_favorito("tg-1", "5");
        assert!(p.acepta_zumbido("tg-1", "5"));
        p.zumbidos_de = "nadie".into();
        assert!(!p.acepta_zumbido("tg-1", "5"));
    }

    #[test]
    fn canales_y_filtro_por_cuenta() {
        let prefs = Preferencias::default();
        let vista = Vista { pestana: CANALES, ..Vista::default() };
        assert_eq!(titulos(&filas(&chats(), &vista, &prefs, &Presencias::default(), 0).0), ["# Telegram", "Noticias"]);
        let vista = Vista { filtro: Some("fake-1".into()), ..Vista::default() };
        assert_eq!(titulos(&filas(&chats(), &vista, &prefs, &Presencias::default(), 0).0), ["# Pruebas", "Marc Puig"]);
        assert_eq!(filtros(&["tg-1".into(), "fake-1".into()], Some("tg-1")).iter().filter(|f| f.activo).count(), 1);
    }
}
