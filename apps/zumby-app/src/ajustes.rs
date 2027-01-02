//! La ventana de Ajustes (`ui/ajustes.slint`, como `Ajustes.dc.html` y `AjustesApariencia.dc.html`).
//!
//! Cada cambio se guarda en `preferencias.json` (o en `cuentas.json`, lo de las cuentas) y se
//! aplica al momento, salvo el renderizado, que se elige antes de crear la primera ventana.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use slint::{Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::cuentas::{self, Servicio};
use crate::sonidos::{self, Evento};
use crate::{App, CuentaAjustes, EstadoVisible, FilaConsumo, ServicioAjustes, VentanaAjustes, procesos};
use zumby_i18n::t;

/// Cada cuánto se vuelve a medir la memoria con la ventana abierta.
const REFRESCO: Duration = Duration::from_secs(2);

/// Las licencias de lo que lleva dentro la app instalada (las junta `empaquetar-macos.sh`).
fn licencias() -> std::path::PathBuf {
    crate::carpeta_recursos().join("LICENCIAS.txt")
}

pub struct Ajustes {
    pub ventana: VentanaAjustes,
    reloj: Timer,
    /// Los valores de las opciones de sonido, en el orden de la lista.
    valores_sonido: RefCell<Vec<String>>,
    /// Última medida de CPU de cada proceso (pid → tiempo de CPU y cuándo), para el %.
    cpu_antes: RefCell<HashMap<u32, (u64, Instant)>>,
}

