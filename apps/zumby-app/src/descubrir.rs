//! «Descubrir canales» (CLAUDE.md §13, fase 7): una ventana que busca canales públicos en el
//! servicio o, sin escribir nada, enseña los que recomienda. Pulsar uno lo abre sin seguirlo.
//!
//! Lo que se escribe aquí se manda al servicio (como en su app). El buscador de la lista de
//! contactos no manda nada: solo mira en lo que ya sigues.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use zumby_core::protocolo::{ChatKind, FoundChannel};

use crate::canales::compacto;
use crate::{App, FiltroCuenta, VentanaDescubrir, conversacion, cuentas, lista};

/// Se busca pasado este rato desde la última tecla.
const RETARDO: Duration = Duration::from_millis(400);
/// Telegram no busca con menos letras (límite de su servidor).
const MINIMO: usize = 4;

pub struct Descubrir {
    pub ventana: VentanaDescubrir,
    cuenta: RefCell<String>,
    consulta: RefCell<String>,
    /// Lo que ha contestado el servicio.
    encontrados: RefCell<Vec<FoundChannel>>,
    /// Cada búsqueda lleva un número: lo que llega de una anterior se descarta.
    turno: Cell<u64>,
    espera: Timer,
}

/// Abre la ventana (o trae la que hay), buscando `texto`.
pub fn abrir(app: &Rc<App>, texto: &str) {
    let existente = app.descubrir.borrow().clone();
    let d = match existente {
        Some(d) => d,
        None => match Descubrir::crear() {
            Ok(d) => {
                *app.descubrir.borrow_mut() = Some(d.clone());
                d
            }
            Err(e) => return eprintln!("[zumby] no se pudo abrir «Descubrir canales»: {e}"),
        },
    };
    let Some(cuenta) = d.elegir_cuenta(app) else { return };
    *d.cuenta.borrow_mut() = cuenta;
    d.pintar_cuentas(app);
    d.ventana.set_consulta(texto.into());
    d.cambiar(app, texto, Duration::ZERO);
    d.ventana.window().set_minimized(false);
    if let Err(e) = d.ventana.show() {
        eprintln!("[zumby] no se pudo mostrar «Descubrir canales»: {e}");
    }
    crate::en_srgb(&d.ventana);
    d.ventana.invoke_enfocar();
}

/// Con la ventana, si está abierta.
fn con(f: impl FnOnce(&Rc<App>, &Rc<Descubrir>)) {
    let Some(app) = crate::APP.with(|a| a.borrow().clone()) else { return };
    let d = app.descubrir.borrow().clone();
    if let Some(d) = d {
        f(&app, &d);
    }
}

