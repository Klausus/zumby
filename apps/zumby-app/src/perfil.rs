//! Tu estado y tu mensaje personal, en los servicios que los admiten (de momento, Telegram).
//!
//! - **En línea**: solo con «Disponible» y mientras usas Zumby (el ratón o el teclado en una de sus
//!   ventanas en el último minuto), como las apps oficiales. Con la app abierta de fondo no: el
//!   móvil deja de avisar mientras se está en línea en otro sitio.
//! - **Mensaje personal**: se cambia en el servicio al terminar de escribirlo, nunca al arrancar.
//!   Si lo cambias en otro dispositivo, cambia también aquí.

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use slint::winit_030::{WinitWindowAccessor, winit::event::WindowEvent};
use zumby_core::protocolo::OwnProfile;

use crate::App;

/// Sin tocar nada este rato, ya no estás en línea.
const INACTIVO: Duration = Duration::from_secs(60);

thread_local! {
    static ULTIMA: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn activo() -> bool {
    ULTIMA.get().is_some_and(|u| u.elapsed() < INACTIVO)
}

/// Lo que pasa en una ventana. `true`: acabas de volver.
pub fn anotar(evento: &WindowEvent) -> bool {
    let uso = matches!(
        evento,
        WindowEvent::KeyboardInput { is_synthetic: false, .. }
            | WindowEvent::Ime(_)
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorMoved { .. }
    );
    if !uso {
        return false;
    }
    let vuelve = !activo();
    ULTIMA.set(Some(Instant::now()));
    vuelve
}

/// Dice a los servicios si estás en línea. Al volver, cada medio minuto y al cambiar el estado.
pub fn poner_en_linea(app: &App) {
    let en_linea = {
        let p = app.prefs();
        p.compartir_estado && p.estado == "disponible" && activo()
    };
    app.nucleo.poner_en_linea(en_linea);
}

/// Se ha terminado de escribir el mensaje personal.
pub fn mensaje_escrito(app: &App) {
    // Al pasar a otra app a medias, no: se espera a que se vuelva y se termine.
    let delante = app.principal.window().with_winit_window(|w| w.has_focus()).unwrap_or(true);
    if delante && app.mensaje_pendiente.replace(false) {
        mandar_mensaje(app);
    }
}

pub fn mandar_mensaje(app: &App) {
    let p = app.prefs();
    if p.compartir_mensaje {
        app.sobre_mi_antes.replace(p.sobre_mi.clone());
        app.nucleo.poner_mensaje_personal(&p.mensaje_personal);
    }
}

/// Lo que ven de ti los demás en una cuenta.
pub fn perfil(app: &App, cuenta: &str, perfil: OwnProfile) {
    match perfil.photo {
        Some(f) => app.fotos_propias.borrow_mut().insert(cuenta.to_string(), f),
        None => app.fotos_propias.borrow_mut().remove(cuenta),
    };
    let foto = app.foto_propia(cuenta);
    for c in app.conversaciones.borrow().values().filter(|c| c.cuenta == cuenta) {
        c.ventana.set_foto_propia(foto.clone());
    }
    if let Some(nuevo) = perfil.about {
        let anterior = app.prefs.borrow_mut().sobre_mi.insert(cuenta.to_string(), nuevo.clone());
        let adoptar = {
            let p = app.prefs();
            p.compartir_mensaje
                && !app.mensaje_pendiente.get()
                && p.mensaje_personal != nuevo
                && adoptar(anterior.as_deref(), &nuevo, &p.mensaje_personal)
        };
        if adoptar {
            app.prefs.borrow_mut().mensaje_personal = nuevo;
        }
        app.guardar_preferencias();
    }
    app.refrescar_perfil();
}

/// ¿Pasa a ser el mensaje de Zumby el del servicio? Si ha cambiado allí, o si aquí no había nada. La
/// primera vez que se ven distintos, no: cada uno se queda como está hasta que se escriba otro.
fn adoptar(anterior: Option<&str>, nuevo: &str, aqui: &str) -> bool {
    match anterior {
        Some(a) => a != nuevo,
        None => aqui.is_empty() && !nuevo.is_empty(),
    }
}

/// Cómo ha ido el cambio del mensaje personal en una cuenta.
pub fn mensaje_cambiado(app: &std::rc::Rc<App>, cuenta: &str, error: Option<String>) {
    // TODO(i18n): con Fluent (§9).
    let texto = match &error {
        Some(e) => format!("No se ha cambiado: {e}"),
        None => match app.sobre_mi_antes.borrow_mut().remove(cuenta).filter(|a| !a.is_empty()) {
            Some(antes) => format!("mensaje personal cambiado (antes: «{antes}»)"),
            None => "mensaje personal cambiado".to_string(),
        },
    };
    app.contar(cuenta, &texto, Some(if error.is_some() { 30 } else { 10 }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuando_manda_el_del_servicio() {
        // La primera vez, solo si en Zumby no hay nada.
        assert!(adoptar(None, "De viaje", ""));
        assert!(!adoptar(None, "De viaje", "Hola"));
        assert!(!adoptar(None, "", ""));
        // Después, si cambia en otro dispositivo (también si se quita).
        assert!(adoptar(Some("De viaje"), "En casa", "Hola"));
        assert!(adoptar(Some("De viaje"), "", "De viaje"));
        assert!(!adoptar(Some("De viaje"), "De viaje", "Hola"));
    }
}