impl Ajustes {
    pub fn abrir(app: &Rc<App>) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaAjustes::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        crate::actualizar::vestir(&ventana);
        let a = Rc::new(Self {
            ventana,
            reloj: Timer::default(),
            valores_sonido: RefCell::default(),
            cpu_antes: RefCell::default(),
        });
        let v = &a.ventana;
        v.set_vlc_disponible(crate::video::vlc().is_some());
        v.set_video_integrado_disponible(!cfg!(target_os = "linux"));
        v.set_wayland(crate::es_wayland());
        v.set_hay_contador(cfg!(target_os = "macos"));
        v.set_hay_barra(cfg!(target_os = "macos"));
        v.set_sistema_disponible(crate::avisos::sistema_disponible());
        v.set_render_actual(app.render_actual.as_str().into());
        v.set_version(crate::VERSION.into());
        v.set_hay_licencias(licencias().is_file());
        v.set_carpeta_datos(app.datos.display().to_string().into());
        crate::paquetes::conectar(v, app);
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
                let Some(servicio) = Servicio::de_clave(&servicio) else { return };
                con(&|app| app.anadir_cuenta(servicio))
            }
        });
        v.on_nombrar_cuenta({
            let con = con.clone();
            move |cuenta, texto| con(&|app| app.poner_nombre_cuenta(&cuenta, &texto))
        });
        v.on_abrir_licencias(|| {
            if let Err(e) = crate::abrir_con_sistema(&licencias()) {
                eprintln!("[zumby] no se pudieron abrir las licencias: {e}");
            }
        });
        v.on_permitir_notificaciones(crate::sistema::abrir_ajustes_de_notificaciones);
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

        let debil_a = Rc::downgrade(&a);
        let con_ajustes = {
            let debil: Weak<App> = Rc::downgrade(app);
            Rc::new(move |f: &dyn Fn(&Rc<App>, &Ajustes)| {
                if let (Some(app), Some(a)) = (debil.upgrade(), debil_a.upgrade()) {
                    f(&app, &a);
                }
            })
        };
        v.on_elegir_sonido({
            let con = con_ajustes.clone();
            move |evento, indice| {
                con(&|app, a| {
                    let Some(evento) = Evento::de(&evento) else { return };
                    let Some(valor) =
                        usize::try_from(indice).ok().and_then(|i| a.valores_sonido.borrow().get(i).cloned())
                    else {
                        return;
                    };
                    a.poner_sonido(app, evento, valor);
                    app.sonar(evento);
                })
            }
        });
        v.on_probar_sonido({
            let con = con_ajustes.clone();
            move |evento| {
                con(&|app, _| {
                    if let Some(evento) = Evento::de(&evento) {
                        app.sonar(evento);
                    }
                })
            }
        });
        v.on_anadir_sonido({
            let con = con_ajustes.clone();
            move |evento| {
                con(&|app, a| {
                    if let Some(evento) = Evento::de(&evento) {
                        a.anadir_sonido(app, evento);
                    }
                })
            }
        });
        v.on_quitar_sonido({
            let con = con_ajustes.clone();
            move |evento| {
                con(&|app, a| {
                    if let Some(evento) = Evento::de(&evento) {
                        a.quitar_sonido(app, evento);
                    }
                })
            }
        });

        // La memoria cambia sola: se vuelve a medir mientras se ve.
        let (debil_app, debil) = (Rc::downgrade(app), Rc::downgrade(&a));
        a.reloj.start(TimerMode::Repeated, REFRESCO, move || {
            let (Some(app), Some(a)) = (debil_app.upgrade(), debil.upgrade()) else { return };
            match a.ventana.get_seccion() {
                2 => a.refrescar_modulos(&app),
                3 => a.mirar_permiso(),
                4 => a.refrescar_consumo(&app),
                _ => {}
            }
        });
        crate::mostrar(&a.ventana)?;
        Ok(a)
    }

    /// El permiso para notificar se cambia en Ajustes del Sistema: se mira mientras se ve.
    fn mirar_permiso(&self) {
        let debil = self.ventana.as_weak();
        crate::sistema::mirar_permiso(move |_| {
            let _ = debil.upgrade_in_event_loop(|v| v.set_sistema_denegado(crate::sistema::notificaciones_denegadas()));
        });
    }

    /// Todo lo que sale de las preferencias y de las cuentas.
    pub fn refrescar(&self, app: &App) {
        let v = &self.ventana;
        v.set_donde_clave(
            if app.clave_en_fichero {
                t!("en el fichero clave-dev de esa carpeta (modo desarrollo)")
            } else {
                t!("en el llavero del sistema")
            }
            .into(),
        );
        {
            let p = app.prefs();
            v.set_idioma(p.idioma.as_str().into());
            let al_iniciar = crate::sistema::al_iniciar();
            v.set_puede_al_iniciar(al_iniciar.is_some());
            v.set_al_iniciar(al_iniciar == Some(true));
            v.set_sistema_denegado(crate::sistema::notificaciones_denegadas());
            self.mirar_permiso();
            v.set_buscar_actualizaciones(p.buscar_actualizaciones);
            v.set_icono_barra(p.icono_barra);
            v.set_video(p.video.as_str().into());
            v.set_imagenes(p.imagenes.as_str().into());
            v.set_imagenes_lista(p.imagenes_lista);
            v.set_botones_derecha(!crate::paquetes::BOTONES_MAC.get());
            v.set_modo(if app.lite.borrow().is_some() { "lite" } else { "clasico" }.into());
            v.set_zumbidos_de(p.zumbidos_de.as_str().into());
            v.set_zumbido_abrir(p.zumbido_abrir);
            v.set_zumbido_grupos(p.zumbido_grupos);
            v.set_avisar_escribiendo(p.avisar_escribiendo);
            v.set_compartir_estado(p.compartir_estado);
            v.set_compartir_mensaje(p.compartir_mensaje);
            v.set_avisos(p.avisos.as_str().into());
            v.set_render(p.render.as_str().into());
            v.set_stickers_siempre(p.stickers_siempre);
            v.set_emoticonos(p.emoticonos);
            v.set_emoticonos_letras(p.emoticonos_letras);
            v.set_emoticonos_enviar(p.emoticonos_enviar);
            v.set_contador(p.contador.as_str().into());
        }
        app.refrescar_paquetes(v);
        self.refrescar_sonidos(app);
        self.refrescar_modulos(app);
        self.refrescar_consumo(app);
    }

    /// Rendimiento › Consumo: CPU y memoria de Zumby, de cada cuenta y de los demás procesos que
    /// ha abierto (el visor de vídeo), y el total.
    pub fn refrescar_consumo(&self, app: &App) {
        let ahora = Instant::now();
        let mut antes = self.cpu_antes.borrow_mut();
        let mut nuevas = HashMap::new();
        // Memoria y % de CPU desde la medida anterior (sin anterior aún no se sabe).
        let mut medir = |pid: u32| -> (Option<u64>, Option<f32>) {
            let m = procesos::medir(pid);
            let cpu = m.cpu_ns.and_then(|ns| {
                nuevas.insert(pid, (ns, ahora));
                let (ns_antes, cuando) = antes.get(&pid)?;
                Some(procesos::porcentaje_cpu(*ns_antes, ns, ahora - *cuando))
            });
            (m.memoria, cpu)
        };
        let mut filas: Vec<(FilaConsumo, Option<u64>, Option<f32>)> = Vec::new();
        let fila = |nombre: String, detalle: String, color: Color| FilaConsumo {
            nombre: nombre.into(),
            detalle: detalle.into(),
            color,
            ..FilaConsumo::default()
        };

        // Zumby: la interfaz (todas las ventanas) y el núcleo van en el mismo proceso.
        let yo = std::process::id();
        let (memoria, cpu) = medir(yo);
        filas.push((fila("Zumby".into(), ventanas_abiertas(app), Color::from_rgb_u8(0x1f, 0x6f, 0xd1)), memoria, cpu));

        // Cada cuenta, en su proceso.
        let mut modulos = Vec::new();
        for c in app.guardadas.borrow().iter() {
            let estado = app.estados.borrow().get(&c.id).cloned().unwrap_or(EstadoVisible::Conectando);
            let color = crate::etiqueta_cuenta(&c.id).1;
            let mut f = fila(
                cuentas::nombre(&c.id),
                t!("Módulo de {} · {}", c.servicio.nombre(), texto_estado(&estado)),
                color,
            );
            match app.nucleo.pid(&c.id) {
                Some(pid) => {
                    modulos.push(pid);
                    let (memoria, cpu) = medir(pid);
                    filas.push((f, memoria, cpu));
                }
                None => {
                    f.apagado = true;
                    f.detalle =
                        t!("Módulo de {} · {} · no se ejecuta", c.servicio.nombre(), texto_estado(&estado)).into();
                    filas.push((f, None, None));
                }
            }
        }

        // Otros procesos que ha abierto Zumby (el visor de vídeo en ventana aparte, VLC…).
        for pid in procesos::hijos(yo).into_iter().filter(|p| !modulos.contains(p)) {
            let ejecutable = procesos::nombre(pid).unwrap_or_else(|| t!("proceso {pid}"));
            let (nombre, detalle) = match ejecutable.as_str() {
                "zumby-web" => (t!("Visor").to_string(), t!("Un vídeo en ventana aparte o una mini app").to_string()),
                _ => (ejecutable, t!("Abierto por Zumby").to_string()),
            };
            let (memoria, cpu) = medir(pid);
            filas.push((fila(nombre, detalle, Color::from_rgb_u8(0x7a, 0x5a, 0xb0)), memoria, cpu));
        }
        *antes = nuevas;
        drop(antes);

        let memoria_total: u64 = filas.iter().filter_map(|f| f.1).sum();
        let cpu_total: Option<f32> = filas.iter().filter(|f| f.1.is_some()).map(|f| f.2).sum();
        let mut modelo: Vec<FilaConsumo> = filas
            .into_iter()
            .map(|(mut f, memoria, cpu)| {
                f.memoria = memoria.map_or_else(|| "—".into(), procesos::texto_memoria).into();
                f.cpu = match (cpu, f.apagado) {
                    (_, true) => "—".into(),
                    (Some(c), _) => procesos::texto_cpu(c).into(),
                    (None, _) => "…".into(),
                };
                f.fraccion = memoria.map_or(0.0, |m| m as f32 / memoria_total.max(1) as f32);
                f
            })
            .collect();
        modelo.push(FilaConsumo {
            nombre: t!("Total").into(),
            cpu: cpu_total.map_or_else(|| "…".into(), procesos::texto_cpu).into(),
            memoria: procesos::texto_memoria(memoria_total).into(),
            total: true,
            ..FilaConsumo::default()
        });
        self.ventana.set_consumo(ModelRc::new(VecModel::from(modelo)));
    }

    /// Las listas de sonidos (incluidos y propios) y lo elegido para cada momento.
    fn refrescar_sonidos(&self, app: &App) {
        let opciones = sonidos::opciones(&app.datos);
        let nombres: Vec<SharedString> = opciones.iter().map(|(_, n)| n.as_str().into()).collect();
        let valores: Vec<String> = opciones.into_iter().map(|(v, _)| v).collect();
        let v = &self.ventana;
        v.set_opciones_sonido(ModelRc::new(VecModel::from(nombres)));
        for evento in [Evento::Aviso, Evento::Chat, Evento::Zumbido] {
            let valor = sonidos::valor_efectivo(&valor_sonido(app, evento), evento, &app.datos);
            let indice = valores.iter().position(|x| *x == valor).unwrap_or(0) as i32;
            let propio = sonidos::es_propio(&valor);
            match evento {
                Evento::Aviso => {
                    v.set_indice_aviso(indice);
                    v.set_propio_aviso(propio);
                }
                Evento::Chat => {
                    v.set_indice_chat(indice);
                    v.set_propio_chat(propio);
                }
                Evento::Zumbido => {
                    v.set_indice_zumbido(indice);
                    v.set_propio_zumbido(propio);
                }
            }
        }
        *self.valores_sonido.borrow_mut() = valores;
    }

    fn poner_sonido(&self, app: &App, evento: Evento, valor: String) {
        {
            let mut p = app.prefs.borrow_mut();
            *match evento {
                Evento::Aviso => &mut p.sonido_aviso,
                Evento::Chat => &mut p.sonido_chat,
                Evento::Zumbido => &mut p.sonido_zumbido,
            } = valor;
        }
        app.guardar_preferencias();
        self.ventana.set_aviso_sonidos(SharedString::new());
        self.refrescar_sonidos(app);
    }

    /// «Añadir…»: elige un fichero, lo copia a la carpeta de sonidos y lo pone para ese momento.
    fn anadir_sonido(&self, app: &App, evento: Evento) {
        let elegido = rfd::FileDialog::new()
            .set_title(t!("Elige un sonido"))
            .add_filter(t!("Sonido"), sonidos::EXTENSIONES)
            .pick_file();
        let Some(origen) = elegido else { return };
        match sonidos::importar(&app.datos, &origen) {
            Ok(valor) => {
                self.poner_sonido(app, evento, valor);
                app.sonar(evento);
            }
            Err(e) => self.ventana.set_aviso_sonidos(e.into()),
        }
    }

    /// «Quitar»: borra el sonido propio elegido para ese momento; donde se usara vuelve el de por
    /// defecto.
    fn quitar_sonido(&self, app: &App, evento: Evento) {
        let valor = valor_sonido(app, evento);
        if !sonidos::es_propio(&valor) {
            return;
        }
        sonidos::quitar(&app.datos, &valor);
        {
            let mut prefs = app.prefs.borrow_mut();
            let p = &mut *prefs;
            for campo in [&mut p.sonido_aviso, &mut p.sonido_chat, &mut p.sonido_zumbido] {
                if *campo == valor {
                    campo.clear();
                }
            }
        }
        app.guardar_preferencias();
        self.refrescar_sonidos(app);
    }

    /// Servicios, cuentas y memoria.
    pub fn refrescar_modulos(&self, app: &App) {
        // Rehacer la lista recrea las filas: el campo del nombre perdería el foco y lo escrito.
        if !self.ventana.get_renombrando().is_empty() {
            return;
        }
        let (servicios, total) = servicios(app);
        let v = &self.ventana;
        v.set_servicios(ModelRc::new(VecModel::from(servicios)));
        v.set_memoria_modulos(procesos::texto_memoria(total).into());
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
                let bytes = app.nucleo.pid(&c.id).and_then(procesos::medir_memoria);
                memoria_servicio += bytes.unwrap_or(0);
                let mut detalle = texto_estado(&estado);
                if let Some(b) = bytes {
                    detalle.push_str(" · ");
                    detalle.push_str(&procesos::texto_memoria(b));
                }
                let alias = c.nombre.clone().unwrap_or_default();
                if !alias.is_empty() {
                    detalle = format!("{alias} · {detalle}");
                }
                // El nombre de la persona en el servicio, si ya se sabe; si no, el de la cuenta.
                // (El nombre de la cuenta ya va en el detalle.)
                let nombre = match nombres.get(&c.id) {
                    Some(n) => crate::texto::una_linea(n),
                    None if !alias.is_empty() => cuentas::servicio(&c.id).to_string(),
                    None => cuentas::nombre(&c.id),
                };
                CuentaAjustes {
                    id: c.id.as_str().into(),
                    nombre: nombre.into(),
                    detalle: detalle.into(),
                    alias: alias.into(),
                    color: if estado == EstadoVisible::Conectada { verde } else { ambar },
                    pausada: matches!(estado, EstadoVisible::EnPausa | EstadoVisible::Pausada(_)),
                    quitar: if servicio == Servicio::Pruebas { t!("Quitar") } else { t!("Cerrar sesión") }.into(),
                }
            })
            .collect();
        total += memoria_servicio;
        let n = cuentas.len();
        let resumen = match (activado, n) {
            (false, _) => t!("desactivado").to_string(),
            (true, 0) => t!("sin cuentas").into(),
            (true, n) => {
                let cuentas = if n == 1 { t!("1 cuenta").to_string() } else { t!("{n} cuentas") };
                // Todas en pausa: no gastan nada.
                if memoria_servicio == 0 {
                    cuentas
                } else {
                    format!("{cuentas} · {}", procesos::texto_memoria(memoria_servicio))
                }
            }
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
        resumen: t!("próximamente").into(),
        cuentas: ModelRc::default(),
    };

    let mut v = vec![proximamente("WhatsApp", "WA"), bloque(Servicio::Telegram, "TG", Servicio::Telegram.etiqueta().1)];
    // Su módulo se compila aparte: puede no estar.
    v.push(if Servicio::Signal.ruta_binario(&crate::carpeta_binarios()).exists() {
        bloque(Servicio::Signal, "SG", Servicio::Signal.etiqueta().1)
    } else {
        proximamente("Signal", "SG")
    });
    // El módulo de pruebas solo sale si hay alguna cuenta suya (al desarrollar).
    if guardadas.iter().any(|c| c.servicio == Servicio::Pruebas) {
        v.push(bloque(Servicio::Pruebas, "PR", Color::from_rgb_u8(0x7a, 0x87, 0x97)));
    }
    (v, total)
}