impl Descubrir {
    fn crear() -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaDescubrir::new()?;
        crate::paquetes::vestir(&ventana);
        let d = Rc::new(Self {
            ventana,
            cuenta: RefCell::default(),
            consulta: RefCell::default(),
            encontrados: RefCell::default(),
            turno: Cell::new(0),
            espera: Timer::default(),
        });
        let w = &d.ventana;
        w.on_arrastrar(|| con(|_, d| crate::arrastrar(d.ventana.window())));
        w.on_minimizar(|| con(|_, d| d.ventana.window().set_minimized(true)));
        w.on_cerrar(|| {
            con(|app, d| {
                let _ = d.ventana.hide();
                // Se suelta en otro momento: aquí aún se está dentro de su callback.
                let vieja = app.descubrir.borrow_mut().take();
                Timer::single_shot(Duration::ZERO, move || drop(vieja));
            })
        });
        w.window().on_close_requested(|| {
            con(|_, d| d.ventana.invoke_cerrar());
            slint::CloseRequestResponse::HideWindow
        });
        w.on_buscar(|texto| con(|app, d| d.cambiar(app, &texto, RETARDO)));
        w.on_filtrar(|cuenta| {
            con(|app, d| {
                *d.cuenta.borrow_mut() = cuenta.to_string();
                d.pintar_cuentas(app);
                let texto = d.consulta.borrow().clone();
                d.cambiar(app, &texto, Duration::ZERO);
            })
        });
        w.on_ver(|id: SharedString| con(|app, d| d.ver(app, &id)));
        w.on_seguir(|id: SharedString| {
            con(|app, d| {
                d.ventana.set_error(SharedString::new());
                app.nucleo.seguir_canal(&d.cuenta.borrow(), &id);
            })
        });
        Ok(d)
    }

    /// La cuenta en la que se busca: la que ya había, la que se está filtrando en la lista o la
    /// primera de verdad (la de Pruebas, solo si no hay otra).
    fn elegir_cuenta(&self, app: &App) -> Option<String> {
        let cuentas = app.cuentas_encendidas();
        let actual = self.cuenta.borrow().clone();
        let filtro = app.filtro_de_cuenta();
        [Some(actual), filtro]
            .into_iter()
            .flatten()
            .find(|c| cuentas.contains(c))
            .or_else(|| cuentas.iter().find(|c| !c.starts_with("fake")).cloned())
            .or_else(|| cuentas.first().cloned())
            .or_else(|| Some(String::new()))
    }

    fn pintar_cuentas(&self, app: &App) {
        let actual = self.cuenta.borrow().clone();
        let fichas: Vec<FiltroCuenta> = app
            .cuentas_encendidas()
            .iter()
            .map(|c| FiltroCuenta { id: c.as_str().into(), texto: cuentas::nombre(c).into(), activo: *c == actual })
            .collect();
        self.ventana.set_cuentas(ModelRc::new(VecModel::from(fichas)));
    }

    /// Cambia lo que se busca. Se le pregunta al servicio pasado `retardo`.
    fn cambiar(self: &Rc<Self>, app: &Rc<App>, texto: &str, retardo: Duration) {
        let texto = texto.trim();
        *self.consulta.borrow_mut() = texto.to_string();
        self.turno.set(self.turno.get() + 1);
        self.encontrados.borrow_mut().clear();
        self.ventana.set_error(SharedString::new());
        self.espera.stop();
        let cuenta = self.cuenta.borrow().clone();
        // TODO(i18n): con Fluent (§9).
        let estado = if cuenta.is_empty() {
            "Para buscar canales hace falta una cuenta activa.".to_string()
        } else if !texto.is_empty() && texto.trim_start_matches('@').chars().count() < MINIMO {
            format!("Escribe al menos {MINIMO} letras.")
        } else {
            let turno = self.turno.get();
            let texto = texto.to_string();
            self.espera.start(TimerMode::SingleShot, retardo, move || {
                con(|app, d| {
                    if d.turno.get() == turno {
                        app.nucleo.buscar_canales(&d.cuenta.borrow(), &texto, turno);
                    }
                });
            });
            "Buscando…".to_string()
        };
        self.ventana.set_estado(estado.into());
        self.pintar(app);
    }

    /// Ha contestado el servicio.
    pub fn recibidos(&self, app: &App, turno: u64, resultados: Result<Vec<FoundChannel>, String>) {
        if turno != self.turno.get() {
            return;
        }
        // TODO(i18n): con Fluent (§9).
        let consulta = self.consulta.borrow().clone();
        let estado = match resultados {
            Ok(v) => {
                let vacio = v.is_empty();
                *self.encontrados.borrow_mut() = v;
                match (vacio, consulta.is_empty()) {
                    (false, _) => String::new(),
                    (true, true) => "Escribe el nombre de un canal, su @nombre o su enlace.".into(),
                    (true, false) => format!("No hay ningún canal público que se llame «{consulta}»."),
                }
            }
            Err(e) => format!("No se pudo buscar: {e}"),
        };
        self.ventana.set_estado(estado.into());
        self.pintar(app);
    }

    /// Falló algo pedido desde aquí (seguir un canal).
    pub fn fallo(&self, error: &str) {
        self.ventana.set_error(error.into());
    }

    /// Pinta la lista: primero los que ya sigues y se llaman así (el servicio no los devuelve) y
    /// después los encontrados. También cuando cambia la lista de chats, por si se ha seguido uno.
    pub fn pintar(&self, app: &App) {
        let cuenta = self.cuenta.borrow().clone();
        let consulta = lista::normalizar(self.consulta.borrow().as_str());
        let chats = app.nucleo.chats().unwrap_or_default();
        let seguidos: Vec<_> =
            chats.iter().filter(|(c, ch)| *c == cuenta && ch.kind == ChatKind::Channel).map(|(_, ch)| ch).collect();
        let encontrados = self.encontrados.borrow();
        let fila = |id: &str, titulo: &str, detalle: String, siguiendo: bool| {
            let (fondo, tinta) = conversacion::colores_avatar(titulo);
            crate::CanalEncontrado {
                id: id.into(),
                titulo: crate::texto::una_linea(titulo).into(),
                detalle: detalle.into(),
                iniciales: conversacion::iniciales(titulo).into(),
                fondo,
                tinta,
                siguiendo,
                ..Default::default()
            }
        };
        let mut filas: Vec<crate::CanalEncontrado> = seguidos
            .iter()
            .filter(|c| !consulta.is_empty() && lista::normalizar(&c.title).contains(&consulta))
            .filter(|c| !encontrados.iter().any(|e| e.chat.id == c.id))
            .map(|c| fila(&c.id, &c.title, detalle(None, c.members), true))
            .collect();
        filas.extend(encontrados.iter().map(|e| {
            let siguiendo = seguidos.iter().any(|c| c.id == e.chat.id);
            crate::CanalEncontrado {
                verificado: e.verified,
                sospechoso: e.suspicious,
                ..fila(&e.chat.id, &e.chat.title, detalle(e.username.as_deref(), e.chat.members), siguiendo)
            }
        }));
        self.ventana.set_recomendados(self.consulta.borrow().is_empty() && !filas.is_empty());
        self.ventana.set_canales(ModelRc::new(VecModel::from(filas)));
    }

    /// Abre un canal de la lista, sin seguirlo.
    fn ver(&self, app: &Rc<App>, id: &str) {
        let cuenta = self.cuenta.borrow().clone();
        let encontrado = self.encontrados.borrow().iter().find(|e| e.chat.id == id).map(|e| e.chat.clone());
        if let Some(chat) = encontrado
            && let Err(e) = app.nucleo.ver_canal(&cuenta, &chat)
        {
            return self.fallo(&format!("No se pudo abrir: {e}"));
        }
        app.abrir_conversacion(&cuenta, id);
    }

    /// Para las pruebas (`--descubrir`): pulsa el primero de la lista, o su «Seguir».
    pub fn probar(&self, seguir: bool) {
        use slint::Model;
        let Some(primero) = self.ventana.get_canales().row_data(0) else { return };
        if seguir {
            self.ventana.invoke_seguir(primero.id);
        } else {
            self.ventana.invoke_ver(primero.id);
        }
    }
}

/// «@rustaldia · 12,4 mil seguidores».
fn detalle(usuario: Option<&str>, seguidores: Option<u32>) -> String {
    // TODO(i18n): con Fluent (§9).
    let seguidores = seguidores.map(|n| match n {
        1 => "1 seguidor".to_string(),
        1_000_000.. => format!("{} de seguidores", compacto(n)),
        _ => format!("{} seguidores", compacto(n)),
    });
    [usuario.map(|u| format!("@{u}")), seguidores].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detalle_de_un_canal() {
        assert_eq!(detalle(Some("rustaldia"), Some(12_430)), "@rustaldia · 12,4 mil seguidores");
        assert_eq!(detalle(None, Some(1)), "1 seguidor");
        assert_eq!(detalle(Some("x"), None), "@x");
        assert_eq!(detalle(None, Some(3_000_000)), "3 M de seguidores");
    }
}
