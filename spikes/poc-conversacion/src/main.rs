//! Fase 0.1 (CLAUDE.md §13): prueba de concepto de la ventana de conversación en Slint.
//!
//! Uso: `cargo run --release -p poc-conversacion -- [opciones]`
//!   --ventanas N          abre N ventanas de conversación (por defecto 1)
//!   --mensajes N          mensajes por ventana (por defecto 1000)
//!   --emojis PAQUETE      noto (por defecto, CBDT), noto-sbix, colrv1 o sistema
//!   --temblor-contenido   tiembla el contenido en vez de la ventana (lo de Wayland)
//!   --inicio              no baja al final de la conversación al abrir
//!   --captura RUTA.png    guarda una captura de la primera ventana y sale
//!   --salir-tras S        sale a los S segundos (para medir)
//!   --sin-animacion       no anima el sticker (para medir su coste)
//!   --desplazar           desplaza la lista sin parar a 60 pasos/s (para medir el scroll)
//!   --revisar "TEXTO"     pasa el corrector a TEXTO, muestra el resultado y sale
//!   --simular-escritura T escribe T en el cuadro al arrancar (prueba el corrector sin teclado)
//!   --abrir-videos MODO   integrado (dentro del chat, por defecto), ventana, vlc o navegador
//!   --pulsar-video MODO   al arrancar, abre el vídeo local con ese modo (para probar sin ratón)
//!   --cerrar-video S      cierra el vídeo a los S s de arrancar (para medir lo que se libera)
//!   --sacar-video MODO    a los 4 s de arrancar, saca el vídeo del chat (ventana o vlc)
//!   --ciclos-video N      abre el vídeo dentro del chat N veces: 3 s abierto y 2 s cerrado
//!                         (para medir si la memoria crece)
//!   --render cpu|gpu      cpu: renderizador por software (por defecto; menos RAM, más CPU)
//!                         gpu: aceleración gráfica con OpenGL (más RAM, menos CPU)
//!
//! `SLINT_BACKEND` tiene prioridad sobre `--render` (p. ej. `SLINT_BACKEND=winit-skia`).

slint::include_modules!();

mod corrector;
mod datos;
mod markdown;
mod medios;
mod video;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Model, ModelRc, PhysicalPosition, SharedString, Timer, TimerMode, VecModel};

/// Renderizado elegido por el usuario (CLAUDE.md §2). Se aplica al arrancar.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Render {
    /// Renderizador por software: menos RAM, más CPU al animar o desplazar.
    Cpu,
    /// Aceleración gráfica (OpenGL, femtovg): menos CPU, unos 50 MB más por ventana.
    Gpu,
}

/// Vueltas que da un sticker animado antes de pararse (como WhatsApp).
const VUELTAS_STICKER: u32 = 3;
/// Espera desde la última tecla antes de pasar el corrector.
const RETARDO_CORRECTOR: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq, Debug)]
enum PaqueteEmojis {
    Sistema,
    Noto,
    NotoColrv1,
    /// Noto convertida a sbix (el formato de Apple), que también dibuja Skia en macOS.
    NotoSbix,
}

struct Opciones {
    ventanas: usize,
    mensajes: usize,
    paquete: PaqueteEmojis,
    temblor_contenido: bool,
    inicio: bool,
    captura: Option<PathBuf>,
    salir_tras: Option<u64>,
    sin_animacion: bool,
    desplazar: bool,
    render: Render,
    simular_escritura: Option<String>,
    modo_video: video::ModoVideo,
    pulsar_video: Option<String>,
    cerrar_video: Option<u64>,
    sacar_video: Option<String>,
    ciclos_video: Option<u32>,
}

