//! La ventana para vincular una cuenta con el QR (provisional, ver `ui/vincular.slint`).

use std::rc::{Rc, Weak};

use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};

use crate::{App, VentanaVincular};

pub struct Vinculacion {
    pub ventana: VentanaVincular,
    /// La cuenta se ha creado ahora: si se cancela, se quita (y se borran sus datos).
    pub nueva: bool,
}

impl Vinculacion {
    pub fn abrir(app: &Rc<App>, cuenta: &str, nueva: bool) -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaVincular::new()?;
        ventana.set_servicio(crate::cuentas::servicio(cuenta).into());
        let v = Rc::new(Self { ventana, nueva });

        let cancelar = {
            let app: Weak<App> = Rc::downgrade(app);
            let cuenta = cuenta.to_string();
            move || {
                if let Some(app) = app.upgrade() {
                    app.cancelar_vinculacion(&cuenta);
                }
            }
        };
        v.ventana.on_cancelar(cancelar.clone());
        let debil = v.ventana.as_weak();
        v.ventana.on_arrastrar(move || {
            if let Some(v) = debil.upgrade() {
                crate::arrastrar(v.window());
            }
        });
        v.ventana.window().on_close_requested(move || {
            cancelar();
            slint::CloseRequestResponse::KeepWindowShown
        });
        let app_debil = Rc::downgrade(app);
        let id = cuenta.to_string();
        v.ventana.on_enviar_contrasena(move |contrasena| {
            if contrasena.is_empty() {
                return;
            }
            if let Some(app) = app_debil.upgrade() {
                app.nucleo.enviar_contrasena(&id, contrasena.to_string());
                if let Some(v) = app.vinculaciones.borrow().get(&id) {
                    v.ventana.set_estado("Comprobando la contraseña…".into());
                }
            }
        });
        v.ventana.show()?;
        Ok(v)
    }

    pub fn poner_qr(&self, datos: &str) {
        match imagen_qr(datos) {
            Some(imagen) => {
                self.ventana.set_qr(imagen);
                self.ventana.set_hay_qr(true);
                self.ventana.set_pide_contrasena(false);
                self.ventana.set_estado("Esperando a que escanees el código…".into());
            }
            None => self.ventana.set_estado("No se pudo dibujar el código QR.".into()),
        }
    }

    pub fn pedir_contrasena(&self, pista: Option<&str>, reintento: bool) {
        self.ventana.set_pide_contrasena(true);
        self.ventana.set_pista(pista.unwrap_or_default().into());
        let estado = if reintento { "La contraseña no es correcta. Vuelve a probar." } else { "" };
        self.ventana.set_estado(estado.into());
    }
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
            pixeles[y * total as usize + x] = Rgb8Pixel { r: 0x10, g: 0x20, b: 0x38 };
        }
    }
    Some(Image::from_rgb8(buffer))
}

#[cfg(test)]
mod tests {
    #[test]
    fn qr_de_un_enlace_de_telegram() {
        assert!(super::imagen_qr("tg://login?token=AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA").is_some());
    }
}
