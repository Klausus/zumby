//! La bienvenida (`ui/bienvenida.slint`): sale al arrancar si no hay ninguna cuenta, en lugar de la
//! lista. Idioma, diseño y cuentas; se puede terminar cuando hay al menos una vinculada. Lo que se
//! elige se guarda al momento, así que cerrarla a medias no pierde nada.

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, VecModel};
use zumby_i18n::Idioma;

use crate::cuentas::{self, Servicio};
use crate::{App, CuentaBienvenida, VentanaBienvenida, conversacion, vincular};

/// Tamaños de la ventana y de la de vincular (los de sus `.slint`).
const TAMANO: (f32, f32) = (680.0, 560.0);
const TAMANO_VINCULAR: (f32, f32) = (440.0, 600.0);

pub fn abrir(app: &Rc<App>) -> Result<(), slint::PlatformError> {
    let w = VentanaBienvenida::new()?;
    crate::paquetes::vestir(&w);
    crate::fotos::vestir(&w);
    let con = |f: fn(&Rc<App>)| {
        let debil = Rc::downgrade(app);
        move || {
            if let Some(app) = debil.upgrade() {
                f(&app);
            }
        }
    };
    w.on_arrastrar(con(|app| con_ventana(app, |w| crate::arrastrar(w.window()))));
    w.on_minimizar(con(|app| con_ventana(app, |w| w.window().set_minimized(true))));
    w.on_finalizar(con(terminar));
    // Cerrarla cierra la app: detrás no hay nada.
    w.on_cerrar(|| {
        let _ = slint::quit_event_loop();
    });
    w.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    w.on_elegir_idioma({
        let debil = Rc::downgrade(app);
        move |idioma| {
            if let Some(app) = debil.upgrade() {
                app.cambiar_idioma(&idioma);
                pintar(&app);
            }
        }
    });
    w.on_elegir_diseno({
        let debil = Rc::downgrade(app);
        move |diseno| {
            if let Some(app) = debil.upgrade() {
                elegir_diseno(&app, &diseno);
                pintar(&app);
            }
        }
    });
    w.on_anadir({
        let debil = Rc::downgrade(app);
        move |clave| {
            if let (Some(app), Some(servicio)) = (debil.upgrade(), Servicio::de_clave(&clave)) {
                anadir(&app, servicio);
            }
        }
    });
    if let Some((x, y, ancho, alto)) = crate::avisos::zona_de_trabajo(w.window()) {
        let (x, y) = (x + (ancho - TAMANO.0) / 2.0, y + (alto - TAMANO.1) / 2.0);
        w.window().set_position(slint::LogicalPosition::new(x, y));
    }
    crate::mostrar(&w)?;
    *app.bienvenida.borrow_mut() = Some(w);
    pintar(app);
    Ok(())
}

fn con_ventana(app: &App, f: impl FnOnce(&VentanaBienvenida)) {
    let w = app.bienvenida.borrow().as_ref().map(ComponentHandle::clone_strong);
    if let Some(w) = w {
        f(&w);
    }
}

fn elegir_diseno(app: &App, diseno: &str) {
    {
        let mut p = app.prefs.borrow_mut();
        p.modo = if diseno == "lite" { "lite" } else { "clasico" }.into();
        // En el moderno siempre se ven las fotos: lo de la lista clásica no se toca.
        if diseno != "lite" {
            p.imagenes_lista = diseno == "fotos";
        }
    }
    app.principal.set_imagenes_lista(app.prefs().imagenes_lista);
    app.guardar_preferencias();
}

fn anadir(app: &Rc<App>, servicio: Servicio) {
    // Si ya se estaba con otro servicio, se cambia en la misma ventana.
    let otra = app.vinculaciones.borrow().iter().find(|(_, v)| v.nueva).map(|(c, _)| c.clone());
    if let Some(cuenta) = otra.filter(|c| Servicio::de_cuenta(c) != Some(servicio)) {
        app.cambiar_servicio_vinculacion(&cuenta, servicio);
    }
    app.anadir_cuenta(servicio);
    // Centrada sobre la bienvenida.
    let Some(v) = app.vinculaciones.borrow().values().next().cloned() else { return };
    con_ventana(app, |w| {
        let p = w.window().position().to_logical(w.window().scale_factor());
        let (x, y) = (p.x + (TAMANO.0 - TAMANO_VINCULAR.0) / 2.0, p.y + (TAMANO.1 - TAMANO_VINCULAR.1) / 2.0);
        v.ventana.window().set_position(slint::LogicalPosition::new(x, y.max(30.0)));
    });
}

/// Pone lo elegido y las cuentas que ya están (si la ventana está abierta).
pub fn pintar(app: &App) {
    con_ventana(app, |w| {
        w.set_idioma(if zumby_i18n::actual() == Idioma::Ingles { "en" } else { "es" }.into());
        let p = app.prefs();
        w.set_diseno(
            if p.modo == "lite" {
                "lite"
            } else if p.imagenes_lista {
                "fotos"
            } else {
                "iconos"
            }
            .into(),
        );
        drop(p);
        // Los que se pueden usar, antes.
        let mut servicios = vincular::pestanas(app.desarrollo);
        servicios.sort_by_key(|s| !s.disponible);
        w.set_servicios(ModelRc::new(VecModel::from(servicios)));
        let nombres = app.nombres.borrow();
        let guardadas = app.guardadas.borrow();
        let filas: Vec<_> = guardadas
            .iter()
            .filter(|c| !c.pendiente)
            .map(|c| {
                let cuenta = cuentas::nombre(&c.id);
                let nombre = nombres.get(&c.id).map(|n| crate::texto::una_linea(n)).filter(|n| !n.is_empty());
                let nombre = nombre.unwrap_or_else(|| cuenta.clone());
                let (etiqueta, color) = cuentas::etiqueta(&c.id);
                CuentaBienvenida {
                    iniciales: conversacion::iniciales(&nombre).into(),
                    nombre: nombre.into(),
                    cuenta: cuenta.into(),
                    foto: app.foto_propia(&c.id),
                    etiqueta: etiqueta.into(),
                    color,
                }
            })
            .collect();
        w.set_cuentas(ModelRc::new(VecModel::from(filas)));
    });
}

/// Pasa a la lista de chats, con el diseño elegido.
fn terminar(app: &Rc<App>) {
    let Some(w) = app.bienvenida.borrow_mut().take() else { return };
    let modo = app.prefs().modo.clone();
    if let Err(e) = app.mostrar_lista(&modo) {
        eprintln!("[zumby] no se pudo abrir la lista: {e}");
        *app.bienvenida.borrow_mut() = Some(w);
        return;
    }
    app.abrir_al_iniciar_la_primera_vez();
    let _ = w.hide();
    // Se está dentro de una llamada suya.
    Timer::single_shot(Duration::ZERO, move || drop(w));
}

/// Para probar sin ratón: `--accion bienvenida:en,siguiente,lite,siguiente,anadir=pruebas,finalizar`.
pub fn probar(app: &Rc<App>, que: &str) {
    con_ventana(app, |w| match que {
        "siguiente" | "finalizar" => w.invoke_seguir(),
        "es" | "en" => w.invoke_elegir_idioma(que.into()),
        "lite" | "fotos" | "iconos" => w.invoke_elegir_diseno(que.into()),
        "cerrar" => w.invoke_cerrar(),
        _ => match que.strip_prefix("anadir=") {
            Some(servicio) => w.invoke_anadir(servicio.into()),
            None => eprintln!("[zumby] no se sabe probar «{que}» en la bienvenida"),
        },
    });
}