fn opciones() -> Opciones {
    let mut o = Opciones {
        ventanas: 1,
        mensajes: 1000,
        paquete: PaqueteEmojis::Noto,
        // En Wayland no se puede mover la ventana: se usa la alternativa.
        temblor_contenido: std::env::var_os("WAYLAND_DISPLAY").is_some(),
        inicio: false,
        captura: None,
        salir_tras: None,
        sin_animacion: false,
        desplazar: false,
        render: Render::Cpu,
        simular_escritura: None,
        // Por defecto, junto al chat (decidido el 15/12/2026).
        modo_video: video::ModoVideo::Integrado,
        pulsar_video: None,
        cerrar_video: None,
        sacar_video: None,
        ciclos_video: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ventanas" => o.ventanas = args.next().and_then(|v| v.parse().ok()).unwrap_or(1).max(1),
            "--mensajes" => o.mensajes = args.next().and_then(|v| v.parse().ok()).unwrap_or(1000),
            "--emojis" => {
                o.paquete = match args.next().as_deref() {
                    Some("sistema") => PaqueteEmojis::Sistema,
                    Some("colrv1") => PaqueteEmojis::NotoColrv1,
                    Some("noto-sbix") => PaqueteEmojis::NotoSbix,
                    _ => PaqueteEmojis::Noto,
                }
            }
            "--temblor-contenido" => o.temblor_contenido = true,
            "--inicio" => o.inicio = true,
            "--sin-animacion" => o.sin_animacion = true,
            "--desplazar" => o.desplazar = true,
            "--revisar" => {
                args.next();
            }
            "--simular-escritura" => o.simular_escritura = args.next(),
            "--pulsar-video" => o.pulsar_video = args.next(),
            "--sacar-video" => o.sacar_video = args.next(),
            "--ciclos-video" => o.ciclos_video = args.next().and_then(|s| s.parse().ok()),
            "--cerrar-video" => o.cerrar_video = args.next().and_then(|s| s.parse().ok()),
            "--abrir-videos" => {
                o.modo_video =
                    args.next().as_deref().and_then(video::ModoVideo::desde).unwrap_or(video::ModoVideo::Integrado)
            }
            "--render" => {
                o.render = match args.next().as_deref() {
                    Some("gpu") => Render::Gpu,
                    _ => Render::Cpu,
                }
            }
            "--captura" => o.captura = args.next().map(PathBuf::from),
            "--salir-tras" => o.salir_tras = args.next().and_then(|v| v.parse().ok()),
            otro => eprintln!("[poc] opción desconocida: {otro}"),
        }
    }
    o
}

/// Recursos de prueba descargados o generados (no van al repositorio).
fn carpeta_recursos() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../datos-dev/descargas")
}

/// Registra la fuente del paquete de emojis como familia genérica `Emoji`: parley la usa
/// para todos los grupos de emojis (CLAUDE.md §10).
fn registrar_emojis(paquete: PaqueteEmojis, carpeta: &Path) -> Result<(), Box<dyn Error>> {
    use slint::fontique_012::fontique;
    let fichero = match paquete {
        PaqueteEmojis::Sistema => return Ok(()),
        PaqueteEmojis::Noto => "NotoColorEmoji.ttf",
        PaqueteEmojis::NotoColrv1 => "Noto-COLRv1.ttf",
        PaqueteEmojis::NotoSbix => "NotoColorEmoji-sbix.ttf",
    };
    let datos = std::fs::read(carpeta.join(fichero))?;
    let mut coleccion = slint::fontique_012::shared_collection();
    let fuentes = coleccion.register_fonts(fontique::Blob::new(std::sync::Arc::new(datos)), None);
    coleccion.set_generic_families(fontique::GenericFamily::Emoji, fuentes.iter().map(|(familia, _)| *familia));
    Ok(())
}

/// Lo que comparten todas las ventanas.
struct Compartido {
    /// Cola del hilo del corrector.
    corrector: mpsc::Sender<PeticionCorrector>,
    audio: medios::Audio,
    temblor_contenido: bool,
}

struct PeticionCorrector {
    texto: String,
    ventana: slint::Weak<VentanaConversacion>,
}

