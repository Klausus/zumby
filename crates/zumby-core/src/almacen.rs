//! Almacén SQLite de una cuenta (CLAUDE.md §3): **la fuente de verdad del historial**.
//!
//! - Una base por cuenta. Los módulos solo guardan el estado de su protocolo.
//! - Los mensajes se guardan en el modelo común; el contenido va como JSON (`MessageContent`).
//! - Orden de un chat: por fecha y, a igual fecha, por el número del mensaje o el orden de llegada.
//! - Las ventanas piden el historial por páginas: `historial(chat, antes, limite)`.
//! - Búsqueda con FTS5, sin distinguir mayúsculas ni acentos.
//!
//! - Cifrada con SQLCipher (AES-256) y la clave del llavero (`clave.rs`). Como la clave ya es
//!   aleatoria de 256 bits, se pasa en bruto (`x'…'`) y SQLCipher no gasta tiempo derivándola.
//!
//! `rusqlite::Connection` no se puede compartir entre hilos a la vez: el core lo usará desde
//! una sola tarea (o tras un `Mutex`).

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::clave::Clave;
use serde::Serialize;
use zumby_protocol::{
    BotButton, ChatKind, ChatMessage, ChatSummary, Encryption, MessageContent, MessageStatus, Reaction,
};

#[derive(Debug, thiserror::Error)]
pub enum AlmacenError {
    #[error("error de SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON no válido en la base: {0}")]
    Json(#[from] serde_json::Error),
    #[error("la base es de una versión más nueva de Zumby ({0})")]
    VersionFutura(i64),
    #[error("la clave no abre la base (¿es de otra instalación?)")]
    ClaveIncorrecta,
    #[error("error al cifrar la base antigua: {0}")]
    Migracion(#[from] std::io::Error),
}

/// Columnas que lee `leer_mensaje`, en su orden.
const COLUMNAS: &str = "id, chat, autor, nombre_autor, propio, fecha, editado, respuesta_a, reenviado, borrado,
                        contenido, estado, reacciones, botones, vistas, album, comentarios, reenviado_de";

/// Orden de un chat (del más antiguo al más nuevo). A igual fecha (las fotos de un álbum), por el
/// número del mensaje si lo es (Telegram): al bajar páginas antiguas, el de llegada va al revés.
/// Si no, por el de llegada.
const CLAVE_ORDEN: &str = "fecha, CASE WHEN id GLOB '*[^0-9]*' THEN 0 ELSE CAST(id AS INTEGER) END, orden";
const DEL_MAS_NUEVO: &str = "ORDER BY fecha DESC,
    CASE WHEN id GLOB '*[^0-9]*' THEN 0 ELSE CAST(id AS INTEGER) END DESC, orden DESC";

/// Migraciones, en orden. La versión de la base es `PRAGMA user_version` (= cuántas se han aplicado).
const MIGRACIONES: &[&str] = &[
    r"
    CREATE TABLE chats (
        id              TEXT PRIMARY KEY,
        titulo          TEXT NOT NULL,
        tipo            TEXT NOT NULL,
        no_leidos       INTEGER NOT NULL DEFAULT 0,
        ultimo_mensaje  TEXT,
        ultima_actividad INTEGER,
        borrador        TEXT
    );

    -- `orden` (el rowid) es el orden de llegada; desempata mensajes con la misma fecha.
    CREATE TABLE mensajes (
        orden       INTEGER PRIMARY KEY,
        chat        TEXT NOT NULL,
        id          TEXT NOT NULL,
        autor       TEXT NOT NULL,
        nombre_autor TEXT,
        propio      INTEGER NOT NULL,
        fecha       INTEGER NOT NULL,
        editado     INTEGER,
        respuesta_a TEXT,
        reenviado   INTEGER NOT NULL DEFAULT 0,
        borrado     INTEGER NOT NULL DEFAULT 0,
        contenido   TEXT NOT NULL,
        -- Texto plano para buscar (vacío si está borrado).
        texto       TEXT NOT NULL DEFAULT '',
        UNIQUE (chat, id)
    );
    CREATE INDEX mensajes_por_fecha ON mensajes (chat, fecha, orden);

    CREATE VIRTUAL TABLE mensajes_fts USING fts5 (
        texto, content = 'mensajes', content_rowid = 'orden',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER mensajes_ai AFTER INSERT ON mensajes BEGIN
        INSERT INTO mensajes_fts (rowid, texto) VALUES (new.orden, new.texto);
    END;
    CREATE TRIGGER mensajes_ad AFTER DELETE ON mensajes BEGIN
        INSERT INTO mensajes_fts (mensajes_fts, rowid, texto) VALUES ('delete', old.orden, old.texto);
    END;
    CREATE TRIGGER mensajes_au AFTER UPDATE OF texto ON mensajes BEGIN
        INSERT INTO mensajes_fts (mensajes_fts, rowid, texto) VALUES ('delete', old.orden, old.texto);
        INSERT INTO mensajes_fts (rowid, texto) VALUES (new.orden, new.texto);
    END;
",
    r"
    -- Cifrado del chat: 'e2e', 'servidor' o NULL (no se sabe).
    ALTER TABLE chats ADD COLUMN cifrado TEXT;
",
    r"
    ALTER TABLE chats ADD COLUMN silenciado INTEGER NOT NULL DEFAULT 0;
",
    r"
    -- Datos sueltos de la cuenta (clave → valor).
    CREATE TABLE ajustes (clave TEXT PRIMARY KEY, valor TEXT NOT NULL);
",
    r"
    -- Participantes de un grupo o canal (NULL: no se sabe).
    ALTER TABLE chats ADD COLUMN miembros INTEGER;
",
    r"
    -- No se puede escribir (canal sin ser administrador, grupo que no deja).
    ALTER TABLE chats ADD COLUMN solo_lectura INTEGER NOT NULL DEFAULT 0;
",
    r"
    -- Huecos del historial: faltan los mensajes justo anteriores al mensaje `antes` (el más
    -- antiguo de un tramo seguido), aunque haya otros guardados más atrás. Pasa si llegan muchos
    -- mensajes con la app cerrada: al sincronizar se baja solo lo último (§13).
    CREATE TABLE huecos (chat TEXT NOT NULL, antes TEXT NOT NULL, PRIMARY KEY (chat, antes));
",
    r"
    -- Estado de los mensajes propios (`MessageStatus::numero`: 1 enviándose, 2 enviado,
    -- 3 entregado, 4 leído); NULL si el servicio no lo dice.
    ALTER TABLE mensajes ADD COLUMN estado INTEGER;
",
    r"
    -- Reacciones del mensaje (JSON, `Vec<Reaction>`); NULL si no tiene.
    ALTER TABLE mensajes ADD COLUMN reacciones TEXT;
",
    r"
    -- Botones de un bot debajo del mensaje (JSON, `Vec<Vec<BotButton>>`); NULL si no tiene.
    ALTER TABLE mensajes ADD COLUMN botones TEXT;
",
    r"
    -- Visualizaciones de una publicación de un canal (NULL: no se sabe).
    ALTER TABLE mensajes ADD COLUMN vistas INTEGER;
",
    r"
    -- Id del álbum (fotos o vídeos enviados juntos); NULL si va suelto.
    ALTER TABLE mensajes ADD COLUMN album TEXT;
    -- El orden de un chat (`CLAVE_ORDEN`; la expresión tiene que ser la misma). El rowid va solo.
    DROP INDEX mensajes_por_fecha;
    CREATE INDEX mensajes_en_orden ON mensajes
        (chat, fecha, (CASE WHEN id GLOB '*[^0-9]*' THEN 0 ELSE CAST(id AS INTEGER) END));
",
    r"
    -- Canal que se está viendo sin seguirlo: no sale en la lista y se olvida al arrancar.
    ALTER TABLE chats ADD COLUMN sin_seguir INTEGER NOT NULL DEFAULT 0;
",
    r"
    -- Cuántos comentarios tiene una publicación (NULL: no se puede comentar), y si un chat es en
    -- realidad los comentarios de una publicación (nunca sale en la lista: va con `sin_seguir`).
    ALTER TABLE mensajes ADD COLUMN comentarios INTEGER;
    ALTER TABLE chats ADD COLUMN son_comentarios INTEGER NOT NULL DEFAULT 0;
",
    r"
    -- De quién es un mensaje reenviado (NULL: no se sabe o no lo es).
    ALTER TABLE mensajes ADD COLUMN reenviado_de TEXT;
",
    r"
    -- La foto del chat (id de fichero del módulo); NULL si no tiene.
    ALTER TABLE chats ADD COLUMN foto TEXT;
",
];

/// Un mensaje guardado, con lo que añade el core.
#[derive(Debug, Clone, PartialEq)]
pub struct MensajeGuardado {
    pub mensaje: ChatMessage,
    pub borrado: bool,
}

/// Qué ha pasado al guardar un mensaje.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guardado {
    Nuevo,
    /// Ya estaba (p. ej. al volver a sincronizar): se ha actualizado.
    Actualizado,
}

/// Un resultado de búsqueda.
#[derive(Debug, Clone, PartialEq)]
pub struct Encontrado {
    pub chat: String,
    pub id: String,
    pub fecha: i64,
    pub propio: bool,
    /// Quién lo escribió, si el servicio lo dijo.
    pub autor: Option<String>,
    pub texto: String,
}

pub struct Almacen {
    db: Connection,
}

impl Almacen {
    /// Abre (o crea) la base de una cuenta y aplica las migraciones pendientes.
    ///
    /// Si encuentra una base sin cifrar (de antes de usar SQLCipher), la cifra en el sitio.
    pub fn abrir(ruta: &Path, clave: &Clave) -> Result<Self, AlmacenError> {
        if es_sqlite_sin_cifrar(ruta) {
            cifrar_base_antigua(ruta, clave)?;
        }
        let db = Connection::open(ruta)?;
        poner_clave(&db, clave)?;
        // Con una clave equivocada, SQLCipher no falla al poner la clave sino al leer.
        if db.query_row("SELECT count(*) FROM sqlite_master", [], |f| f.get::<_, i64>(0)).is_err() {
            return Err(AlmacenError::ClaveIncorrecta);
        }
        Self::preparar(db)
    }

    /// Base en memoria, sin cifrar, para tests.
    pub fn en_memoria() -> Result<Self, AlmacenError> {
        Self::preparar(Connection::open_in_memory()?)
    }

    fn preparar(db: Connection) -> Result<Self, AlmacenError> {
        // WAL: las lecturas no esperan a las escrituras. `synchronous=NORMAL` es seguro con WAL.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let mut almacen = Self { db };
        almacen.migrar()?;
        Ok(almacen)
    }

    fn migrar(&mut self) -> Result<(), AlmacenError> {
        let version: i64 = self.db.pragma_query_value(None, "user_version", |f| f.get(0))?;
        let total = MIGRACIONES.len() as i64;
        if version > total {
            return Err(AlmacenError::VersionFutura(version));
        }
        for (i, sql) in MIGRACIONES.iter().enumerate().skip(version as usize) {
            let tx = self.db.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ───────────────────────────── Chats ─────────────────────────────

    /// Guarda o actualiza chats (lo que da `list_chats` o `chat_updated`). No toca el borrador.
    pub fn guardar_chats(&mut self, chats: &[ChatSummary]) -> Result<(), AlmacenError> {
        let tx = self.db.transaction()?;
        {
            let mut sentencia = tx.prepare_cached(
                "INSERT INTO chats (id, titulo, tipo, no_leidos, ultimo_mensaje, ultima_actividad, cifrado, silenciado,
                     miembros, solo_lectura, sin_seguir, son_comentarios, foto)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT (id) DO UPDATE SET titulo = ?2, tipo = ?3, no_leidos = ?4,
                     ultimo_mensaje = coalesce(?5, ultimo_mensaje),
                     ultima_actividad = max(coalesce(?6, 0), coalesce(ultima_actividad, 0)),
                     cifrado = coalesce(?7, cifrado), silenciado = ?8, miembros = coalesce(?9, miembros),
                     solo_lectura = ?10, sin_seguir = ?11, son_comentarios = ?12, foto = ?13",
            )?;
            for c in chats {
                sentencia.execute(params![
                    c.id,
                    c.title,
                    tipo_a_texto(c.kind),
                    c.unread,
                    c.last_message,
                    c.last_activity,
                    c.encryption.map(cifrado_a_texto),
                    c.muted,
                    c.members,
                    c.read_only,
                    c.not_joined,
                    c.comments,
                    c.photo
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Los chats, del más reciente al más antiguo (sin los canales que no se siguen).
    pub fn chats(&self) -> Result<Vec<ChatSummary>, AlmacenError> {
        Ok(self.todos_los_chats()?.into_iter().filter(|c| !c.not_joined).collect())
    }

    /// Olvida los canales que se vieron sin seguirlos.
    pub fn olvidar_sin_seguir(&mut self) -> Result<(), AlmacenError> {
        for c in self.todos_los_chats()?.into_iter().filter(|c| c.not_joined) {
            self.quitar_chat(&c.id)?;
        }
        Ok(())
    }

    fn todos_los_chats(&self) -> Result<Vec<ChatSummary>, AlmacenError> {
        let mut sentencia = self.db.prepare_cached(
            "SELECT id, titulo, tipo, no_leidos, ultimo_mensaje, ultima_actividad, cifrado, silenciado, miembros,
                 solo_lectura, sin_seguir, son_comentarios, foto
             FROM chats
             ORDER BY ultima_actividad IS NULL, ultima_actividad DESC, titulo",
        )?;
        let filas = sentencia.query_map([], |f| {
            Ok(ChatSummary {
                id: f.get(0)?,
                title: f.get(1)?,
                kind: texto_a_tipo(&f.get::<_, String>(2)?),
                unread: f.get(3)?,
                last_message: f.get(4)?,
                last_activity: f.get(5)?,
                encryption: f.get::<_, Option<String>>(6)?.as_deref().and_then(texto_a_cifrado),
                muted: f.get(7)?,
                members: f.get(8)?,
                read_only: f.get(9)?,
                not_joined: f.get(10)?,
                comments: f.get(11)?,
                photo: f.get(12)?,
            })
        })?;
        Ok(filas.collect::<Result<_, _>>()?)
    }

    /// Un mensaje recibido más sin leer.
    pub fn sumar_no_leido(&self, chat: &str) -> Result<(), AlmacenError> {
        self.db.execute("UPDATE chats SET no_leidos = no_leidos + 1 WHERE id = ?1", [chat])?;
        Ok(())
    }

    pub fn chat(&self, id: &str) -> Result<Option<ChatSummary>, AlmacenError> {
        Ok(self.todos_los_chats()?.into_iter().find(|c| c.id == id))
    }

    /// ¿Hay algún mensaje guardado del chat?
    pub fn ajuste(&self, clave: &str) -> Result<Option<String>, AlmacenError> {
        Ok(self.db.query_row("SELECT valor FROM ajustes WHERE clave = ?1", [clave], |f| f.get(0)).optional()?)
    }

    /// La deja como si la hubiera cambiado una versión más nueva de Zumby (pruebas de la vuelta atrás).
    #[doc(hidden)]
    pub fn como_de_otra_version(&self, version: i64) -> Result<(), AlmacenError> {
        Ok(self.db.pragma_update(None, "user_version", version)?)
    }

    pub fn poner_ajuste(&self, clave: &str, valor: &str) -> Result<(), AlmacenError> {
        self.db.execute("INSERT OR REPLACE INTO ajustes (clave, valor) VALUES (?1, ?2)", [clave, valor])?;
        Ok(())
    }

    /// Quita todos los mensajes guardados (los chats, sus no leídos y borradores se quedan).
    /// Devuelve cuántos había.
    pub fn vaciar_mensajes(&mut self) -> Result<usize, AlmacenError> {
        let tx = self.db.transaction()?;
        let cuantos = tx.execute("DELETE FROM mensajes", [])?;
        tx.execute("DELETE FROM huecos", [])?;
        tx.execute("INSERT INTO mensajes_fts (mensajes_fts) VALUES ('rebuild')", [])?;
        tx.commit()?;
        Ok(cuantos)
    }

    /// Marca que faltan los mensajes anteriores a `antes` (ver la tabla `huecos`).
    pub fn poner_hueco(&self, chat: &str, antes: &str) -> Result<(), AlmacenError> {
        self.db.execute("INSERT OR IGNORE INTO huecos (chat, antes) VALUES (?1, ?2)", [chat, antes])?;
        Ok(())
    }

    pub fn quitar_hueco(&self, chat: &str, antes: &str) -> Result<(), AlmacenError> {
        self.db.execute("DELETE FROM huecos WHERE chat = ?1 AND antes = ?2", [chat, antes])?;
        Ok(())
    }

    pub fn es_hueco(&self, chat: &str, antes: &str) -> Result<bool, AlmacenError> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM huecos WHERE chat = ?1 AND antes = ?2", [chat, antes], |_| Ok(()))
            .optional()?
            .is_some())
    }

    fn huecos(&self, chat: &str) -> Result<std::collections::HashSet<String>, AlmacenError> {
        let mut s = self.db.prepare_cached("SELECT antes FROM huecos WHERE chat = ?1")?;
        let filas = s.query_map([chat], |f| f.get::<_, String>(0))?;
        Ok(filas.collect::<Result<_, _>>()?)
    }

    pub fn tiene_mensajes(&self, chat: &str) -> Result<bool, AlmacenError> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM mensajes WHERE chat = ?1 LIMIT 1", [chat], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn marcar_leido(&self, chat: &str) -> Result<(), AlmacenError> {
        self.db.execute("UPDATE chats SET no_leidos = 0 WHERE id = ?1", [chat])?;
        Ok(())
    }

    /// Guarda el borrador de un chat (`None` o vacío lo borra).
    pub fn guardar_borrador(&self, chat: &str, texto: Option<&str>) -> Result<(), AlmacenError> {
        let texto = texto.filter(|t| !t.is_empty());
        self.db.execute("UPDATE chats SET borrador = ?2 WHERE id = ?1", params![chat, texto])?;
        Ok(())
    }

    pub fn borrador(&self, chat: &str) -> Result<Option<String>, AlmacenError> {
        let borrador =
            self.db.query_row("SELECT borrador FROM chats WHERE id = ?1", [chat], |f| f.get(0)).optional()?;
        Ok(borrador.flatten())
    }

    // ───────────────────────────── Mensajes ─────────────────────────────

    /// Guarda un mensaje. Si ya estaba (mismo chat e id), lo actualiza sin cambiar su orden.
    /// Si es el más reciente del chat, actualiza la vista previa y la fecha del chat.
    pub fn guardar_mensaje(&mut self, m: &ChatMessage) -> Result<Guardado, AlmacenError> {
        let tx = self.db.transaction()?;
        let guardado = guardar_en(&tx, m)?;
        tx.commit()?;
        Ok(guardado)
    }

    /// Guarda muchos mensajes en una sola transacción (sincronización del historial). Devuelve
    /// cuántos eran nuevos.
    pub fn guardar_mensajes(&mut self, mensajes: &[ChatMessage]) -> Result<usize, AlmacenError> {
        let tx = self.db.transaction()?;
        let mut nuevos = 0;
        for m in mensajes {
            if guardar_en(&tx, m)? == Guardado::Nuevo {
                nuevos += 1;
            }
        }
        tx.commit()?;
        Ok(nuevos)
    }

    /// Cambia el contenido de un mensaje editado. Devuelve `false` si no estaba guardado.
    pub fn editar_mensaje(
        &self,
        chat: &str,
        id: &str,
        contenido: Option<&MessageContent>,
        fecha_edicion: Option<i64>,
    ) -> Result<bool, AlmacenError> {
        let cambiados = self.db.execute(
            "UPDATE mensajes SET contenido = coalesce(?3, contenido), texto = coalesce(?4, texto),
                                 editado = coalesce(?5, editado)
             WHERE chat = ?1 AND id = ?2 AND NOT borrado",
            params![
                chat,
                id,
                contenido.map(serde_json::to_string).transpose()?,
                contenido.map(MessageContent::text),
                fecha_edicion
            ],
        )?;
        Ok(cambiados > 0)
    }

    /// Marca un mensaje como borrado: se queda en su sitio ("Se eliminó este mensaje"), pero se
    /// olvida su contenido y deja de salir en las búsquedas.
    pub fn borrar_mensaje(&self, chat: &str, id: &str) -> Result<bool, AlmacenError> {
        let vacio = serde_json::to_string(&MessageContent::Unsupported { description: String::new() })?;
        let cambiados = self.db.execute(
            "UPDATE mensajes SET borrado = 1, texto = '', contenido = ?3 WHERE chat = ?1 AND id = ?2",
            params![chat, id, vacio],
        )?;
        if cambiados > 0 {
            self.rehacer_vista_previa(chat)?;
        }
        Ok(cambiados > 0)
    }

    /// Quita mensajes de la base (borrados solo para ti: no queda ni la línea). Devuelve cuántos.
    pub fn quitar_mensajes(&mut self, chat: &str, ids: &[String]) -> Result<usize, AlmacenError> {
        let tx = self.db.transaction()?;
        let mut quitados = 0;
        for id in ids {
            quitados += tx.execute("DELETE FROM mensajes WHERE chat = ?1 AND id = ?2", params![chat, id])?;
            tx.execute("DELETE FROM huecos WHERE chat = ?1 AND antes = ?2", params![chat, id])?;
        }
        tx.commit()?;
        if quitados > 0 {
            self.rehacer_vista_previa(chat)?;
        }
        Ok(quitados)
    }

    /// La vista previa del chat vuelve a ser la de su último mensaje guardado (tras borrar o
    /// quitar el que había).
    fn rehacer_vista_previa(&self, chat: &str) -> Result<(), AlmacenError> {
        let ultimo: Option<(String, bool)> = self
            .db
            .query_row(
                &format!("SELECT contenido, borrado FROM mensajes WHERE chat = ?1 {DEL_MAS_NUEVO} LIMIT 1"),
                [chat],
                |f| Ok((f.get(0)?, f.get(1)?)),
            )
            .optional()?;
        let Some((contenido, borrado)) = ultimo else { return Ok(()) };
        let vista = if borrado {
            "Se eliminó este mensaje".to_string()
        } else {
            vista_previa(&serde_json::from_str(&contenido)?)
        };
        self.db.execute("UPDATE chats SET ultimo_mensaje = ?2 WHERE id = ?1", params![chat, vista])?;
        Ok(())
    }

    /// Un mensaje guardado (p. ej. al que responde otro).
    pub fn mensaje(&self, chat: &str, id: &str) -> Result<Option<MensajeGuardado>, AlmacenError> {
        let fila = self
            .db
            .prepare_cached(&format!("SELECT {COLUMNAS} FROM mensajes WHERE chat = ?1 AND id = ?2"))?
            .query_row(params![chat, id], leer_mensaje)
            .optional()?;
        fila.map(Fila::convertir).transpose()
    }

    /// Cambia las reacciones de un mensaje. Devuelve `false` si no estaba o ya eran esas.
    pub fn poner_reacciones(&self, chat: &str, id: &str, reacciones: &[Reaction]) -> Result<bool, AlmacenError> {
        let cambiados = self.db.execute(
            "UPDATE mensajes SET reacciones = ?3 WHERE chat = ?1 AND id = ?2 AND reacciones IS NOT ?3",
            params![chat, id, lista_json(reacciones)?],
        )?;
        Ok(cambiados > 0)
    }

    /// Cambia las visualizaciones de una publicación. Solo suben: un dato atrasado (la respuesta a
    /// `view_messages` puede llegar después de un cambio en directo) no pisa al bueno. Devuelve
    /// `false` si no cambia nada.
    pub fn poner_vistas(&self, chat: &str, id: &str, vistas: u32) -> Result<bool, AlmacenError> {
        let cambiados = self.db.execute(
            "UPDATE mensajes SET vistas = ?3 WHERE chat = ?1 AND id = ?2 AND coalesce(vistas, 0) < ?3",
            params![chat, id, vistas],
        )?;
        Ok(cambiados > 0)
    }

    /// Cambia cuántos comentarios tiene una publicación. Devuelve `false` si no cambia nada.
    pub fn poner_comentarios(&self, chat: &str, id: &str, comentarios: u32) -> Result<bool, AlmacenError> {
        let cambiados = self.db.execute(
            "UPDATE mensajes SET comentarios = ?3 WHERE chat = ?1 AND id = ?2 AND comentarios IS NOT ?3",
            params![chat, id, comentarios],
        )?;
        Ok(cambiados > 0)
    }

    /// Saca un chat de la lista sin borrar lo guardado (se olvida al volver a arrancar, como los
    /// que se ven sin seguirlos). Devuelve `false` si no estaba.
    pub fn sacar_de_la_lista(&self, chat: &str) -> Result<bool, AlmacenError> {
        let cambiados = self
            .db
            .execute("UPDATE chats SET sin_seguir = 1, no_leidos = 0 WHERE id = ?1 AND sin_seguir = 0", [chat])?;
        Ok(cambiados > 0)
    }

    /// Los ids de los chats de la lista.
    pub fn ids_en_la_lista(&self) -> Result<Vec<String>, AlmacenError> {
        let mut sentencia = self.db.prepare_cached("SELECT id FROM chats WHERE sin_seguir = 0")?;
        let ids = sentencia.query_map([], |f| f.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Quita un chat con todos sus mensajes (al dejar de seguir un canal).
    pub fn quitar_chat(&mut self, chat: &str) -> Result<(), AlmacenError> {
        let tx = self.db.transaction()?;
        for sql in [
            "DELETE FROM mensajes WHERE chat = ?1",
            "DELETE FROM huecos WHERE chat = ?1",
            "DELETE FROM chats WHERE id = ?1",
        ] {
            tx.execute(sql, [chat])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Cambia los botones de un mensaje de un bot. Devuelve `false` si no estaba o ya eran esos.
    pub fn poner_botones(&self, chat: &str, id: &str, botones: &[Vec<BotButton>]) -> Result<bool, AlmacenError> {
        let cambiados = self.db.execute(
            "UPDATE mensajes SET botones = ?3 WHERE chat = ?1 AND id = ?2 AND botones IS NOT ?3",
            params![chat, id, lista_json(botones)?],
        )?;
        Ok(cambiados > 0)
    }

    /// Un mensaje propio pasa a `estado` (entregado o leído) y, con `hasta`, también los propios
    /// anteriores. Solo avanza, y solo en los que tienen estado (el servicio lo da). Devuelve los
    /// ids que han cambiado.
    pub fn confirmar(
        &self,
        chat: &str,
        id: &str,
        estado: MessageStatus,
        hasta: bool,
    ) -> Result<Vec<String>, AlmacenError> {
        let condicion = if hasta {
            &format!("({CLAVE_ORDEN}) <= (SELECT {CLAVE_ORDEN} FROM mensajes WHERE chat = ?1 AND id = ?2)")
        } else {
            "id = ?2"
        };
        let mut s = self.db.prepare_cached(&format!(
            "UPDATE mensajes SET estado = ?3
             WHERE chat = ?1 AND propio AND estado IS NOT NULL AND estado < ?3 AND {condicion}
             RETURNING id"
        ))?;
        let ids = s.query_map(params![chat, id, estado.numero()], |f| f.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Una página del historial: los `limite` mensajes anteriores a `antes` (o los últimos si es
    /// `None`), **en orden cronológico** (el más antiguo primero). Si `antes` no está guardado,
    /// la página sale vacía.
    ///
    /// **No cruza un hueco:** la página acaba en el mensaje marcado (sin lo de detrás) y, si
    /// `antes` es el marcado, sale vacía. Así, quien lee ve una página corta y pide lo que falta
    /// al módulo con `before` = el primer mensaje que tiene, que es el del hueco.
    pub fn historial(
        &self,
        chat: &str,
        antes: Option<&str>,
        limite: u32,
    ) -> Result<Vec<MensajeGuardado>, AlmacenError> {
        let mut filas = match antes {
            None => {
                let mut s = self.db.prepare_cached(&format!(
                    "SELECT {COLUMNAS} FROM mensajes WHERE chat = ?1 {DEL_MAS_NUEVO} LIMIT ?2"
                ))?;
                s.query_map(params![chat, limite], leer_mensaje)?.collect::<Result<Vec<_>, _>>()?
            }
            Some(antes) => {
                let mut s = self.db.prepare_cached(&format!(
                    "SELECT {COLUMNAS} FROM mensajes
                     WHERE chat = ?1
                       AND fecha <= (SELECT fecha FROM mensajes WHERE chat = ?1 AND id = ?2)
                       AND ({CLAVE_ORDEN}) < (SELECT {CLAVE_ORDEN} FROM mensajes WHERE chat = ?1 AND id = ?2)
                     {DEL_MAS_NUEVO} LIMIT ?3"
                ))?;
                s.query_map(params![chat, antes, limite], leer_mensaje)?.collect::<Result<Vec<_>, _>>()?
            }
        };
        let huecos = self.huecos(chat)?;
        if !huecos.is_empty() {
            if antes.is_some_and(|a| huecos.contains(a)) {
                return Ok(Vec::new());
            }
            // Las filas van de la más nueva a la más antigua: se corta tras la del hueco.
            if let Some(i) = filas.iter().position(|f| huecos.contains(&f.mensaje.id)) {
                filas.truncate(i + 1);
            }
        }
        filas.reverse();
        filas.into_iter().map(|f| f.convertir()).collect()
    }

    /// Los `limite` mensajes que van detrás de `id`, en orden cronológico, y si ahí se corta: **no
    /// cruza un hueco**, así que lo siguiente hay que pedírselo al módulo. Sin corte y con menos de
    /// `limite`, se ha llegado al final del chat.
    pub fn posteriores(&self, chat: &str, id: &str, limite: u32) -> Result<(Vec<MensajeGuardado>, bool), AlmacenError> {
        let mut s = self.db.prepare_cached(&format!(
            "SELECT {COLUMNAS} FROM mensajes
             WHERE chat = ?1
               AND fecha >= (SELECT fecha FROM mensajes WHERE chat = ?1 AND id = ?2)
               AND ({CLAVE_ORDEN}) > (SELECT {CLAVE_ORDEN} FROM mensajes WHERE chat = ?1 AND id = ?2)
             ORDER BY {CLAVE_ORDEN} LIMIT ?3"
        ))?;
        let mut filas = s.query_map(params![chat, id, limite], leer_mensaje)?.collect::<Result<Vec<_>, _>>()?;
        let huecos = self.huecos(chat)?;
        let corte = filas.iter().position(|f| huecos.contains(&f.mensaje.id));
        if let Some(i) = corte {
            filas.truncate(i);
        }
        Ok((filas.into_iter().map(|f| f.convertir()).collect::<Result<_, _>>()?, corte.is_some()))
    }

    /// Guarda un trozo del historial (seguido y en orden) que puede no enlazar con lo que ya había:
    /// marca los huecos que quedan por delante y por detrás, y quita los que rellena.
    pub fn guardar_tramo(&mut self, chat: &str, mensajes: &[ChatMessage]) -> Result<(), AlmacenError> {
        let (Some(primero), Some(ultimo)) = (mensajes.first(), mensajes.last()) else { return Ok(()) };
        let estaba = |a: &Self, id: &str| a.mensaje(chat, id).map(|m| m.is_some());
        let (estaba_primero, estaba_ultimo) = (estaba(self, &primero.id)?, estaba(self, &ultimo.id)?);
        self.guardar_mensajes(mensajes)?;
        for m in &mensajes[1..] {
            self.quitar_hueco(chat, &m.id)?;
        }
        if !estaba_primero {
            self.poner_hueco(chat, &primero.id)?;
        }
        if !estaba_ultimo {
            let siguiente: Option<String> = self
                .db
                .query_row(
                    &format!(
                        "SELECT id FROM mensajes
                         WHERE chat = ?1
                           AND ({CLAVE_ORDEN}) > (SELECT {CLAVE_ORDEN} FROM mensajes WHERE chat = ?1 AND id = ?2)
                         ORDER BY {CLAVE_ORDEN} LIMIT 1"
                    ),
                    [chat, &ultimo.id],
                    |f| f.get(0),
                )
                .optional()?;
            if let Some(s) = siguiente {
                self.poner_hueco(chat, &s)?;
            }
        }
        Ok(())
    }

    /// Busca en todos los chats de la cuenta, o solo en `chat`. Cada palabra cuenta como prefijo
    /// ("caf" encuentra "café"); no distingue mayúsculas ni acentos. Los más recientes primero.
    pub fn buscar(&self, consulta: &str, chat: Option<&str>, limite: u32) -> Result<Vec<Encontrado>, AlmacenError> {
        let Some(expresion) = expresion_fts(consulta) else { return Ok(Vec::new()) };
        let mut s = self.db.prepare_cached(
            "SELECT m.chat, m.id, m.fecha, m.propio, m.nombre_autor, m.texto
             FROM mensajes_fts JOIN mensajes m ON m.orden = mensajes_fts.rowid
             WHERE mensajes_fts MATCH ?1 AND (?3 IS NULL OR m.chat = ?3)
             ORDER BY m.fecha DESC, m.orden DESC LIMIT ?2",
        )?;
        let filas = s.query_map(params![expresion, limite, chat], |f| {
            Ok(Encontrado {
                chat: f.get(0)?,
                id: f.get(1)?,
                fecha: f.get(2)?,
                propio: f.get(3)?,
                autor: f.get(4)?,
                texto: f.get(5)?,
            })
        })?;
        Ok(filas.collect::<Result<_, _>>()?)
    }
}

fn poner_clave(db: &Connection, clave: &Clave) -> Result<(), AlmacenError> {
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\";", clave.hex()))?;
    Ok(())
}

/// Una base SQLite normal empieza por esta cabecera; una de SQLCipher no (va cifrada entera).
fn es_sqlite_sin_cifrar(ruta: &Path) -> bool {
    use std::io::Read;
    let mut cabecera = [0u8; 16];
    std::fs::File::open(ruta).and_then(|mut f| f.read_exact(&mut cabecera)).is_ok() && &cabecera == b"SQLite format 3\0"
}

/// Copia una base sin cifrar a una cifrada (`sqlcipher_export`) y la sustituye.
fn cifrar_base_antigua(ruta: &Path, clave: &Clave) -> Result<(), AlmacenError> {
    let cifrada = ruta.with_extension("cifrando");
    let _ = std::fs::remove_file(&cifrada);
    {
        let db = Connection::open(ruta)?;
        // Vuelca el WAL en la base antes de copiarla.
        db.pragma_update(None, "journal_mode", "DELETE")?;
        db.execute(&format!("ATTACH DATABASE ?1 AS cifrada KEY \"x'{}'\"", clave.hex()), [cifrada.to_string_lossy()])?;
        db.query_row("SELECT sqlcipher_export('cifrada')", [], |_| Ok(()))?;
        let version: i64 = db.pragma_query_value(None, "user_version", |f| f.get(0))?;
        db.execute_batch(&format!("PRAGMA cifrada.user_version = {version}; DETACH DATABASE cifrada;"))?;
    }
    std::fs::rename(&cifrada, ruta)?;
    for sufijo in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{sufijo}", ruta.display()));
    }
    Ok(())
}

/// Guarda un mensaje dentro de una transacción ya abierta.
fn guardar_en(tx: &rusqlite::Transaction, m: &ChatMessage) -> Result<Guardado, AlmacenError> {
    let existia: bool = tx
        .query_row("SELECT 1 FROM mensajes WHERE chat = ?1 AND id = ?2", params![m.chat_id, m.id], |_| Ok(()))
        .optional()?
        .is_some();
    tx.prepare_cached(
        "INSERT INTO mensajes (chat, id, autor, nombre_autor, propio, fecha, editado, respuesta_a,
                               reenviado, contenido, texto, estado, reacciones, botones, vistas, album,
                               comentarios, reenviado_de)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT (chat, id) DO UPDATE SET autor = ?3, nombre_autor = ?4, propio = ?5, fecha = ?6,
             editado = ?7, respuesta_a = ?8, reenviado = ?9, contenido = ?10,
             texto = CASE WHEN borrado THEN '' ELSE ?11 END,
             -- El estado solo avanza (un «leído» que ya llegó no vuelve a «enviado»).
             estado = CASE WHEN ?12 IS NULL THEN estado ELSE max(coalesce(estado, 0), ?12) END,
             reacciones = ?13, botones = ?14, vistas = CASE WHEN ?15 IS NULL THEN vistas ELSE max(coalesce(vistas, 0), ?15) END,
             album = ?16, comentarios = ?17, reenviado_de = ?18",
    )?
    .execute(params![
        m.chat_id,
        m.id,
        m.sender_id,
        m.sender_name,
        m.outgoing,
        m.date,
        m.edit_date,
        m.reply_to,
        m.forwarded,
        serde_json::to_string(&m.content)?,
        m.content.text(),
        m.status.map(MessageStatus::numero),
        lista_json(&m.reactions)?,
        lista_json(&m.buttons)?,
        m.views,
        m.album,
        m.comments,
        m.forwarded_from,
    ])?;
    tx.prepare_cached(
        "UPDATE chats SET ultimo_mensaje = ?2, ultima_actividad = ?3
         WHERE id = ?1 AND coalesce(ultima_actividad, 0) <= ?3",
    )?
    .execute(params![m.chat_id, vista_previa(&m.content), m.date])?;
    Ok(if existia { Guardado::Actualizado } else { Guardado::Nuevo })
}

/// Las reacciones o los botones, en JSON; sin ninguno, NULL.
fn lista_json<T: Serialize>(lista: &[T]) -> Result<Option<String>, AlmacenError> {
    Ok(if lista.is_empty() { None } else { Some(serde_json::to_string(lista)?) })
}

/// Fila leída de la base, antes de convertir el JSON (que puede fallar con otro tipo de error).
struct Fila {
    mensaje: ChatMessage,
    borrado: bool,
    contenido: String,
}

impl Fila {
    fn convertir(mut self) -> Result<MensajeGuardado, AlmacenError> {
        self.mensaje.content = serde_json::from_str(&self.contenido)?;
        Ok(MensajeGuardado { mensaje: self.mensaje, borrado: self.borrado })
    }
}

fn leer_mensaje(f: &rusqlite::Row) -> rusqlite::Result<Fila> {
    Ok(Fila {
        mensaje: ChatMessage {
            id: f.get(0)?,
            chat_id: f.get(1)?,
            sender_id: f.get(2)?,
            sender_name: f.get(3)?,
            outgoing: f.get(4)?,
            date: f.get(5)?,
            edit_date: f.get(6)?,
            reply_to: f.get(7)?,
            forwarded: f.get(8)?,
            forwarded_from: f.get(17)?,
            status: f.get::<_, Option<i64>>(11)?.and_then(MessageStatus::de_numero),
            // Si no se entiende, sin reacciones (no es motivo para perder el mensaje).
            reactions: f.get::<_, Option<String>>(12)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
            views: f.get(14)?,
            album: f.get(15)?,
            comments: f.get(16)?,
            buttons: f.get::<_, Option<String>>(13)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
            content: MessageContent::Unsupported { description: String::new() },
        },
        borrado: f.get(9)?,
        contenido: f.get(10)?,
    })
}

/// Convierte lo que escribe el usuario en una expresión de FTS5 segura: cada palabra entre
/// comillas (así los caracteres especiales no son operadores) y como prefijo.
fn expresion_fts(consulta: &str) -> Option<String> {
    let palabras: Vec<String> = consulta
        .split_whitespace()
        .map(|p| p.replace('"', ""))
        .filter(|p| !p.is_empty())
        .map(|p| format!("\"{p}\"*"))
        .collect();
    (!palabras.is_empty()).then(|| palabras.join(" "))
}

/// Texto corto para la lista de chats.
fn vista_previa(contenido: &MessageContent) -> String {
    let texto = contenido.text();
    let etiqueta = match contenido {
        MessageContent::Text { .. } | MessageContent::Unsupported { .. } => None,
        MessageContent::Photo { .. } => Some("📷 Foto"),
        MessageContent::Video { animation: true, .. } => Some("GIF"),
        MessageContent::Video { .. } => Some("🎬 Vídeo"),
        MessageContent::Voice { .. } => Some("🎤 Nota de voz"),
        MessageContent::Audio { .. } => Some("🎵 Audio"),
        MessageContent::Document { .. } => Some("📄 Documento"),
        MessageContent::Sticker { .. } => Some("Sticker"),
        MessageContent::Poll(_) => Some("📊 Encuesta"),
        MessageContent::Contact { .. } => Some("👤 Contacto"),
    };
    let completo = match (etiqueta, texto.is_empty()) {
        (Some(e), true) => e.to_string(),
        (Some(e), false) => format!("{e}: {texto}"),
        (None, _) => texto.to_string(),
    };
    completo.chars().take(100).collect()
}

fn cifrado_a_texto(cifrado: Encryption) -> &'static str {
    match cifrado {
        Encryption::EndToEnd => "e2e",
        Encryption::ClientServer => "servidor",
    }
}

fn texto_a_cifrado(texto: &str) -> Option<Encryption> {
    match texto {
        "e2e" => Some(Encryption::EndToEnd),
        "servidor" => Some(Encryption::ClientServer),
        _ => None,
    }
}

fn tipo_a_texto(tipo: ChatKind) -> &'static str {
    match tipo {
        ChatKind::Direct => "direct",
        ChatKind::Group => "group",
        ChatKind::Channel => "channel",
        ChatKind::Bot => "bot",
    }
}

fn texto_a_tipo(texto: &str) -> ChatKind {
    match texto {
        "group" => ChatKind::Group,
        "channel" => ChatKind::Channel,
        "bot" => ChatKind::Bot,
        _ => ChatKind::Direct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zumby_protocol::ButtonAction;
    use zumby_protocol::{FormattedText, MediaFile};

    fn texto(chat: &str, id: &str, fecha: i64, t: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            chat_id: chat.into(),
            sender_id: "ana".into(),
            sender_name: Some("Ana García".into()),
            outgoing: false,
            date: fecha,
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
            content: MessageContent::plain_text(FormattedText { text: t.into(), entities: vec![] }),
        }
    }

    fn chat(id: &str, titulo: &str) -> ChatSummary {
        ChatSummary {
            id: id.into(),
            title: titulo.into(),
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
        }
    }

    fn ids(pagina: &[MensajeGuardado]) -> Vec<&str> {
        pagina.iter().map(|m| m.mensaje.id.as_str()).collect()
    }

    #[test]
    fn vaciar_los_mensajes_deja_los_chats() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_chats(&[chat("1", "Ana")]).unwrap();
        a.guardar_borrador("1", Some("hola")).unwrap();
        a.guardar_mensajes(&[texto("1", "10", 100, "café"), texto("1", "11", 101, "té")]).unwrap();
        assert_eq!(a.ajuste("prueba").unwrap(), None);
        a.poner_ajuste("prueba", "1").unwrap();
        assert_eq!(a.ajuste("prueba").unwrap().as_deref(), Some("1"));

        assert_eq!(a.vaciar_mensajes().unwrap(), 2);
        assert!(!a.tiene_mensajes("1").unwrap());
        assert!(a.buscar("café", None, 10).unwrap().is_empty(), "el buscador también se vacía");
        assert_eq!(a.chat("1").unwrap().unwrap().title, "Ana");
        assert_eq!(a.borrador("1").unwrap().as_deref(), Some("hola"));
        // Vuelven a entrar como nuevos.
        a.guardar_mensajes(&[texto("1", "10", 100, "café")]).unwrap();
        assert_eq!(a.buscar("café", None, 10).unwrap().len(), 1);
    }

    #[test]
    fn la_foto_se_guarda_y_se_puede_quitar() {
        let mut a = Almacen::en_memoria().unwrap();
        let mut c = chat("1", "Ana");
        c.photo = Some("r:abc".into());
        a.guardar_chats(&[c]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().photo.as_deref(), Some("r:abc"));
        // Se ha quitado la foto: vuelven las iniciales.
        a.guardar_chats(&[chat("1", "Ana")]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().photo, None);
    }

    #[test]
    fn el_cifrado_se_guarda_y_no_se_pierde() {
        let mut a = Almacen::en_memoria().unwrap();
        let mut c = chat("1", "Ana");
        c.encryption = Some(Encryption::EndToEnd);
        a.guardar_chats(&[c]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().encryption, Some(Encryption::EndToEnd));
        // Un aviso sin el dato no borra lo que se sabía.
        a.guardar_chats(&[chat("1", "Ana")]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().encryption, Some(Encryption::EndToEnd));
        let mut c = chat("1", "Ana");
        c.encryption = Some(Encryption::ClientServer);
        a.guardar_chats(&[c]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().encryption, Some(Encryption::ClientServer));
        assert!(!a.chat("1").unwrap().unwrap().muted);
        let mut c = chat("1", "Ana");
        c.muted = true;
        a.guardar_chats(&[c]).unwrap();
        assert!(a.chat("1").unwrap().unwrap().muted);
        // Participantes: se guardan y un aviso sin el dato no los borra.
        let mut c = chat("1", "Ana");
        c.members = Some(73);
        a.guardar_chats(&[c]).unwrap();
        a.guardar_chats(&[chat("1", "Ana")]).unwrap();
        assert_eq!(a.chat("1").unwrap().unwrap().members, Some(73));
        let mut c = chat("1", "Ana");
        c.read_only = true;
        a.guardar_chats(&[c]).unwrap();
        assert!(a.chat("1").unwrap().unwrap().read_only);
    }

    #[test]
    fn historial_por_paginas_en_orden() {
        let mut a = Almacen::en_memoria().unwrap();
        for i in 1..=10 {
            a.guardar_mensaje(&texto("1", &i.to_string(), 1000 + i, "hola")).unwrap();
        }
        let ultimos = a.historial("1", None, 4).unwrap();
        assert_eq!(ids(&ultimos), ["7", "8", "9", "10"]);
        let anteriores = a.historial("1", Some("7"), 4).unwrap();
        assert_eq!(ids(&anteriores), ["3", "4", "5", "6"]);
        assert_eq!(ids(&a.historial("1", Some("3"), 4).unwrap()), ["1", "2"]);
        assert!(a.historial("1", Some("1"), 4).unwrap().is_empty());
        assert!(a.historial("1", Some("no-existe"), 4).unwrap().is_empty());
        assert!(a.historial("otro", None, 4).unwrap().is_empty());
    }

    #[test]
    fn un_album_partido_entre_dos_paginas_queda_en_orden() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_chats(&[chat("1", "Canal")]).unwrap();
        let foto = |id: &str| ChatMessage { album: Some("a".into()), ..texto("1", id, 100, id) };
        // Primero la página más nueva (id 9 y 10) y después la anterior.
        a.guardar_mensajes(&[foto("9"), foto("10")]).unwrap();
        a.guardar_mensajes(&[foto("7"), foto("8")]).unwrap();
        let ids = |h: Vec<MensajeGuardado>| h.into_iter().map(|g| g.mensaje.id).collect::<Vec<_>>();
        assert_eq!(ids(a.historial("1", None, 10).unwrap()), ["7", "8", "9", "10"]);
        assert_eq!(ids(a.historial("1", Some("9"), 10).unwrap()), ["7", "8"]);
        assert_eq!(a.mensaje("1", "7").unwrap().unwrap().mensaje.album.as_deref(), Some("a"));
    }

    #[test]
    fn canales_que_no_se_siguen() {
        let mut a = Almacen::en_memoria().unwrap();
        let sin_seguir = ChatSummary { not_joined: true, ..chat("2", "Canal") };
        a.guardar_chats(&[chat("1", "Ana"), sin_seguir.clone(), ChatSummary { id: "3".into(), ..sin_seguir }]).unwrap();
        a.guardar_mensaje(&texto("2", "9", 100, "hola")).unwrap();
        let ids = |a: &Almacen| a.chats().unwrap().into_iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids(&a), ["1"]);
        assert!(a.chat("2").unwrap().unwrap().not_joined);
        // Al seguirlo sale en la lista; el otro se olvida, con sus mensajes.
        a.guardar_chats(&[chat("3", "Canal")]).unwrap();
        a.olvidar_sin_seguir().unwrap();
        assert_eq!(ids(&a).len(), 2);
        assert!(a.chat("2").unwrap().is_none() && a.mensaje("2", "9").unwrap().is_none());
    }

    #[test]
    fn vistas_y_quitar_un_chat() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_chats(&[chat("1", "Canal"), chat("2", "Otro")]).unwrap();
        a.guardar_mensaje(&ChatMessage { views: Some(10), ..texto("1", "1", 100, "noticia") }).unwrap();
        a.guardar_mensaje(&texto("2", "1", 100, "noticia aparte")).unwrap();
        let vistas = |a: &Almacen| a.mensaje("1", "1").unwrap().unwrap().mensaje.views;
        assert!(!a.poner_vistas("1", "1", 10).unwrap());
        assert!(a.poner_vistas("1", "1", 12).unwrap());
        assert!(!a.poner_vistas("1", "1", 11).unwrap());
        // Al volver a guardarlo sin el dato no se pierde.
        a.guardar_mensaje(&texto("1", "1", 100, "noticia")).unwrap();
        assert_eq!(vistas(&a), Some(12));

        a.quitar_chat("1").unwrap();
        assert!(a.chat("1").unwrap().is_none() && a.mensaje("1", "1").unwrap().is_none());
        assert_eq!(a.buscar("noticia", None, 10).unwrap().len(), 1);
    }

    #[test]
    fn botones_de_un_bot() {
        let mut a = Almacen::en_memoria().unwrap();
        let b = |t: &str| vec![vec![BotButton { text: t.into(), action: ButtonAction::Callback }]];
        a.guardar_mensaje(&ChatMessage { buttons: b("Ver"), ..texto("1", "1", 10, "hola") }).unwrap();
        let botones = || a.mensaje("1", "1").unwrap().unwrap().mensaje.buttons;
        assert_eq!(botones(), b("Ver"));
        assert!(!a.poner_botones("1", "1", &b("Ver")).unwrap());
        assert!(a.poner_botones("1", "1", &[]).unwrap());
        assert!(botones().is_empty());
    }

    #[test]
    fn reacciones_de_un_mensaje() {
        let mut a = Almacen::en_memoria().unwrap();
        let r = |emoji: &str, count: u32, chosen: bool| Reaction { emoji: emoji.into(), count, chosen };
        let con = ChatMessage { reactions: vec![r("👍", 2, false)], ..texto("1", "1", 10, "hola") };
        a.guardar_mensaje(&con).unwrap();
        assert_eq!(a.mensaje("1", "1").unwrap().unwrap().mensaje.reactions, [r("👍", 2, false)]);
        // Solo dice que ha cambiado si cambia.
        assert!(!a.poner_reacciones("1", "1", &[r("👍", 2, false)]).unwrap());
        assert!(a.poner_reacciones("1", "1", &[r("👍", 3, true), r("🔥", 1, false)]).unwrap());
        assert_eq!(a.mensaje("1", "1").unwrap().unwrap().mensaje.reactions.len(), 2);
        assert!(a.poner_reacciones("1", "1", &[]).unwrap());
        assert!(a.mensaje("1", "1").unwrap().unwrap().mensaje.reactions.is_empty());
        assert!(!a.poner_reacciones("1", "99", &[]).unwrap());
    }

    #[test]
    fn quitar_y_borrar_rehacen_la_vista_previa() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_chats(&[chat("1", "Ana")]).unwrap();
        a.guardar_mensajes(&[texto("1", "1", 10, "primero"), texto("1", "2", 20, "segundo")]).unwrap();
        let vista = |a: &Almacen| a.chat("1").unwrap().unwrap().last_message;
        assert_eq!(vista(&a).as_deref(), Some("segundo"));
        assert_eq!(a.quitar_mensajes("1", &["2".into()]).unwrap(), 1);
        assert!(a.mensaje("1", "2").unwrap().is_none());
        assert_eq!(vista(&a).as_deref(), Some("primero"));
        assert!(a.buscar("segundo", None, 10).unwrap().is_empty());
        a.borrar_mensaje("1", "1").unwrap();
        assert_eq!(vista(&a).as_deref(), Some("Se eliminó este mensaje"));
    }

    #[test]
    fn estados_de_los_mensajes_propios() {
        let mut a = Almacen::en_memoria().unwrap();
        let propio = |id: &str, fecha: i64, estado: Option<MessageStatus>| ChatMessage {
            outgoing: true,
            status: estado,
            ..texto("1", id, fecha, "hola")
        };
        a.guardar_mensajes(&[
            propio("1", 10, Some(MessageStatus::Read)),
            propio("2", 20, Some(MessageStatus::Sent)),
            texto("1", "3", 30, "de Ana"),
            propio("4", 40, Some(MessageStatus::Sent)),
            propio("5", 50, None),
            propio("6", 60, Some(MessageStatus::Sent)),
        ])
        .unwrap();
        let estado = |a: &Almacen, id: &str| a.mensaje("1", id).unwrap().unwrap().mensaje.status;

        // Leído hasta el 5: cambian el 2 y el 4 (el 1 ya lo estaba; el 3 es de Ana; el 5 no
        // tiene estado), no el 6.
        let mut cambiados = a.confirmar("1", "5", MessageStatus::Read, true).unwrap();
        cambiados.sort();
        assert_eq!(cambiados, ["2", "4"]);
        assert_eq!(estado(&a, "6"), Some(MessageStatus::Sent));
        assert_eq!(estado(&a, "3"), None);

        // Solo avanza: ni un «entregado» tardío ni volver a guardarlo como enviado lo cambian.
        assert!(a.confirmar("1", "4", MessageStatus::Delivered, false).unwrap().is_empty());
        a.guardar_mensaje(&propio("4", 40, Some(MessageStatus::Sent))).unwrap();
        assert_eq!(estado(&a, "4"), Some(MessageStatus::Read));
        assert_eq!(a.confirmar("1", "6", MessageStatus::Delivered, false).unwrap(), ["6"]);
        assert!(a.mensaje("1", "99").unwrap().is_none());
    }

    #[test]
    fn un_trozo_antiguo_deja_huecos_a_los_dos_lados() {
        let mut a = Almacen::en_memoria().unwrap();
        let tramo = |de: i64, a: i64| -> Vec<ChatMessage> {
            (de..=a).map(|i| texto("1", &i.to_string(), i * 10, "hola")).collect()
        };
        let ids = |v: &[MensajeGuardado]| -> Vec<i64> { v.iter().map(|m| m.mensaje.id.parse().unwrap()).collect() };
        a.guardar_mensajes(&tramo(91, 100)).unwrap();
        a.guardar_tramo("1", &tramo(41, 50)).unwrap();
        // Ni hacia delante ni hacia atrás se cruza lo que falta.
        let (v, corte) = a.posteriores("1", "45", 50).unwrap();
        assert_eq!((ids(&v), corte), ((46..=50).collect(), true));
        assert_eq!(ids(&a.historial("1", Some("95"), 50).unwrap()), (91..=94).collect::<Vec<_>>());
        assert_eq!(ids(&a.historial("1", Some("45"), 50).unwrap()), (41..=44).collect::<Vec<_>>());
        // Otro que enlaza por detrás, y otro que llega hasta lo reciente.
        a.guardar_tramo("1", &tramo(48, 70)).unwrap();
        let (v, corte) = a.posteriores("1", "45", 50).unwrap();
        assert_eq!((ids(&v), corte), ((46..=70).collect(), true));
        a.guardar_tramo("1", &tramo(65, 93)).unwrap();
        let (v, corte) = a.posteriores("1", "45", 100).unwrap();
        assert_eq!((ids(&v), corte), ((46..=100).collect(), false));
        assert_eq!(ids(&a.historial("1", None, 100).unwrap()), (41..=100).collect::<Vec<_>>());
        assert!(a.es_hueco("1", "41").unwrap(), "lo de antes sigue faltando");
    }

    #[test]
    fn el_historial_no_cruza_un_hueco() {
        let mut a = Almacen::en_memoria().unwrap();
        for i in 1..=10 {
            a.guardar_mensaje(&texto("1", &i.to_string(), 1000 + i, "hola")).unwrap();
        }
        // Faltan los anteriores al 7 (aunque del 1 al 6 estén guardados).
        a.poner_hueco("1", "7").unwrap();
        assert!(a.es_hueco("1", "7").unwrap() && !a.es_hueco("1", "6").unwrap() && !a.es_hueco("2", "7").unwrap());
        assert_eq!(ids(&a.historial("1", None, 10).unwrap()), ["7", "8", "9", "10"]);
        assert_eq!(ids(&a.historial("1", Some("9"), 10).unwrap()), ["7", "8"]);
        assert!(a.historial("1", Some("7"), 10).unwrap().is_empty());
        // Rellenado: se lee de seguido.
        a.quitar_hueco("1", "7").unwrap();
        assert_eq!(ids(&a.historial("1", Some("7"), 10).unwrap()), ["1", "2", "3", "4", "5", "6"]);
        // Al vaciar los mensajes también se van los huecos.
        a.poner_hueco("1", "3").unwrap();
        a.vaciar_mensajes().unwrap();
        assert!(!a.es_hueco("1", "3").unwrap());
    }

    #[test]
    fn mismo_segundo_se_ordena_por_llegada_y_los_antiguos_por_fecha() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_mensaje(&texto("1", "b", 500, "segundo")).unwrap();
        a.guardar_mensaje(&texto("1", "c", 500, "tercero")).unwrap();
        // Llega después (al cargar historial), pero es más antiguo.
        a.guardar_mensaje(&texto("1", "a", 100, "primero")).unwrap();
        assert_eq!(ids(&a.historial("1", None, 10).unwrap()), ["a", "b", "c"]);
        assert_eq!(ids(&a.historial("1", Some("c"), 10).unwrap()), ["a", "b"]);
    }

