//! Lo que cambia cuando Zumby está instalado como aplicación: dónde están sus recursos, el registro,
//! las notificaciones del sistema y abrirse al iniciar sesión.

use std::path::{Path, PathBuf};

/// Compilada para distribuir (`herramientas/empaquetar-macos.sh`). Se decide al compilar y no por
/// dónde está el ejecutable: así la app instalada en el equipo de desarrollo no coge sus datos.
pub const DISTRIBUIDA: bool = option_env!("ZUMBY_DISTRIBUIDA").is_some();

/// ¿Se ejecuta desde `Zumby.app`? Sin ella, macOS no deja usar sus notificaciones (la app se
/// cerraría al pedirlas).
pub fn en_paquete() -> bool {
    cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|r| r.to_string_lossy().contains(".app/Contents/MacOS/"))
}

/// Instalada en su sitio: ni desde el `.dmg` ni desde la copia temporal con la que macOS abre lo que
/// aún no se ha movido. Al iniciar sesión se abriría una ruta que ya no existe.
pub fn instalada() -> bool {
    DISTRIBUIDA
        && en_paquete()
        && std::env::current_exe()
            .is_ok_and(|r| !r.starts_with("/Volumes") && !r.to_string_lossy().contains("/AppTranslocation/"))
}

/// Los recursos que van dentro de la aplicación (`binarios`: la carpeta de los ejecutables).
pub fn recursos_incluidos(binarios: &Path) -> PathBuf {
    if cfg!(target_os = "macos") { binarios.join("../Resources") } else { binarios.join("recursos") }
}

/// Abierta desde el Finder no hay terminal: el registro va a `~/Library/Logs/Zumby/zumby.log`, uno
/// por arranque, y se conserva el anterior.
#[cfg(target_os = "macos")]
pub fn registrar_en_fichero() {
    use std::os::fd::AsRawFd;
    let Some(carpeta) = dirs::home_dir().map(|h| h.join("Library/Logs/Zumby")) else { return };
    let _ = std::fs::create_dir_all(&carpeta);
    // Las pruebas de las actualizaciones no tocan el registro de la app instalada.
    let carpeta = if cfg!(feature = "actualizar-pruebas") {
        let Some(datos) = std::env::args().skip_while(|a| a != "--datos").nth(1) else { return };
        PathBuf::from(datos)
    } else {
        carpeta
    };
    let ruta = if cfg!(feature = "actualizar-pruebas") {
        carpeta.join(format!("registro-{}.log", std::process::id()))
    } else {
        carpeta.join("zumby.log")
    };
    let _ = std::fs::rename(&ruta, carpeta.join("zumby-anterior.log"));
    if let Ok(f) = std::fs::File::create(&ruta) {
        // SAFETY: los dos descriptores están abiertos; el de errores pasa a ser una copia del fichero.
        unsafe { libc::dup2(f.as_raw_fd(), libc::STDERR_FILENO) };
    }
}

#[cfg(not(target_os = "macos"))]
pub fn registrar_en_fichero() {}

