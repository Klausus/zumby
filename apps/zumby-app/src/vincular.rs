//! La ventana de añadir o volver a vincular una cuenta (`ui/vincular.slint`, como
//! `VincularCuenta.dc.html`): servicio, nombre de la cuenta y QR o, con «Usar número», el número
//! de teléfono y el código; y la contraseña si la cuenta tiene verificación en dos pasos.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, VecModel};
use zumby_core::protocolo::CodeNeededEvent;

use crate::cuentas::{self, Servicio};
use crate::{App, PestanaServicio, VentanaVincular};

pub struct Vinculacion {
    pub ventana: VentanaVincular,
    /// La cuenta se ha creado ahora: si se cancela, se quita (y se borran sus datos).
    pub nueva: bool,
    /// La cuenta que se vincula (cambia si en una cuenta nueva se elige otro servicio).
    cuenta: RefCell<String>,
}

impl Vinculacion {
    pub fn abrir(app: &Rc<App>, cuenta: &str, nueva: bool) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaVincular::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        let v = Rc::new(Self { ventana, nueva, cuenta: RefCell::new(String::new()) });
        v.ventana.set_nueva(nueva);
        v.ventana.set_pestanas(ModelRc::new(VecModel::from(pestanas(app.desarrollo))));
        v.cambiar_cuenta(app, cuenta);