    #[test]
    fn guardar_dos_veces_actualiza_sin_duplicar() {
        let mut a = Almacen::en_memoria().unwrap();
        assert_eq!(a.guardar_mensaje(&texto("1", "x", 10, "uno")).unwrap(), Guardado::Nuevo);
        assert_eq!(a.guardar_mensaje(&texto("1", "x", 10, "uno bis")).unwrap(), Guardado::Actualizado);
        let pagina = a.historial("1", None, 10).unwrap();
        assert_eq!(pagina.len(), 1);
        assert_eq!(pagina[0].mensaje.content.text(), "uno bis");
        // El mismo id en otro chat es otro mensaje.
        assert_eq!(a.guardar_mensaje(&texto("2", "x", 10, "otro")).unwrap(), Guardado::Nuevo);
    }

    #[test]
    fn guardar_en_bloque() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_mensaje(&texto("1", "3", 30, "ya estaba")).unwrap();
        let lote: Vec<ChatMessage> = (1..=5).map(|i| texto("1", &i.to_string(), i * 10, "sync")).collect();
        assert_eq!(a.guardar_mensajes(&lote).unwrap(), 4);
        assert_eq!(ids(&a.historial("1", None, 10).unwrap()), ["1", "2", "3", "4", "5"]);
    }

    #[test]
    fn contenido_multimedia_ida_y_vuelta() {
        let mut a = Almacen::en_memoria().unwrap();
        let mut m = texto("1", "v", 10, "");
        m.content = MessageContent::Voice {
            file: MediaFile { id: "f1".into(), path: Some("media/nota.ogg".into()), ..Default::default() },
            duration: 7,
        };
        a.guardar_mensaje(&m).unwrap();
        assert_eq!(a.historial("1", None, 1).unwrap()[0].mensaje, m);
    }

    #[test]
    fn editar_y_borrar() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_mensaje(&texto("1", "x", 10, "con una errata")).unwrap();
        let nuevo = MessageContent::plain_text(FormattedText { text: "sin errata".into(), entities: vec![] });
        // Sin fecha (llega una vista previa) no queda como editado; con solo la fecha, el
        // contenido no cambia.
        assert!(a.editar_mensaje("1", "x", Some(&nuevo), None).unwrap());
        assert_eq!(a.mensaje("1", "x").unwrap().unwrap().mensaje.edit_date, None);
        assert!(a.editar_mensaje("1", "x", None, Some(20)).unwrap());
        let m = &a.historial("1", None, 1).unwrap()[0];
        assert_eq!((m.mensaje.content.text(), m.mensaje.edit_date), ("sin errata", Some(20)));
        assert_eq!(a.buscar("errata", None, 10).unwrap().len(), 1);

        assert!(a.borrar_mensaje("1", "x").unwrap());
        let m = &a.historial("1", None, 1).unwrap()[0];
        assert!(m.borrado);
        assert_eq!(m.mensaje.content.text(), "");
        assert!(a.buscar("errata", None, 10).unwrap().is_empty(), "lo borrado no se encuentra");
        // Ni aunque el módulo lo vuelva a mandar al sincronizar.
        a.guardar_mensaje(&texto("1", "x", 10, "sin errata")).unwrap();
        assert!(a.buscar("errata", None, 10).unwrap().is_empty());
        assert!(!a.editar_mensaje("1", "no-existe", Some(&nuevo), Some(20)).unwrap());
    }

    #[test]
    fn busqueda_sin_acentos_ni_mayusculas_y_con_prefijo() {
        let mut a = Almacen::en_memoria().unwrap();
        a.guardar_mensaje(&texto("1", "1", 10, "¿Café mañana a las 9?")).unwrap();
        a.guardar_mensaje(&texto("2", "1", 20, "El deploy en PREPRO está OK")).unwrap();
        a.guardar_mensaje(&texto("2", "2", 30, "otra cosa")).unwrap();

        let r = a.buscar("cafe manana", None, 10).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].chat.as_str(), r[0].id.as_str()), ("1", "1"));
        assert_eq!(r[0].texto, "¿Café mañana a las 9?");
        assert_eq!(a.buscar("cafe", Some("2"), 10).unwrap().len(), 0, "en otro chat");
        assert_eq!(a.buscar("cafe", Some("1"), 10).unwrap().len(), 1);
        assert_eq!(a.buscar("prep", None, 10).unwrap().len(), 1);
        assert_eq!(a.buscar("ESTA", None, 10).unwrap().len(), 1);
        // Los caracteres especiales de FTS5 no rompen la consulta.
        assert!(a.buscar("\"OR* (NEAR", None, 10).unwrap().is_empty());
        assert!(a.buscar("   ", None, 10).unwrap().is_empty());
    }

    #[test]
    fn chats_vista_previa_no_leidos_y_borrador() {
        let mut a = Almacen::en_memoria().unwrap();
        let mut ana = chat("1", "Ana García");
        ana.unread = 2;
        a.guardar_chats(&[ana, chat("2", "Marc Puig")]).unwrap();
        a.guardar_mensaje(&texto("2", "1", 50, "Escuchando: Daft Punk")).unwrap();
        a.guardar_mensaje(&texto("1", "1", 100, "¿Café mañana?")).unwrap();
        // Uno más antiguo no cambia la vista previa.
        a.guardar_mensaje(&texto("1", "0", 10, "viejo")).unwrap();

        let chats = a.chats().unwrap();
        assert_eq!(chats[0].title, "Ana García", "el más reciente primero");
        assert_eq!(chats[0].last_message.as_deref(), Some("¿Café mañana?"));
        assert_eq!((chats[0].unread, chats[0].last_activity), (2, Some(100)));

        a.marcar_leido("1").unwrap();
        assert_eq!(a.chats().unwrap()[0].unread, 0);

        a.guardar_borrador("1", Some("te digo")).unwrap();
        // Volver a recibir la lista de chats no pierde el borrador.
        a.guardar_chats(&[chat("1", "Ana García")]).unwrap();
        assert_eq!(a.borrador("1").unwrap().as_deref(), Some("te digo"));
        a.guardar_borrador("1", Some("")).unwrap();
        assert_eq!(a.borrador("1").unwrap(), None);
    }

    #[test]
    fn vista_previa_de_multimedia() {
        let foto = MessageContent::Photo {
            file: MediaFile::default(),
            caption: FormattedText { text: "playa".into(), entities: vec![] },
        };
        assert_eq!(vista_previa(&foto), "📷 Foto: playa");
        assert_eq!(vista_previa(&MessageContent::Voice { file: MediaFile::default(), duration: 3 }), "🎤 Nota de voz");
    }

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let c = std::env::temp_dir().join(format!("zumby-almacen-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&c);
        std::fs::create_dir_all(&c).unwrap();
        c
    }

    #[test]
    fn cifrada_reabre_con_su_clave_y_no_con_otra() {
        let carpeta = carpeta("cifrada");
        let ruta = carpeta.join("cuenta.sqlite");
        let clave = Clave::generar().unwrap();
        {
            let mut a = Almacen::abrir(&ruta, &clave).unwrap();
            a.guardar_mensaje(&texto("1", "1", 10, "mensaje secreto")).unwrap();
        }
        // En el disco no hay nada legible.
        let bytes = std::fs::read(&ruta).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3"));
        assert!(!bytes.windows(15).any(|v| v == b"mensaje secreto"));

        let a = Almacen::abrir(&ruta, &clave).unwrap();
        assert_eq!(a.historial("1", None, 10).unwrap().len(), 1);
        assert_eq!(a.buscar("secreto", None, 10).unwrap().len(), 1, "FTS5 funciona con SQLCipher");
        drop(a);
        assert!(matches!(Almacen::abrir(&ruta, &Clave::generar().unwrap()), Err(AlmacenError::ClaveIncorrecta)));
        std::fs::remove_dir_all(&carpeta).unwrap();
    }

    #[test]
    fn una_base_antigua_sin_cifrar_se_cifra_al_abrir() {
        let carpeta = carpeta("antigua");
        let ruta = carpeta.join("cuenta.sqlite");
        {
            // Como las bases de antes de SQLCipher.
            let mut a = Almacen::preparar(Connection::open(&ruta).unwrap()).unwrap();
            a.guardar_mensaje(&texto("1", "1", 10, "de antes")).unwrap();
        }
        assert!(es_sqlite_sin_cifrar(&ruta));
        let clave = Clave::generar().unwrap();
        let a = Almacen::abrir(&ruta, &clave).unwrap();
        assert_eq!(a.historial("1", None, 10).unwrap()[0].mensaje.content.text(), "de antes");
        assert_eq!(a.buscar("antes", None, 10).unwrap().len(), 1);
        drop(a);
        assert!(!es_sqlite_sin_cifrar(&ruta));
        assert!(!carpeta.join("cuenta.cifrando").exists());
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