#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, Ordering};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AnyThread, class, define_class, msg_send, sel};
    use objc2_foundation::{NSArray, NSError, NSString};
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSettings,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    /// El usuario no deja que Zumby notifique (Ajustes del Sistema › Notificaciones).
    static DENEGADAS: AtomicBool = AtomicBool::new(false);
    /// Separa la cuenta y el chat en el identificador de una notificación.
    const SEPARADOR: char = '\u{1f}';

    define_class!(
        // SAFETY: NSObject no pide nada a sus subclases, y esta no tiene `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "ZumbyNotificaciones"]
        struct Delegado;

        // SAFETY: no pide nada.
        unsafe impl NSObjectProtocol for Delegado {}

        // SAFETY: las firmas son las del protocolo.
        unsafe impl UNUserNotificationCenterDelegate for Delegado {
            // Con Zumby delante también se enseñan: si salen es porque ese chat no se está mirando.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn mostrar(
                &self,
                _: &UNUserNotificationCenter,
                _: &UNNotification,
                listo: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                listo.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,));
            }

            // Al pulsarla se abre su conversación.
            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn pulsada(&self, _: &UNUserNotificationCenter, r: &UNNotificationResponse, listo: &DynBlock<dyn Fn()>) {
                let id = r.notification().request().identifier().to_string();
                if let Some((cuenta, chat)) = id.split_once(SEPARADOR) {
                    let (cuenta, chat) = (cuenta.to_string(), chat.to_string());
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                            app.abrir_desde_aviso(&cuenta, &chat);
                        }
                    });
                }
                listo.call(());
            }
        }
    );

    define_class!(
        // SAFETY: NSObject no pide nada a sus subclases, y esta no tiene `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "ZumbyAplicacion"]
        struct Aplicacion;

        impl Aplicacion {
            // Pulsar el icono del Dock o abrir Zumby cuando ya lo está: la lista puede estar cerrada.
            #[unsafe(method(volver:respuesta:))]
            fn volver(&self, _: &NSObject, _: &NSObject) {
                let _ = slint::invoke_from_event_loop(|| {
                    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                        eprintln!("[zumby] abierta otra vez: la lista, delante");
                        app.traer_lista();
                    }
                });
            }

            // ⌘Q o apagar el equipo: el proceso termina aquí, sin volver a `main`.
            #[unsafe(method(terminar:))]
            fn terminar(&self, _: &NSObject) {
                crate::APP.with(|a| {
                    if let Ok(app) = a.try_borrow()
                        && let Some(app) = app.as_ref()
                    {
                        app.guardar_borradores();
                    }
                });
            }
        }
    );

    /// Lo que hace ⌘Q, para probarlo. Con retraso: como desde el menú, fuera de las llamadas de winit.
    pub fn terminar() {
        // SAFETY: desde el hilo principal.
        unsafe {
            let app: Retained<NSObject> = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![&*app, performSelector: sel!(terminate:),
                withObject: std::ptr::null::<NSObject>(), afterDelay: 0.1_f64];
        }
    }

    /// Lo que macOS le dice a la app. Además, le pide que no la duerma con las ventanas cerradas: los
    /// mensajes llegarían tarde.
    pub fn atender_a_macos() {
        thread_local! {
            // Ni el gestor de sucesos ni el centro de avisos lo retienen.
            static APLICACION: Retained<Aplicacion> = {
                // SAFETY: `init` de NSObject.
                unsafe { msg_send![Aplicacion::alloc(), init] }
            };
        }
        // «aevt» y «rapp»: volver a abrir la app.
        const CLASE: u32 = u32::from_be_bytes(*b"aevt");
        const VOLVER: u32 = u32::from_be_bytes(*b"rapp");
        /// `NSActivityUserInitiatedAllowingIdleSystemSleep`: el equipo sí se puede dormir.
        const ACTIVIDAD: u64 = 0x00EF_FFFF;
        // SAFETY: las firmas son las de Foundation, en el hilo principal. El objeto vive lo que el
        // hilo, y los métodos existen en su clase.
        APLICACION.with(|a| unsafe {
            let sucesos: Retained<NSObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
            let _: () = msg_send![&*sucesos, setEventHandler: &**a, andSelector: sel!(volver:respuesta:),
                forEventClass: CLASE, andEventID: VOLVER];
            let avisos: Retained<NSObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
            let nombre = NSString::from_str("NSApplicationWillTerminateNotification");
            let _: () = msg_send![&*avisos, addObserver: &**a, selector: sel!(terminar:), name: &*nombre,
                object: std::ptr::null::<NSObject>()];
            let proceso: Retained<NSObject> = msg_send![class!(NSProcessInfo), processInfo];
            let motivo = NSString::from_str("Recibir mensajes");
            let actividad: Retained<NSObject> =
                msg_send![&*proceso, beginActivityWithOptions: ACTIVIDAD, reason: &*motivo];
            // Hasta que se cierre Zumby.
            std::mem::forget(actividad);
        });
    }

    /// Prepara las notificaciones y, la primera vez, macOS pregunta si se permiten. `listo` recibe si
    /// se puede (desde otro hilo).
    pub fn preparar_notificaciones(listo: impl Fn(bool) + Send + 'static) {
        if !super::en_paquete() {
            return listo(false);
        }
        thread_local! {
            // El centro no lo retiene.
            static DELEGADO: Retained<Delegado> = {
                // SAFETY: `init` de NSObject.
                unsafe { msg_send![Delegado::alloc(), init] }
            };
        }
        let centro = UNUserNotificationCenter::currentNotificationCenter();
        DELEGADO.with(|d| centro.setDelegate(Some(ProtocolObject::from_ref(&**d))));
        let respuesta = RcBlock::new(move |si: Bool, error: *mut NSError| {
            // SAFETY: nulo o un error válido durante la llamada.
            if let Some(e) = unsafe { error.as_ref() } {
                eprintln!("[zumby] notificaciones del sistema: {}", e.localizedDescription());
            }
            DENEGADAS.store(!si.as_bool(), Ordering::Relaxed);
            listo(si.as_bool());
        });
        centro.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &respuesta);
    }

    pub fn notificaciones_denegadas() -> bool {
        DENEGADAS.load(Ordering::Relaxed)
    }

    /// Mira si macOS deja notificar ahora mismo, sin preguntar nada: se puede cambiar en Ajustes del
    /// Sistema con Zumby abierto. `listo` lo recibe en otro hilo.
    pub fn mirar_permiso(listo: impl Fn(bool) + Send + 'static) {
        if !super::en_paquete() {
            return listo(false);
        }
        let respuesta = RcBlock::new(move |ajustes: NonNull<UNNotificationSettings>| {
            // SAFETY: válido durante la llamada.
            let estado = unsafe { ajustes.as_ref() }.authorizationStatus();
            DENEGADAS.store(estado == UNAuthorizationStatus::Denied, Ordering::Relaxed);
            listo(estado == UNAuthorizationStatus::Authorized || estado == UNAuthorizationStatus::Provisional);
        });
        UNUserNotificationCenter::currentNotificationCenter().getNotificationSettingsWithCompletionHandler(&respuesta);
    }

    /// Abre Ajustes del Sistema por las notificaciones de Zumby.
    pub fn abrir_ajustes_de_notificaciones() {
        let sitio = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.klausus.zumby";
        if let Err(e) = std::process::Command::new("/usr/bin/open").arg(sitio).spawn() {
            eprintln!("[zumby] no se pudieron abrir los Ajustes del Sistema: {e}");
        }
    }

    fn identificador(cuenta: &str, chat: &str) -> Retained<NSString> {
        NSString::from_str(&format!("{cuenta}{SEPARADOR}{chat}"))
    }

    /// Una por chat: la nueva sustituye a la que hubiera. Sin sonido, que pone Zumby el suyo.
    pub fn notificar(cuenta: &str, chat: &str, titulo: &str, texto: &str) {
        if !super::en_paquete() {
            return;
        }
        let contenido = UNMutableNotificationContent::new();
        contenido.setTitle(&NSString::from_str(titulo));
        contenido.setBody(&NSString::from_str(texto));
        let peticion = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &identificador(cuenta, chat),
            &contenido,
            None,
        );
        let hecho = RcBlock::new(|error: *mut NSError| {
            // SAFETY: nulo o un error válido durante la llamada.
            if let Some(e) = unsafe { error.as_ref() } {
                eprintln!("[zumby] no se pudo mostrar la notificación: {}", e.localizedDescription());
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&peticion, Some(&hecho));
    }

    /// Quita la de un chat del centro de notificaciones (se ha abierto).
    pub fn quitar_notificacion(cuenta: &str, chat: &str) {
        if super::en_paquete() {
            let ids = NSArray::from_retained_slice(&[identificador(cuenta, chat)]);
            UNUserNotificationCenter::currentNotificationCenter().removeDeliveredNotificationsWithIdentifiers(&ids);
        }
    }

    /// ¿Se abre al iniciar sesión? Lo sabe macOS (también se cambia en Ajustes del Sistema › Ítems de
    /// inicio). `None` si no está instalada.
    pub fn al_iniciar() -> Option<bool> {
        // SAFETY: sin requisitos.
        super::en_paquete().then(|| unsafe { SMAppService::mainAppService().status() } == SMAppServiceStatus::Enabled)
    }

    pub fn poner_al_iniciar(si: bool) -> Result<(), String> {
        // SAFETY: sin requisitos.
        let hecho = unsafe {
            let s = SMAppService::mainAppService();
            if si { s.registerAndReturnError() } else { s.unregisterAndReturnError() }
        };
        hecho.map_err(|e| e.localizedDescription().to_string())
    }
}

#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(not(target_os = "macos"))]
mod otros {
    pub fn atender_a_macos() {}
    pub fn preparar_notificaciones(listo: impl Fn(bool) + Send + 'static) {
        listo(true);
    }
    pub fn notificaciones_denegadas() -> bool {
        false
    }
    pub fn mirar_permiso(listo: impl Fn(bool) + Send + 'static) {
        listo(true);
    }
    pub fn abrir_ajustes_de_notificaciones() {}
    pub fn quitar_notificacion(_: &str, _: &str) {}
    /// Pendiente en Windows y Linux.
    pub fn al_iniciar() -> Option<bool> {
        None
    }
    pub fn poner_al_iniciar(_: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(not(target_os = "macos"))]
pub use otros::*;
