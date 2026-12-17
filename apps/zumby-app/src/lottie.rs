//! Stickers TGS de Telegram: animaciones Lottie (JSON comprimido con gzip, 512×512, 30 o 60 fps,
//! hasta 3 s). Se pintan con **ThorVG** (MIT, compilada desde su código con `thorvg-sys`, sin
//! nada instalado en el sistema), con su renderizador por software, directamente al tamaño del
//! hueco: no hace falta reducir nada después.
//!
//! Cada animación tiene su propio lienzo, pero **todas las llamadas a ThorVG van en serie** con
//! un cerrojo global: el motor tiene estado compartido (memoria y cachés) y no está pensado para
//! que varios hilos lo usen a la vez. Pintar un fotograma de 280 px tarda ~0,1 ms, así que
//! esperar el turno no se nota.

use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use image::RgbaImage;
use thorvg_sys as tvg;

/// Como mucho se pintan 30 fotogramas por segundo: un TGS de 60 fps se ve igual de fluido en un
/// hueco de 140 px y gasta la mitad.
const MAX_FPS: f32 = 30.0;

/// Tamaño máximo del JSON descomprimido (los TGS de Telegram ocupan ≤ 64 KB comprimidos y unos
/// cientos de KB sin comprimir): protege de un gzip que se infla sin fin.
const MAX_JSON: u64 = 8 << 20;

/// El cerrojo de ThorVG. Arranca el motor la primera vez (y no se para nunca).
fn motor() -> Result<MutexGuard<'static, ()>, String> {
    static CERROJO: Mutex<bool> = Mutex::new(false);
    static GUARDIA: Mutex<()> = Mutex::new(());
    let mut iniciado = CERROJO.lock().map_err(|_| "ThorVG: cerrojo envenenado")?;
    if !*iniciado {
        // SAFETY: inicialización global, una sola vez y con el cerrojo cogido.
        let r = unsafe { tvg::tvg_engine_init(0) };
        if r != tvg::Tvg_Result::TVG_RESULT_SUCCESS {
            return Err(format!("ThorVG no arranca ({r:?})"));
        }
        *iniciado = true;
    }
    drop(iniciado);
    GUARDIA.lock().map_err(|_| "ThorVG: cerrojo envenenado".into())
}

fn comprobar(r: tvg::Tvg_Result, que: &str) -> Result<(), String> {
    if r == tvg::Tvg_Result::TVG_RESULT_SUCCESS { Ok(()) } else { Err(format!("ThorVG, {que}: {r:?}")) }
}

/// Si el fichero parece un TGS (gzip).
pub fn es_tgs(cabecera: &[u8]) -> bool {
    cabecera.starts_with(&[0x1f, 0x8b])
}

/// Un TGS abierto, que da sus fotogramas uno a uno (una vuelta).
pub struct Lottie {
    animacion: tvg::Tvg_Animation,
    lienzo: tvg::Tvg_Canvas,
    /// Donde pinta ThorVG: un `u32` por píxel, RGBA en memoria (ABGR8888S, sin premultiplicar).
    pixeles: Vec<u32>,
    ancho: u32,
    alto: u32,
    /// El fotograma siguiente (de la animación, no de los que se pintan).
    siguiente: f32,
    total: f32,
    /// Cuántos fotogramas de la animación se avanza cada vez, y cuánto dura cada uno pintado.
    paso: f32,
    duracion: Duration,
}

impl Lottie {
    /// Abre `ruta` para pintarla encajada en `lado` px.
    pub fn abrir(ruta: &Path, lado: u32) -> Result<Self, String> {
        let fichero = std::fs::File::open(ruta).map_err(|e| e.to_string())?;
        let mut json = Vec::new();
        flate2::read::GzDecoder::new(fichero)
            .take(MAX_JSON + 1)
            .read_to_end(&mut json)
            .map_err(|e| format!("TGS mal comprimido: {e}"))?;
        if json.len() as u64 > MAX_JSON {
            return Err("TGS demasiado grande".into());
        }
        Self::desde_json(&json, lado)
    }