/// Las ventanas abiertas, que van dentro del proceso de Zumby.
fn ventanas_abiertas(app: &App) -> String {
    let conversaciones = app.conversaciones.borrow();
    let videos = conversaciones.values().filter(|c| c.video_abierto()).count();
    let mut partes = vec![t!("lista de contactos").to_string()];
    let plural = |n: usize, uno: &str, varios: &str| if n == 1 { format!("1 {uno}") } else { format!("{n} {varios}") };
    if !conversaciones.is_empty() {
        partes.push(plural(conversaciones.len(), t!("conversación"), t!("conversaciones")));
    }
    partes.push(t!("Ajustes").into());
    let avisos = app.avisos.cuantos();
    if avisos > 0 {
        partes.push(plural(avisos, t!("aviso"), t!("avisos")));
    }
    if !app.vinculaciones.borrow().is_empty() {
        partes.push(t!("Añadir cuenta").into());
    }
    let total = 2 + conversaciones.len() + avisos + app.vinculaciones.borrow().len();
    let mut texto = t!("Interfaz y núcleo · {total} ventanas: {}", partes.join(", "));
    if videos > 0 {
        texto.push_str(&t!(" · {} dentro del chat", plural(videos, t!("vídeo"), t!("vídeos"))));
    }
    texto
}

fn texto_estado(estado: &EstadoVisible) -> String {
    match estado {
        EstadoVisible::Conectada => t!("conectada").to_string(),
        EstadoVisible::Conectando => t!("conectando…").into(),
        EstadoVisible::SinVincular => t!("sin vincular").into(),
        EstadoVisible::Reconectando(d) => d.clone(),
        EstadoVisible::Pausada(m) => t!("detenida: {e}", e = m),
        EstadoVisible::EnPausa => t!("en pausa").into(),
        EstadoVisible::Parada => t!("parada").into(),
    }
}

/// Lo guardado para un momento (vacío: el de por defecto).
fn valor_sonido(app: &App, evento: Evento) -> String {
    let p = app.prefs();
    match evento {
        Evento::Aviso => p.sonido_aviso.clone(),
        Evento::Chat => p.sonido_chat.clone(),
        Evento::Zumbido => p.sonido_zumbido.clone(),
    }
}