/// El corrector tarda ~60 ms en sugerir: corre en su propio hilo para no frenar la interfaz.
fn hilo_corrector(corrector: corrector::Corrector) -> mpsc::Sender<PeticionCorrector> {
    let (tx, rx) = mpsc::channel::<PeticionCorrector>();
    std::thread::Builder::new()
        .name("corrector".into())
        .spawn(move || {
            while let Ok(peticion) = rx.recv() {
                let t = Instant::now();
                let dudosas = corrector.revisar(&peticion.texto, 4);
                eprintln!("[poc] corrector: {} dudosas en {:?} (en su hilo)", dudosas.len(), t.elapsed());
                let texto = peticion.texto;
                let _ = peticion.ventana.upgrade_in_event_loop(move |v| {
                    // Si el usuario ha seguido escribiendo, el resultado ya no vale.
                    if v.get_borrador().as_str() == texto {
                        poner_dudosas(&v, dudosas);
                    }
                });
            }
        })
        .expect("no se pudo crear el hilo del corrector");
    tx
}

/// Estado de la animación del sticker en una ventana.
#[derive(Default)]
struct AnimacionSticker {
    fotograma: Cell<usize>,
    vueltas_pendientes: Cell<u32>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let op = opciones();
    let carpeta = carpeta_recursos();

    if let Some(texto) = std::env::args().skip_while(|a| a != "--revisar").nth(1) {
        let corrector = corrector::Corrector::cargar(&carpeta)?;
        let t = Instant::now();
        let dudosas = corrector.revisar(&texto, 4);
        println!("Revisado en {:?}:", t.elapsed());
        for d in dudosas {
            println!("  {} → {}", d.palabra, d.sugerencias.join(", "));
        }
        return Ok(());
    }