    fn desde_json(json: &[u8], lado: u32) -> Result<Self, String> {
        let turno = motor()?;
        // SAFETY: con el cerrojo cogido; el puntero se suelta en `Drop`.
        let animacion = unsafe { tvg::tvg_lottie_animation_new() };
        if animacion.is_null() {
            return Err("ThorVG: sin memoria para la animación".into());
        }
        let mut lottie = Lottie {
            animacion,
            lienzo: std::ptr::null_mut(),
            pixeles: Vec::new(),
            ancho: 0,
            alto: 0,
            siguiente: 0.0,
            total: 0.0,
            paso: 1.0,
            duracion: Duration::ZERO,
        };
        // SAFETY: con el cerrojo cogido.
        let preparada = unsafe { lottie.preparar(json, lado) };
        // El cerrojo se suelta antes que `lottie`: si falló, su `Drop` lo vuelve a coger.
        drop(turno);
        preparada.map(|()| lottie)
    }

    /// Carga el JSON y crea el lienzo.
    ///
    /// # Safety
    /// Con el cerrojo de [`motor`] cogido.
    unsafe fn preparar(&mut self, json: &[u8], lado: u32) -> Result<(), String> {
        // SAFETY: los punteros son los que da ThorVG; la imagen es de la animación y el lienzo
        // solo coge una referencia.
        unsafe {
            let imagen = tvg::tvg_animation_get_picture(self.animacion);
            let tam = u32::try_from(json.len()).map_err(|_| "TGS demasiado grande")?;
            comprobar(
                tvg::tvg_picture_load_data(
                    imagen,
                    json.as_ptr().cast(),
                    tam,
                    c"lottie+json".as_ptr(),
                    std::ptr::null(),
                    true,
                ),
                "cargar",
            )?;
            let (mut ancho, mut alto) = (0f32, 0f32);
            comprobar(tvg::tvg_picture_get_size(imagen, &mut ancho, &mut alto), "medidas")?;
            let (mut total, mut segundos) = (0f32, 0f32);
            comprobar(tvg::tvg_animation_get_total_frame(self.animacion, &mut total), "fotogramas")?;
            comprobar(tvg::tvg_animation_get_duration(self.animacion, &mut segundos), "duración")?;
            if ancho <= 0.0 || alto <= 0.0 || total < 1.0 || segundos <= 0.0 {
                return Err("TGS vacío".into());
            }
            // Encajado en `lado`.
            let escala = lado as f32 / ancho.max(alto);
            self.ancho = ((ancho * escala).round() as u32).max(1);
            self.alto = ((alto * escala).round() as u32).max(1);
            comprobar(tvg::tvg_picture_set_size(imagen, self.ancho as f32, self.alto as f32), "tamaño")?;

            let fps = total / segundos;
            self.total = total;
            self.paso = (fps / MAX_FPS).ceil().max(1.0);
            self.duracion = Duration::from_secs_f32(self.paso / fps);

            self.lienzo = tvg::tvg_swcanvas_create(tvg::Tvg_Engine_Option::TVG_ENGINE_OPTION_DEFAULT);
            if self.lienzo.is_null() {
                return Err("ThorVG: sin memoria para el lienzo".into());
            }
            self.pixeles = vec![0; (self.ancho * self.alto) as usize];
            comprobar(
                tvg::tvg_swcanvas_set_target(
                    self.lienzo,
                    self.pixeles.as_mut_ptr(),
                    self.ancho,
                    self.ancho,
                    self.alto,
                    tvg::Tvg_Colorspace::TVG_COLORSPACE_ABGR8888S,
                ),
                "destino",
            )?;
            comprobar(tvg::tvg_canvas_add(self.lienzo, imagen), "añadir")
        }
    }

    fn pintar(&mut self, fotograma: f32) -> Result<RgbaImage, String> {
        {
            let _turno = motor()?;
            // SAFETY: con el cerrojo; `pixeles` no se mueve mientras vive el lienzo (no se
            // redimensiona nunca) y solo se lee después de `sync`.
            unsafe {
                // Da «condición insuficiente» si el fotograma es el mismo que el actual: no es un error.
                let _ = tvg::tvg_animation_set_frame(self.animacion, fotograma);
                comprobar(tvg::tvg_canvas_update(self.lienzo), "actualizar")?;
                comprobar(tvg::tvg_canvas_draw(self.lienzo, true), "pintar")?;
                comprobar(tvg::tvg_canvas_sync(self.lienzo), "esperar")?;
            }
        }
        let bytes: Vec<u8> = self.pixeles.iter().flat_map(|p| p.to_le_bytes()).collect();
        RgbaImage::from_raw(self.ancho, self.alto, bytes).ok_or_else(|| "medidas del fotograma".into())
    }
}

