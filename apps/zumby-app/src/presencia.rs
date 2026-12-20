//! Presencia de los contactos (§5): el punto de la lista, la sección «Sin conexión» y el «En
//! línea» / «Visto hace 5 min» de la conversación.
//!
//! La da el módulo con el evento `presence` y no se guarda en la base: al arrancar, hasta que
//! el módulo la manda, es «desconocida» (punto blanco con anillo gris). Telegram da hasta cuándo
//! vale un «en línea» (`expires`); pasado ese momento sin otro aviso, cuenta como desconectado.

use chrono::{Local, TimeZone};
use slint::Color;
use zumby_core::protocolo::PresenceStatus;

/// La presencia tal como está ahora: un «en línea» caducado es «visto» a esa hora.
pub fn efectiva(estado: PresenceStatus, ahora: i64) -> PresenceStatus {
    match estado {
        PresenceStatus::Online { expires: Some(t) } if t <= ahora => PresenceStatus::Offline { last_seen: Some(t) },
        otro => otro,
    }
}

pub fn en_linea(estado: Option<PresenceStatus>, ahora: i64) -> bool {
    matches!(estado.map(|e| efectiva(e, ahora)), Some(PresenceStatus::Online { .. }))
}

/// Se sabe que no está (va a «Sin conexión»). La desconocida no cuenta.
pub fn desconectado(estado: Option<PresenceStatus>, ahora: i64) -> bool {
    matches!(
        estado.map(|e| efectiva(e, ahora)),
        Some(
            PresenceStatus::Offline { .. }
                | PresenceStatus::Recently
                | PresenceStatus::LastWeek
                | PresenceStatus::LastMonth
        )
    )
}

/// Relleno y anillo del punto (§5): verde en línea, gris desconectado y blanco con anillo gris
/// si no se sabe.
pub fn colores(estado: Option<PresenceStatus>, ahora: i64) -> (Color, Color) {
    if en_linea(estado, ahora) {
        (Color::from_rgb_u8(0x2f, 0x9e, 0x44), Color::from_rgb_u8(0x24, 0x7a, 0x35))
    } else if desconectado(estado, ahora) {
        (Color::from_rgb_u8(0xc3, 0xcb, 0xd5), Color::from_rgb_u8(0x9a, 0xa6, 0xb3))
    } else {
        (Color::from_rgb_u8(0xff, 0xff, 0xff), Color::from_rgb_u8(0x9a, 0xa6, 0xb3))
    }
}

/// "En línea", "Visto hace 5 min", "Visto hoy a las 12:40", "Visto recientemente"… Vacío si no
/// se sabe.
pub fn texto(estado: Option<PresenceStatus>, ahora: i64) -> String {
    // TODO(i18n): con Fluent (§9).
    match estado.map(|e| efectiva(e, ahora)) {
        Some(PresenceStatus::Online { .. }) => "En línea".into(),
        Some(PresenceStatus::Offline { last_seen: Some(t) }) => visto(t, ahora),
        Some(PresenceStatus::Offline { last_seen: None }) => "Desconectado".into(),
        Some(PresenceStatus::Recently) => "Visto recientemente".into(),
        Some(PresenceStatus::LastWeek) => "Visto esta semana".into(),
        Some(PresenceStatus::LastMonth) => "Visto este mes".into(),
        Some(PresenceStatus::Unknown) | None => String::new(),
    }
}

fn visto(t: i64, ahora: i64) -> String {
    let hace = ahora - t;
    if hace < 60 {
        return "Visto hace un momento".into();
    }
    if hace < 3600 {
        return format!("Visto hace {} min", hace / 60);
    }
    let (Some(cuando), Some(hoy)) = (Local.timestamp_opt(t, 0).single(), Local.timestamp_opt(ahora, 0).single()) else {
        return "Desconectado".into();
    };
    let hora = cuando.format("%H:%M");
    let (dia, hoy) = (cuando.date_naive(), hoy.date_naive());
    if dia == hoy {
        format!("Visto hoy a las {hora}")
    } else if hoy.pred_opt() == Some(dia) {
        format!("Visto ayer a las {hora}")
    } else {
        format!("Visto el {}", crate::conversacion::fecha_corta(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AHORA: i64 = 1_766_000_000;

    #[test]
    fn en_linea_caduca() {
        let online = PresenceStatus::Online { expires: Some(AHORA + 60) };
        assert!(en_linea(Some(online), AHORA));
        assert_eq!(texto(Some(online), AHORA), "En línea");
        // Pasado `expires` sin otro aviso: desconectado desde entonces.
        assert!(!en_linea(Some(online), AHORA + 61) && desconectado(Some(online), AHORA + 61));
        assert_eq!(texto(Some(online), AHORA + 60 + 5 * 60), "Visto hace 5 min");
        assert!(en_linea(Some(PresenceStatus::Online { expires: None }), AHORA));
    }

    #[test]
    fn textos_y_colores() {
        let visto = |hace| texto(Some(PresenceStatus::Offline { last_seen: Some(AHORA - hace) }), AHORA);
        assert_eq!(visto(20), "Visto hace un momento");
        assert_eq!(visto(42 * 60), "Visto hace 42 min");
        assert!(visto(26 * 3600).starts_with("Visto "), "{}", visto(26 * 3600));
        assert_eq!(texto(Some(PresenceStatus::Recently), AHORA), "Visto recientemente");
        assert_eq!(texto(Some(PresenceStatus::Unknown), AHORA), "");
        assert_eq!(texto(None, AHORA), "");
        // Desconocida: blanco con anillo; desconectado, gris.
        assert_eq!(colores(None, AHORA).0, Color::from_rgb_u8(0xff, 0xff, 0xff));
        assert_eq!(colores(Some(PresenceStatus::LastWeek), AHORA).0, Color::from_rgb_u8(0xc3, 0xcb, 0xd5));
        assert!(!desconectado(Some(PresenceStatus::Unknown), AHORA));
    }
}