    // Renderizado elegido por el usuario. Se decide antes de crear ninguna ventana, así que
    // cambiarlo exige reiniciar la app. SLINT_BACKEND tiene prioridad (para pruebas).
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let renderizador = match op.render {
            Render::Cpu => "software",
            Render::Gpu => "femtovg",
        };
        slint::BackendSelector::new().backend_name("winit".into()).renderer_name(renderizador.into()).select()?;
        eprintln!("[poc] render: {:?} ({renderizador})", op.render);
    }

    let t = Instant::now();
    registrar_emojis(op.paquete, &carpeta)?;
    eprintln!("[poc] emojis: {:?} (registrados en {:?})", op.paquete, t.elapsed());

    let t = Instant::now();
    let corrector = corrector::Corrector::cargar(&carpeta)?;
    eprintln!("[poc] diccionario es_ES cargado en {:?}", t.elapsed());

    let sticker = medios::cargar_sticker(&carpeta.join("sticker.webp"))?;
    let audio = medios::Audio::nuevo(&carpeta.join("nota.ogg"));
    let compartido =
        Rc::new(Compartido { corrector: hilo_corrector(corrector), audio, temblor_contenido: op.temblor_contenido });

    let mut ventanas = Vec::new();
    for i in 0..op.ventanas {
        ventanas.push(crear_ventana(i, &op, &compartido, &sticker)?);
    }

    // Animación del sticker: un solo temporizador. Cada ventana da VUELTAS_STICKER vueltas y
    // se para; vuelve a empezar al pasar el ratón por encima. Solo avanza en ventanas visibles
    // y, dentro de ellas, solo se redibuja si el sticker está en pantalla (la lista es virtual).
    let animacion = Timer::default();
    {
        let ventanas: Vec<_> = ventanas.iter().map(|(v, a)| (v.as_weak(), a.clone())).collect();
        let fotogramas = sticker.fotogramas.clone();
        animacion.start(TimerMode::Repeated, sticker.retardo, move || {
            for (v, anim) in &ventanas {
                let Some(v) = v.upgrade() else { continue };
                if anim.vueltas_pendientes.get() == 0 || !v.window().is_visible() || v.window().is_minimized() {
                    continue;
                }
                let siguiente = (anim.fotograma.get() + 1) % fotogramas.len();
                if siguiente == 0 {
                    anim.vueltas_pendientes.set(anim.vueltas_pendientes.get() - 1);
                }
                anim.fotograma.set(siguiente);
                v.global::<Recursos>().set_sticker(fotogramas[siguiente].clone());
            }
        });
    }
    let ventanas: Vec<VentanaConversacion> = ventanas.into_iter().map(|(v, _)| v).collect();

    // Estado de la nota de voz (icono y progreso). Solo toca las ventanas si algo cambia,
    // para no redibujar en reposo.
    let estado_nota = Timer::default();
    {
        let debiles: Vec<_> = ventanas.iter().map(|v| v.as_weak()).collect();
        let c = compartido.clone();
        let anterior = Cell::new(medios::EstadoNota::default());
        estado_nota.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            let estado = c.audio.estado_nota();
            if estado == anterior.get() {
                return;
            }
            anterior.set(estado);
            for v in debiles.iter().filter_map(|d| d.upgrade()) {
                let r = v.global::<Recursos>();
                r.set_nota_sonando(estado.sonando);
                r.set_nota_progreso(estado.progreso);
            }
        });
    }

    let _captura = op.captura.clone().map(|ruta| {
        let v = ventanas[0].as_weak();
        let t = Timer::default();
        t.start(TimerMode::SingleShot, Duration::from_millis(2500), move || {
            if let Some(v) = v.upgrade() {
                match guardar_captura(&v, &ruta) {
                    Ok(()) => eprintln!("[poc] captura guardada en {}", ruta.display()),
                    Err(e) => eprintln!("[poc] no se pudo guardar la captura: {e}"),
                }
            }
            let _ = slint::quit_event_loop();
        });
        t
    });
    let _desplazamiento = op.desplazar.then(|| {
        let debiles: Vec<_> = ventanas.iter().map(|v| v.as_weak()).collect();
        let t = Timer::default();
        t.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            for v in debiles.iter().filter_map(|d| d.upgrade()) {
                v.invoke_desplazar(12.0);
            }
        });
        t
    });
    if let Some(modo) = op.pulsar_video.clone() {
        let v = ventanas[0].as_weak();
        Timer::single_shot(Duration::from_millis(1000), move || {
            if let Some(v) = v.upgrade() {
                v.invoke_abrir_video(modo.as_str().into());
            }
        });
    }
    let _ciclos = op.ciclos_video.map(|total| {
        let v = ventanas[0].as_weak();
        let paso = Cell::new(0u32);
        let inicio = Instant::now();
        let t = Timer::default();
        // Cada segundo: en el 0 de cada ciclo de 5 s se abre, en el 3 se cierra.
        t.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            let Some(v) = v.upgrade() else { return };
            let n = paso.get();
            paso.set(n + 1);
            let (ciclo, segundo) = (n / 5, n % 5);
            if ciclo >= total {
                if segundo == 0 {
                    eprintln!("[poc] ciclos terminados a los {:?}", inicio.elapsed());
                }
                return;
            }
            match segundo {
                0 => v.invoke_abrir_video("integrado".into()),
                3 => {
                    v.invoke_cerrar_video();
                    eprintln!("[poc] ciclo {} cerrado a los {:.0?}", ciclo + 1, inicio.elapsed());
                }
                _ => {}
            }
        });
        t
    });
    if let Some(modo) = op.sacar_video.clone() {
        let v = ventanas[0].as_weak();
        Timer::single_shot(Duration::from_secs(4), move || {
            if let Some(v) = v.upgrade() {
                v.invoke_sacar_video(modo.as_str().into());
            }
        });
    }
    if let Some(segundos) = op.cerrar_video {
        let v = ventanas[0].as_weak();
        Timer::single_shot(Duration::from_secs(segundos), move || {
            if let Some(v) = v.upgrade() {
                v.invoke_cerrar_video();
                eprintln!("[poc] vídeo cerrado");
            }
        });
    }
    if let Some(texto) = op.simular_escritura.clone() {
        let v = ventanas[0].as_weak();
        Timer::single_shot(Duration::from_millis(800), move || {
            if let Some(v) = v.upgrade() {
                v.set_borrador(texto.as_str().into());
                v.invoke_texto_cambiado(texto.as_str().into());
            }
        });
    }
    let _salida = op.salir_tras.map(|s| {
        let t = Timer::default();
        t.start(TimerMode::SingleShot, Duration::from_secs(s), || {
            let _ = slint::quit_event_loop();
        });
        t
    });

    slint::run_event_loop()?;
    Ok(())
}