impl Iterator for Lottie {
    type Item = Result<(RgbaImage, Duration), String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.siguiente >= self.total {
            return None;
        }
        let fotograma = self.siguiente;
        self.siguiente += self.paso;
        Some(self.pintar(fotograma).map(|imagen| (imagen, self.duracion)))
    }
}

impl Drop for Lottie {
    fn drop(&mut self) {
        let Ok(_turno) = motor() else { return };
        // SAFETY: con el cerrojo, cada puntero una vez; el lienzo suelta su referencia a la
        // imagen y la animación, la suya (y la imagen con ella).
        unsafe {
            if !self.lienzo.is_null() {
                tvg::tvg_canvas_destroy(self.lienzo);
            }
            tvg::tvg_animation_del(self.animacion);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// Un TGS propio: una bola que baja y sube cambiando de azul a rojo, 512×512, 60 fps, 2 s.
    pub(crate) fn bola_tgs() -> Vec<u8> {
        let json = r#"{"v":"5.5.2","fr":60,"ip":0,"op":120,"w":512,"h":512,"nm":"bola","ddd":0,"assets":[],"tgs":1,
         "layers":[{"ddd":0,"ind":1,"ty":4,"nm":"bola","sr":1,"ao":0,"ip":0,"op":120,"st":0,"bm":0,
          "ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]},
           "p":{"a":1,"k":[{"t":0,"s":[256,120,0],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},
                           {"t":60,"s":[256,392,0],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},
                           {"t":120,"s":[256,120,0]}]}},
          "shapes":[{"ty":"gr","nm":"g","it":[
           {"ty":"el","nm":"c","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[200,200]}},
           {"ty":"fl","nm":"f","o":{"a":0,"k":100},"r":1,
            "c":{"a":1,"k":[{"t":0,"s":[0.12,0.44,0.82,1],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},
                            {"t":60,"s":[0.82,0.2,0.22,1],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},
                            {"t":120,"s":[0.12,0.44,0.82,1]}]}},
           {"ty":"tr","p":{"a":0,"k":[0,0]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100}}]}]}]}"#;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(json.as_bytes()).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn un_tgs_se_pinta_a_30_fps_y_al_tamano_del_hueco() {
        let ruta = std::env::temp_dir().join(format!("zumby-bola-{}.tgs", std::process::id()));
        std::fs::write(&ruta, bola_tgs()).unwrap();
        let fotogramas: Vec<_> = Lottie::abrir(&ruta, 140).unwrap().map(Result::unwrap).collect();
        std::fs::remove_file(&ruta).ok();
        // 120 fotogramas a 60 fps → 60 pintados, de 1/30 s.
        assert_eq!(fotogramas.len(), 60);
        assert_eq!(fotogramas[0].1, Duration::from_secs_f32(1.0 / 30.0));
        let (primero, _) = &fotogramas[0];
        assert_eq!((primero.width(), primero.height()), (140, 140));
        // La bola: arriba y azul al principio; abajo y roja a la mitad.
        let centro = |img: &RgbaImage, y| *img.get_pixel(70, y);
        assert_eq!(centro(primero, 33).0[3], 255);
        assert!(centro(primero, 33).0[2] > centro(primero, 33).0[0]);
        assert_eq!(centro(primero, 120).0[3], 0, "abajo todavía es transparente");
        let (mitad, _) = &fotogramas[30];
        assert!(centro(mitad, 107).0[0] > centro(mitad, 107).0[2]);
    }

    #[test]
    fn un_gzip_que_no_es_lottie_da_error() {
        let ruta = std::env::temp_dir().join(format!("zumby-malo-{}.tgs", std::process::id()));
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"esto no es json").unwrap();
        std::fs::write(&ruta, gz.finish().unwrap()).unwrap();
        let r = Lottie::abrir(&ruta, 140);
        std::fs::remove_file(&ruta).ok();
        assert!(r.is_err());
    }

    #[test]
    fn varias_a_la_vez_en_hilos() {
        let ruta = std::env::temp_dir().join(format!("zumby-hilos-{}.tgs", std::process::id()));
        std::fs::write(&ruta, bola_tgs()).unwrap();
        let hilos: Vec<_> = (0..4)
            .map(|_| {
                let ruta = ruta.clone();
                std::thread::spawn(move || Lottie::abrir(&ruta, 100).unwrap().filter(Result::is_ok).count())
            })
            .collect();
        let cuentas: Vec<usize> = hilos.into_iter().map(|h| h.join().unwrap()).collect();
        std::fs::remove_file(&ruta).ok();
        assert_eq!(cuentas, vec![60; 4]);
    }
}