        // Cada acción, con la app y la cuenta de ahora.
        let con = {
            let (app, v): (Weak<App>, Weak<Self>) = (Rc::downgrade(app), Rc::downgrade(&v));
            Rc::new(move |f: &dyn Fn(&Rc<App>, &Vinculacion, &str)| {
                if let (Some(app), Some(v)) = (app.upgrade(), v.upgrade()) {
                    let cuenta = v.cuenta.borrow().clone();
                    f(&app, &v, &cuenta);
                }
            })
        };
        let w = &v.ventana;
        w.on_cancelar({
            let con = con.clone();
            move || con(&|app, _, cuenta| app.cancelar_vinculacion(cuenta))
        });
        w.window().on_close_requested({
            let con = con.clone();
            move || {
                con(&|app, _, cuenta| app.cancelar_vinculacion(cuenta));
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
        w.on_arrastrar({
            let debil = w.as_weak();
            move || {
                if let Some(w) = debil.upgrade() {
                    crate::arrastrar(w.window());
                }
            }
        });
        w.on_elegir_servicio({
            let con = con.clone();
            move |clave| {
                let Some(servicio) = Servicio::de_clave(&clave) else { return };
                con(&|app, _, cuenta| app.cambiar_servicio_vinculacion(cuenta, servicio))
            }
        });
        w.on_nombre_editado({
            let con = con.clone();
            move |texto| con(&|app, _, cuenta| app.poner_nombre_cuenta(cuenta, &texto))
        });
        w.on_usar_numero({
            let con = con.clone();
            move || {
                con(&|_, v, _| {
                    v.ventana.set_paso("numero".into());
                    v.estado("", "espera");
                })
            }
        });
        w.on_usar_qr({
            let con = con.clone();
            move || {
                con(&|app, v, cuenta| {
                    v.ventana.set_paso("qr".into());
                    v.ventana.set_hay_qr(false);
                    v.estado("Pidiendo el código…", "espera");
                    app.nucleo.vincular(cuenta);
                })
            }
        });
        w.on_enviar_numero({
            let con = con.clone();
            move |texto| {
                con(&|app, v, cuenta| match normalizar_numero(&texto) {
                    Some(numero) => {
                        v.estado("Pidiendo el código…", "espera");
                        app.nucleo.vincular_con_numero(cuenta, numero);
                    }
                    None => {
                        v.estado("Escribe el número con el prefijo del país, por ejemplo +34 600 000 000.", "error")
                    }
                })
            }
        });
        w.on_enviar_codigo({
            let con = con.clone();
            move |texto| {
                let codigo: String = texto.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
                if codigo.is_empty() {
                    return;
                }
                con(&|app, v, cuenta| {
                    v.estado("Comprobando el código…", "espera");
                    app.nucleo.enviar_codigo(cuenta, codigo.clone());
                })
            }
        });
        w.on_enviar_contrasena({
            let con = con.clone();
            move |contrasena| {
                if contrasena.is_empty() {
                    return;
                }
                con(&|app, v, cuenta| {
                    v.estado("Comprobando la contraseña…", "espera");
                    app.nucleo.enviar_contrasena(cuenta, contrasena.to_string());
                })
            }
        });
        v.ventana.show()?;
        crate::en_srgb(&v.ventana);
        Ok(v)
    }

    /// Pasa a vincular otra cuenta (al elegir otro servicio en una cuenta nueva) y pone lo de su
    /// servicio.
    pub fn cambiar_cuenta(&self, app: &App, cuenta: &str) {
        *self.cuenta.borrow_mut() = cuenta.to_string();
        let w = &self.ventana;
        let servicio = Servicio::de_cuenta(cuenta).unwrap_or(Servicio::Telegram);
        w.set_servicio(servicio.clave().into());
        // Signal solo se vincula con el QR.
        w.set_numero_disponible(servicio != Servicio::Signal);
        w.set_nombre_servicio(cuentas::servicio(cuenta).into());
        w.set_pasos_qr(
            match servicio {
                Servicio::Pruebas => "Es el módulo de pruebas: este código no se puede escanear. Usa «Usar número» con cualquier número (+34 600 000 001) y el código 12345.",
                // TODO(i18n): con Fluent (§9).
                Servicio::Telegram => "1. Abre Telegram en tu móvil.\n2. Ve a Ajustes › Dispositivos.\n3. Toca «Vincular un dispositivo» y escanea el código.",
                Servicio::Signal => "1. Abre Signal en tu móvil.\n2. Ve a Ajustes › Dispositivos vinculados.\n3. Toca «Vincular nuevo dispositivo» y escanea el código.\n4. Elige transferir el historial si quieres ver aquí tus mensajes anteriores: tardarán un poco en aparecer.",
            }
            .into(),
        );
        if let Some(nombre) = app.guardadas.borrow().iter().find(|c| c.id == cuenta).and_then(|c| c.nombre.clone()) {
            w.set_nombre_cuenta(nombre.into());
        }
        w.set_paso("qr".into());
        w.set_hay_qr(false);
        self.estado("Preparando…", "espera");
    }

    fn estado(&self, texto: &str, tipo: &str) {
        self.ventana.set_estado(texto.into());
        self.ventana.set_tipo_estado(tipo.into());
    }

    pub fn pidiendo_qr(&self) {
        if self.ventana.get_paso() == "qr" {
            self.estado("Pidiendo el código…", "espera");
        }
    }

    /// Un QR nuevo (llegan solos cada poco). Si se está con el número, solo se guarda.
    pub fn poner_qr(&self, datos: &str) {
        match imagen_qr(datos) {
            Some(imagen) => {
                self.ventana.set_qr(imagen);
                self.ventana.set_hay_qr(true);
                if self.ventana.get_paso() == "qr" {
                    self.estado("Esperando a que escanees el código · se renueva solo", "espera");
                }
            }
            None => self.estado("No se pudo dibujar el código QR.", "error"),
        }
    }

    pub fn pedir_codigo(&self, c: &CodeNeededEvent) {
        let servicio = self.ventana.get_nombre_servicio();
        // TODO(i18n): con Fluent (§9).
        let donde = match c.delivery.as_str() {
            "app" => format!("a {servicio} en tu móvil (u otro dispositivo con la sesión abierta)"),
            "sms" => format!("por SMS al {}", c.phone_number),
            "call" => format!("en una llamada al {}", c.phone_number),
            _ => format!("al {}", c.phone_number),
        };
        self.ventana.set_donde_codigo(donde.into());
        self.ventana.set_paso("codigo".into());
        if c.retry {
            self.estado("El código no es correcto. Vuelve a probar.", "error");
        } else {
            self.estado(&format!("Código enviado · {}", c.phone_number), "espera");
        }
    }

    pub fn pedir_contrasena(&self, pista: Option<&str>, reintento: bool) {
        self.ventana.set_paso("contrasena".into());
        self.ventana.set_pista(pista.unwrap_or_default().into());
        if reintento {
            self.estado("La contraseña no es correcta. Vuelve a probar.", "error");
        } else {
            self.estado("Falta la contraseña", "espera");
        }
    }

    pub fn error(&self, texto: &str) {
        self.estado(&texto_error(texto), "error");
    }
}

/// Las pestañas de servicio: los que aún no hay, desactivados; el de pruebas, solo al desarrollar.
fn pestanas(desarrollo: bool) -> Vec<PestanaServicio> {
    let signal = Servicio::Signal.ruta_binario(&crate::carpeta_binarios()).exists();
    let mut p = vec![
        PestanaServicio { clave: "whatsapp".into(), nombre: "WhatsApp".into(), disponible: false },
        PestanaServicio { clave: "telegram".into(), nombre: "Telegram".into(), disponible: true },
        PestanaServicio { clave: "signal".into(), nombre: "Signal".into(), disponible: signal },
    ];
    if desarrollo {
        p.push(PestanaServicio { clave: "pruebas".into(), nombre: "Pruebas".into(), disponible: true });
    }
    p
}

/// El número tal como lo pide el servicio (`+34600000000`): acepta espacios, guiones, puntos y
/// paréntesis, y `00` en lugar de `+`. `None` si no parece un número internacional.
fn normalizar_numero(texto: &str) -> Option<String> {
    let limpio: String = texto.chars().filter(|c| !c.is_whitespace() && !"-.()".contains(*c)).collect();
    let cifras = limpio.strip_prefix('+').or_else(|| limpio.strip_prefix("00"))?;
    let valido = (8..=15).contains(&cifras.len()) && cifras.chars().all(|c| c.is_ascii_digit());
    valido.then(|| format!("+{cifras}"))
}

/// Los errores del servicio al vincular, explicados. TODO(i18n): con Fluent (§9).
fn texto_error(error: &str) -> String {
    let es = |codigo: &str| error.contains(codigo);
    if es("PHONE_NUMBER_INVALID") {
        "El número no es válido. Escríbelo con el prefijo del país (+34…).".into()
    } else if es("PHONE_NUMBER_BANNED") {
        "Ese número está bloqueado en el servicio.".into()
    } else if es("PHONE_CODE_INVALID") {
        "El código no es correcto. Vuelve a probar.".into()
    } else if es("PHONE_CODE_EXPIRED") {
        "El código ha caducado. Pide otro con «Cambiar número».".into()
    } else if es("PASSWORD_HASH_INVALID") {
        "La contraseña no es correcta. Vuelve a probar.".into()
    } else if es("FLOOD") || es("Too Many Requests") {
        match espera(error) {
            Some(t) => {
                format!("Demasiados intentos: el servicio pide esperar {t}. Mientras, puedes usar el código QR.")
            }
            None => "Demasiados intentos. Espera un rato o usa el código QR.".into(),
        }
    } else if es("no ha contestado") {
        "El servicio no ha contestado. Vuelve a probar.".into()
    } else {
        format!("No se pudo: {error}")
    }
}

/// Cuánto pide esperar el servicio («retry after 24439», `FLOOD_WAIT_300`), en palabras.
fn espera(error: &str) -> Option<String> {
    let resto = error.split("retry after ").nth(1).or_else(|| error.split("FLOOD_WAIT_").nth(1))?;
    let segundos: u64 = resto.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()?;
    let minutos = segundos.div_ceil(60);
    Some(match minutos {
        0..=1 => "un minuto".into(),
        2..=59 => format!("{minutos} minutos"),
        60..=89 => "una hora".into(),
        _ => format!("unas {} horas", (minutos + 30) / 60),
    })
}

/// El QR como imagen: cada módulo es un píxel con 4 de margen; la ventana lo escala sin suavizar.
fn imagen_qr(datos: &str) -> Option<Image> {
    let codigo = qrcode::QrCode::new(datos.as_bytes()).ok()?;
    let lado = codigo.width();
    let margen = 4;
    let total = (lado + 2 * margen) as u32;
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(total, total);
    let pixeles = buffer.make_mut_slice();
    pixeles.fill(Rgb8Pixel { r: 255, g: 255, b: 255 });
    for (i, color) in codigo.to_colors().iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (x, y) = (i % lado + margen, i / lado + margen);
            pixeles[y * total as usize + x] = Rgb8Pixel { r: 0x1b, g: 0x26, b: 0x33 };
        }
    }
    Some(Image::from_rgb8(buffer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_de_un_enlace_de_telegram() {
        assert!(imagen_qr("tg://login?token=AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA").is_some());
    }

    #[test]
    fn numeros_de_telefono() {
        assert_eq!(normalizar_numero("+34 600 00-00 00").as_deref(), Some("+34600000000"));
        assert_eq!(normalizar_numero("0034 (600) 000.000").as_deref(), Some("+34600000000"));
        assert_eq!(normalizar_numero("600 000 000"), None);
        assert_eq!(normalizar_numero("+34 600 ABC"), None);
        assert_eq!(normalizar_numero("+1234"), None);
    }

    #[test]
    fn errores_explicados() {
        assert!(texto_error("el módulo respondió: Telegram: PHONE_CODE_INVALID (400)").starts_with("El código no es"));
        assert_eq!(
            texto_error("Telegram: Too Many Requests: retry after 24439 (429)"),
            "Demasiados intentos: el servicio pide esperar unas 7 horas. Mientras, puedes usar el código QR."
        );
        assert_eq!(espera("FLOOD_WAIT_300").as_deref(), Some("5 minutos"));
        assert!(texto_error("otra cosa").starts_with("No se pudo: otra cosa"));
    }
}