fn crear_ventana(
    numero: usize,
    op: &Opciones,
    compartido: &Rc<Compartido>,
    sticker: &medios::Sticker,
) -> Result<(VentanaConversacion, Rc<AnimacionSticker>), Box<dyn Error>> {
    let v = VentanaConversacion::new()?;

    let t = Instant::now();
    let mensajes = Rc::new(VecModel::from(datos::generar(op.mensajes)));
    if numero == 0 {
        eprintln!("[poc] {} mensajes preparados (entidades → markdown → StyledText) en {:?}", op.mensajes, t.elapsed());
    }
    v.set_mensajes(ModelRc::from(mensajes.clone()));
    v.set_escribiendo("Ana García está escribiendo un mensaje...".into());
    v.global::<Recursos>().set_sticker(sticker.fotogramas[0].clone());
    let desplazamiento = 36.0 * numero as f32;
    v.window().set_position(slint::LogicalPosition::new(120.0 + desplazamiento, 70.0 + desplazamiento));

    let debil = v.as_weak();
    // Visor de vídeo dentro de esta ventana (opción "integrado").
    let integrado = Rc::new(video::Integrado::default());

    v.on_arrastrar({
        let d = debil.clone();
        move || {
            if let Some(v) = d.upgrade() {
                v.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            }
        }
    });
    v.on_minimizar({
        let d = debil.clone();
        move || {
            if let Some(v) = d.upgrade() {
                v.window().set_minimized(true);
            }
        }
    });
    v.on_cerrar({
        let d = debil.clone();
        let a = integrado.clone();
        move || {
            a.cerrar();
            if let Some(v) = d.upgrade() {
                let _ = v.hide();
            }
        }
    });
    v.on_enlace(|url| eprintln!("[poc] enlace pulsado: {url} (en la app se abrirá en el navegador)"));

    let animacion = Rc::new(AnimacionSticker::default());
    animacion.vueltas_pendientes.set(if op.sin_animacion { 0 } else { VUELTAS_STICKER });
    v.on_animar_sticker({
        let a = animacion.clone();
        move || {
            if a.vueltas_pendientes.get() == 0 {
                a.vueltas_pendientes.set(VUELTAS_STICKER);
            }
        }
    });
    // Vídeo y YouTube: se abren como diga el ajuste (o el menú contextual).
    if let Ok(miniatura) = slint::Image::load_from_path(&carpeta_recursos().join("video-miniatura.png")) {
        v.global::<Recursos>().set_miniatura_video(miniatura);
    }
    v.global::<Recursos>().set_vlc_disponible(video::vlc().is_some());
    let modo_por_defecto = op.modo_video;
    v.on_abrir_video({
        let (d, a) = (debil.clone(), integrado.clone());
        move |modo| {
            let medio = video::Medio::Local(carpeta_recursos().join("video.mp4"));
            abrir_medio(&d, &a, video::ModoVideo::desde(&modo).unwrap_or(modo_por_defecto), &medio);
        }
    });
    v.on_abrir_youtube({
        let (d, a) = (debil.clone(), integrado.clone());
        move |modo| {
            let medio = video::Medio::YouTube(VIDEO_YOUTUBE);
            abrir_medio(&d, &a, video::ModoVideo::desde(&modo).unwrap_or(modo_por_defecto), &medio);
        }
    });
    v.on_cerrar_video({
        let (d, a) = (debil.clone(), integrado.clone());
        move || cerrar_integrado(&d, &a)
    });
    // Sacar el vídeo del chat: se pregunta por qué segundo va y se sigue desde ahí.
    v.on_sacar_video({
        let (d, a) = (debil.clone(), integrado.clone());
        move |modo| {
            let d = d.clone();
            a.tiempo(move |segundo| {
                let modo = modo.clone();
                let _ = d.upgrade_in_event_loop(move |v| v.invoke_continuar_fuera(modo, segundo as f32));
            });
        }
    });
    v.on_continuar_fuera({
        let (d, a) = (debil.clone(), integrado.clone());
        move |modo, segundo| {
            let Some(medio) = a.medio() else { return };
            cerrar_integrado(&d, &a);
            let segundo = f64::from(segundo);
            eprintln!("[poc] vídeo sacado del chat a {modo} en el segundo {segundo:.1}");
            let error = match modo.as_str() {
                "vlc" => video::abrir_vlc(&medio, segundo).err(),
                _ => {
                    video::abrir_ventana(&medio, segundo);
                    None
                }
            };
            if let Some(e) = error {
                eprintln!("[poc] no se pudo abrir con VLC ({e}); se abre en ventana aparte");
                video::abrir_ventana(&medio, segundo);
            }
        }
    });
    // Al cambiar el tamaño de la ventana, el visor se recoloca sobre su hueco. Se hace un
    // instante después, cuando Slint ya ha recalculado la disposición.
    v.window().on_winit_window_event({
        let (d, a) = (debil.clone(), integrado.clone());
        move |_, evento| {
            if matches!(evento, winit::event::WindowEvent::Resized(_)) && a.abierto() {
                let (d, a) = (d.clone(), a.clone());
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(v) = d.upgrade() {
                        a.colocar(hueco_video(&v));
                    }
                });
            }
            EventResult::Propagate
        }
    });

    v.on_reproducir_nota({
        let c = compartido.clone();
        move || c.audio.alternar_nota()
    });

    // Corrector ortográfico: se lanza RETARDO_CORRECTOR después de la última tecla.
    let espera_corrector = Rc::new(Timer::default());
    v.on_texto_cambiado({
        let d = debil.clone();
        let c = compartido.clone();
        let espera = espera_corrector.clone();
        move |_| {
            let (d, c) = (d.clone(), c.clone());
            espera.start(TimerMode::SingleShot, RETARDO_CORRECTOR, move || {
                if let Some(v) = d.upgrade() {
                    pedir_correccion(&v, &c);
                }
            });
        }
    });
    v.on_reemplazar({
        let d = debil.clone();
        let c = compartido.clone();
        move |palabra, nueva| {
            if let Some(v) = d.upgrade() {
                let texto = corrector::reemplazar(&v.get_borrador(), &palabra, &nueva);
                v.set_borrador(SharedString::from(texto.as_str()));
                pedir_correccion(&v, &c);
            }
        }
    });

    // Enviar.
    v.on_enviar({
        let d = debil.clone();
        let m = mensajes.clone();
        move |texto| {
            let texto = texto.trim();
            let Some(v) = d.upgrade() else { return };
            if texto.is_empty() {
                return;
            }
            let cabecera = !ultimo_es_propio(&m);
            m.push(datos::propio(texto, "ahora", cabecera));
            v.set_borrador(SharedString::new());
            v.set_dudosas(ModelRc::default());
            ir_al_final(&v);
        }
    });

    // Zumbido: tiembla, suena y, a los 3 s, Ana responde con otro (para probar el recibido).
    let temblor = Rc::new(Temblor::default());
    let espera = Rc::new(Timer::default());
    v.on_zumbido({
        let d = debil.clone();
        let m = mensajes.clone();
        let c = compartido.clone();
        move || {
            let Some(v) = d.upgrade() else { return };
            m.push(datos::sistema("Has enviado un zumbido.", "ahora"));
            ir_al_final(&v);
            c.audio.zumbido();
            temblar(&v, &temblor, c.temblor_contenido);
            cuenta_atras(&v, &espera, 10);

            let (d, m, c, temblor) = (d.clone(), m.clone(), c.clone(), temblor.clone());
            Timer::single_shot(Duration::from_secs(3), move || {
                if let Some(v) = d.upgrade() {
                    m.push(datos::sistema("Ana García te ha enviado un zumbido.", "ahora"));
                    ir_al_final(&v);
                    c.audio.zumbido();
                    temblar(&v, &temblor, c.temblor_contenido);
                }
            });
        }
    });

    v.show()?;
    if !op.inicio {
        ir_al_final(&v);
    }
    Ok((v, animacion))
}

