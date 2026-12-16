//! La ventana de Ajustes (`ui/ajustes.slint`, como `Ajustes.dc.html` y `AjustesApariencia.dc.html`).
//!
//! Cada cambio se guarda en `preferencias.json` (o en `cuentas.json`, lo de las cuentas) y se
//! aplica al momento, salvo el renderizado, que se elige antes de crear la primera ventana.

use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::{Color, ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use crate::cuentas::{self, Servicio};
use crate::{App, CuentaAjustes, EstadoVisible, ServicioAjustes, VentanaAjustes, memoria};

/// Cada cuánto se vuelve a medir la memoria con la ventana abierta.
const REFRESCO: Duration = Duration::from_secs(2);

pub struct Ajustes {
    pub ventana: VentanaAjustes,
    reloj: Timer,
}

impl Ajustes {
    pub fn abrir(app: &Rc<App>) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaAjustes::new()?;
        let a = Rc::new(Self { ventana, reloj: Timer::default() });
        let v = &a.ventana;
        v.set_vlc_disponible(crate::video::vlc().is_some());
        v.set_video_integrado_disponible(!cfg!(target_os = "linux"));
        v.set_wayland(crate::es_wayland());
        v.set_sistema_disponible(crate::avisos::sistema_disponible());
        v.set_render_actual(app.render_actual.as_str().into());
        v.set_carpeta_datos(app.datos.display().to_string().into());
        v.set_donde_clave(
            if app.clave_en_fichero {
                "en el fichero clave-dev de esa carpeta (modo desarrollo)"
            } else {
                "en el llavero del sistema"
            }
            .into(),
        );
        a.refrescar(app);

        let con = {
            let debil: Weak<App> = Rc::downgrade(app);
            Rc::new(move |f: &dyn Fn(&Rc<App>)| {
                if let Some(app) = debil.upgrade() {
                    f(&app);
                }
            })
        };
        v.on_arrastrar({
            let debil = v.as_weak();
            move || {
                if let Some(v) = debil.upgrade() {
                    crate::arrastrar(v.window());
                }
            }
        });
        v.on_cerrar({
            let con = con.clone();
            move || con(&|app| app.cerrar_ajustes())
        });
        v.window().on_close_requested({
            let con = con.clone();
            move || {
                con(&|app| app.cerrar_ajustes());
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
        v.on_elegir({
            let con = con.clone();
            move |clave, valor| con(&|app| app.elegir_ajuste(&clave, &valor))
        });
        v.on_marcar({
            let con = con.clone();
            move |clave, marcada| con(&|app| app.marcar_ajuste(&clave, marcada))
        });
        v.on_activar_servicio({
            let con = con.clone();
            move |servicio, activo| con(&|app| app.activar_servicio(&servicio, activo))
        });
        v.on_pausar({
            let con = con.clone();
            move |cuenta| con(&|app| app.pausar_cuenta(&cuenta, true))
        });
        v.on_reanudar({
            let con = con.clone();
            move |cuenta| con(&|app| app.pausar_cuenta(&cuenta, false))
        });
        v.on_quitar_cuenta({
            let con = con.clone();
            move |cuenta| con(&|app| app.quitar_cuenta(&cuenta))
        });
        v.on_anadir_cuenta({
            let con = con.clone();
            move |servicio| {
                con(&|app| match servicio.as_str() {
                    "telegram" => app.anadir_cuenta(Servicio::Telegram),
                    "pruebas" => app.anadir_cuenta(Servicio::Pruebas),
                    _ => {}
                })
            }
        });
        v.on_abrir_carpeta({
            let con = con.clone();
            move || {
                con(&|app| {
                    if let Err(e) = crate::abrir_con_sistema(&app.datos) {
                        eprintln!("[zumby] no se pudo abrir la carpeta de datos: {e}");
                    }
                })
            }
        });

        // La memoria cambia sola: se vuelve a medir mientras se ve.
        let (debil_app, debil) = (Rc::downgrade(app), Rc::downgrade(&a));
        a.reloj.start(TimerMode::Repeated, REFRESCO, move || {
            let (Some(app), Some(a)) = (debil_app.upgrade(), debil.upgrade()) else { return };
            if matches!(a.ventana.get_seccion(), 2 | 4) {
                a.refrescar_modulos(&app);
            }
        });
        a.ventana.show()?;
        Ok(a)
    }

    /// Todo lo que sale de las preferencias y de las cuentas.
    pub fn refrescar(&self, app: &App) {
        let v = &self.ventana;
        {
            let p = app.prefs();
            v.set_video(p.video.as_str().into());
            v.set_imagenes(p.imagenes.as_str().into());
            v.set_zumbidos_de(p.zumbidos_de.as_str().into());
            v.set_zumbido_sonido(p.zumbido_sonido);
            v.set_zumbido_abrir(p.zumbido_abrir);
            v.set_zumbido_grupos(p.zumbido_grupos);
            v.set_avisos(p.avisos.as_str().into());
            v.set_sonido_mensajes(p.sonido_mensajes);
            v.set_render(p.render.as_str().into());
            v.set_stickers_siempre(p.stickers_siempre);
        }
        self.refrescar_modulos(app);
    }

    /// Servicios, cuentas y memoria.
    pub fn refrescar_modulos(&self, app: &App) {
        let (servicios, total) = servicios(app);
        let v = &self.ventana;
        v.set_servicios(ModelRc::new(VecModel::from(servicios)));
        v.set_memoria_modulos(memoria::texto(total).into());
        let propia = memoria::de_proceso(std::process::id()).map_or_else(|| "?".to_string(), memoria::texto);
        v.set_memoria_app(propia.into());
    }

    pub fn avisar(&self, texto: &str) {
        self.ventana.set_aviso_modulos(texto.into());
    }
}

/// Los bloques de Módulos y cuentas (WhatsApp, Telegram, Signal y, si hay, Pruebas) y la memoria
/// total de los módulos.
fn servicios(app: &App) -> (Vec<ServicioAjustes>, u64) {
    let guardadas = app.guardadas.borrow();
    let estados = app.estados.borrow();
    let nombres = app.nombres.borrow();
    let prefs = app.prefs();
    let mut total = 0;
    let verde = Color::from_rgb_u8(0x2f, 0x9e, 0x44);
    let ambar = Color::from_rgb_u8(0xe0, 0xa1, 0x00);

    let mut bloque = |servicio: Servicio, sigla: &str, color: Color| {
        let activado = !prefs.servicios_desactivados.contains(servicio.clave());
        let mut memoria_servicio = 0;
        let cuentas: Vec<CuentaAjustes> = guardadas
            .iter()
            .filter(|c| c.servicio == servicio)
            .map(|c| {
                let estado = estados.get(&c.id).cloned().unwrap_or(EstadoVisible::Conectando);
                let bytes = app.nucleo.pid(&c.id).and_then(memoria::de_proceso);
                memoria_servicio += bytes.unwrap_or(0);
                // TODO(i18n): con Fluent (§9).
                let mut detalle = match &estado {
                    EstadoVisible::Conectada => "conectada".to_string(),
                    EstadoVisible::Conectando => "conectando…".into(),
                    EstadoVisible::SinVincular => "sin vincular".into(),
                    EstadoVisible::Reconectando(d) => d.clone(),
                    EstadoVisible::Pausada(m) => format!("detenida: {m}"),
                    EstadoVisible::EnPausa => "en pausa".into(),
                    EstadoVisible::Parada => "parada".into(),
                };
                if let Some(b) = bytes {
                    detalle.push_str(" · ");
                    detalle.push_str(&memoria::texto(b));
                }
                // El nombre de la persona en el servicio, si ya se sabe; si no, el de la cuenta.
                let nombre = nombres.get(&c.id).map_or_else(|| cuentas::nombre(&c.id), |n| crate::texto::una_linea(n));
                CuentaAjustes {
                    id: c.id.as_str().into(),
                    nombre: nombre.into(),
                    detalle: detalle.into(),
                    color: if estado == EstadoVisible::Conectada { verde } else { ambar },
                    pausada: matches!(estado, EstadoVisible::EnPausa | EstadoVisible::Pausada(_)),
                    quitar: if servicio == Servicio::Pruebas { "Quitar" } else { "Cerrar sesión" }.into(),
                }
            })
            .collect();
        total += memoria_servicio;
        let n = cuentas.len();
        let resumen = match (activado, n) {
            (false, _) => "desactivado".to_string(),
            (true, 0) => "sin cuentas".into(),
            (true, 1) => format!("1 cuenta · {}", memoria::texto(memoria_servicio)),
            (true, n) => format!("{n} cuentas · {}", memoria::texto(memoria_servicio)),
        };
        ServicioAjustes {
            clave: servicio.clave().into(),
            nombre: servicio.nombre().into(),
            sigla: sigla.into(),
            color,
            disponible: true,
            activado,
            resumen: resumen.into(),
            cuentas: ModelRc::new(VecModel::from(cuentas)),
        }
    };
    let proximamente = |nombre: &str, sigla: &str| ServicioAjustes {
        clave: nombre.to_lowercase().into(),
        nombre: nombre.into(),
        sigla: sigla.into(),
        color: Color::from_rgb_u8(0x9a, 0xa6, 0xb3),
        disponible: false,
        activado: false,
        resumen: "próximamente".into(),
        cuentas: ModelRc::default(),
    };

    let mut v = vec![
        proximamente("WhatsApp", "WA"),
        bloque(Servicio::Telegram, "TG", Color::from_rgb_u8(0x1a, 0x6f, 0xb5)),
        proximamente("Signal", "SG"),
    ];
    // El módulo de pruebas solo sale si hay alguna cuenta suya (al desarrollar).
    if guardadas.iter().any(|c| c.servicio == Servicio::Pruebas) {
        v.push(bloque(Servicio::Pruebas, "PR", Color::from_rgb_u8(0x7a, 0x87, 0x97)));
    }
    (v, total)
}