/// Vídeo de prueba de YouTube (el de la documentación de la IFrame API).
const VIDEO_YOUTUBE: &str = "M7lc1UVf-VE";

/// Lo que se ensancha la ventana al abrir un vídeo dentro (igual que el panel en el `.slint`).
const ANCHO_PANEL_VIDEO: f32 = 560.0;

/// Dónde va el webview: el hueco negro del panel de vídeo, en píxeles lógicos.
fn hueco_video(v: &VentanaConversacion) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(v.get_hueco_x(), v.get_hueco_y()).into(),
        size: wry::dpi::LogicalSize::new(v.get_hueco_ancho().max(1.0), v.get_hueco_alto().max(1.0)).into(),
    }
}

fn ensanchar(v: &VentanaConversacion, cuanto: f32) {
    let tamano = v.window().size().to_logical(v.window().scale_factor());
    v.window().set_size(slint::LogicalSize::new(tamano.width + cuanto, tamano.height));
}

fn cerrar_integrado(ventana: &slint::Weak<VentanaConversacion>, integrado: &video::Integrado) {
    integrado.cerrar();
    if let Some(v) = ventana.upgrade()
        && v.get_video_integrado()
    {
        v.set_video_integrado(false);
        ensanchar(&v, -ANCHO_PANEL_VIDEO);
    }
}

fn abrir_medio(
    ventana: &slint::Weak<VentanaConversacion>,
    integrado: &Rc<video::Integrado>,
    modo: video::ModoVideo,
    medio: &video::Medio,
) {
    use video::ModoVideo::*;
    let Some(v) = ventana.upgrade() else { return };
    eprintln!("[poc] abrir vídeo: {modo:?}");
    let error = match modo {
        Ventana => {
            video::abrir_ventana(medio, 0.0);
            None
        }
        // Linux: las vistas hijas de WebKitGTK solo van en X11 y necesitan el bucle de GTK.
        Integrado if cfg!(target_os = "linux") => {
            video::abrir_ventana(medio, 0.0);
            None
        }
        Integrado => {
            v.set_titulo_video(medio.titulo().into());
            if !v.get_video_integrado() {
                v.set_video_integrado(true);
                ensanchar(&v, ANCHO_PANEL_VIDEO);
            }
            // Se crea cuando Slint ya ha dispuesto el panel (su hueco tiene medidas).
            let (d, a) = (ventana.clone(), integrado.clone());
            let medio = medio.clone();
            Timer::single_shot(Duration::from_millis(50), move || {
                let Some(v) = d.upgrade() else { return };
                if let Err(e) = a.abrir(v.window(), &medio, hueco_video(&v)) {
                    eprintln!("[poc] no se pudo meter el visor en el chat ({e}); se abre en ventana aparte");
                    cerrar_integrado(&d, &a);
                    video::abrir_ventana(&medio, 0.0);
                }
            });
            None
        }
        Vlc => video::abrir_vlc(medio, 0.0).err(),
        Navegador => video::abrir_navegador(medio).err(),
    };
    if let Some(e) = error {
        eprintln!("[poc] no se pudo abrir con {modo:?} ({e}); se abre en ventana aparte");
        video::abrir_ventana(medio, 0.0);
    }
}

fn ultimo_es_propio(m: &VecModel<Mensaje>) -> bool {
    m.row_count()
        .checked_sub(1)
        .and_then(|i| m.row_data(i))
        .is_some_and(|ultimo| ultimo.propio && ultimo.tipo != TipoMensaje::Sistema)
}

fn pedir_correccion(v: &VentanaConversacion, c: &Compartido) {
    let peticion = PeticionCorrector { texto: v.get_borrador().to_string(), ventana: v.as_weak() };
    let _ = c.corrector.send(peticion);
}

fn poner_dudosas(v: &VentanaConversacion, dudosas: Vec<corrector::Dudosa>) {
    let filas: Vec<Dudosa> = dudosas
        .into_iter()
        .map(|d| Dudosa {
            palabra: d.palabra.into(),
            sugerencias: ModelRc::new(VecModel::from(
                d.sugerencias.into_iter().map(SharedString::from).collect::<Vec<_>>(),
            )),
        })
        .collect();
    v.set_dudosas(ModelRc::new(VecModel::from(filas)));
}

/// Baja al final de la lista. Se repite unas veces porque la lista virtual va ajustando su
/// altura estimada a medida que crea filas.
fn ir_al_final(v: &VentanaConversacion) {
    for retraso in [10u64, 80, 250] {
        let d = v.as_weak();
        Timer::single_shot(Duration::from_millis(retraso), move || {
            if let Some(v) = d.upgrade() {
                v.invoke_ir_al_final();
            }
        });
    }
}

/// Cuenta atrás del botón Zumbido (límite de uno cada pocos segundos, CLAUDE.md §8).
fn cuenta_atras(v: &VentanaConversacion, timer: &Rc<Timer>, segundos: i32) {
    v.set_segundos_espera(segundos);
    let d = v.as_weak();
    let t = Rc::downgrade(timer);
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(v) = d.upgrade() else { return };
        let quedan = v.get_segundos_espera() - 1;
        v.set_segundos_espera(quedan.max(0));
        if quedan <= 0
            && let Some(t) = t.upgrade()
        {
            t.stop();
        }
    });
}

#[derive(Default)]
struct Temblor {
    timer: Timer,
    inicio: RefCell<Option<(Instant, PhysicalPosition)>>,
}

/// La ventana tiembla unos 500 ms (CLAUDE.md §8). Con `contenido`, se desplaza el contenido
/// dentro de la ventana, que es lo que se hará en Wayland.
fn temblar(v: &VentanaConversacion, temblor: &Rc<Temblor>, contenido: bool) {
    if temblor.timer.running() {
        return;
    }
    *temblor.inicio.borrow_mut() = Some((Instant::now(), v.window().position()));
    let d = v.as_weak();
    let t = Rc::downgrade(temblor);
    temblor.timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let (Some(v), Some(t)) = (d.upgrade(), t.upgrade()) else { return };
        let Some((inicio, origen)) = *t.inicio.borrow() else { return };
        let ms = inicio.elapsed().as_secs_f32() * 1000.0;
        if ms >= 500.0 {
            if contenido {
                v.set_sacudida_x(0.0);
            } else {
                v.window().set_position(origen);
            }
            t.timer.stop();
            return;
        }
        let fuerza = 1.0 - ms / 500.0;
        let dx = (ms / 18.0).sin() * 9.0 * fuerza;
        let dy = (ms / 23.0).cos() * 4.0 * fuerza;
        if contenido {
            v.set_sacudida_x(dx);
        } else {
            let escala = v.window().scale_factor();
            v.window()
                .set_position(PhysicalPosition::new(origen.x + (dx * escala) as i32, origen.y + (dy * escala) as i32));
        }
    });
}

fn guardar_captura(v: &VentanaConversacion, ruta: &Path) -> Result<(), Box<dyn Error>> {
    let captura = v.window().take_snapshot()?;
    let imagen = image::RgbaImage::from_raw(captura.width(), captura.height(), captura.as_bytes().to_vec())
        .ok_or("la captura no tiene el tamaño esperado")?;
    imagen.save(ruta)?;
    Ok(())
}
