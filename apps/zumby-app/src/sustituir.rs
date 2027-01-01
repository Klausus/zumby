//! El cambio de la app por la nueva (macOS), ya comprobada (`actualizar.rs`).
//!
//! Lo hace **la versión que se va**, en un proceso sin ventanas (`--sustituir`), cuando la app se ha
//! cerrado del todo:
//! 1. Copia las bases: una versión anterior no puede abrir las que ya ha cambiado una nueva.
//! 2. Intercambia las dos `Zumby.app` de golpe (`renamex_np`): nunca falta ni queda a medias.
//! 3. Le pasa a la nueva la clave de los datos (`--recibir-clave`): para el llavero es otra app.
//! 4. La abre y espera a que diga que ha arrancado (`arranco`). Si se cierra antes, deja todo como
//!    estaba y vuelve a abrir la anterior.

use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zumby_core::almacen::{Almacen, AlmacenError};
use zumby_core::clave::{Clave, Donde};

use crate::VERSION;

/// Lo que se usa al actualizar, dentro de la carpeta de datos.
pub fn carpeta(datos: &Path) -> PathBuf {
    datos.join("actualizacion")
}

/// La lanza la app justo antes de cerrarse. `resto`: las opciones con las que se abrió.
pub struct Relevo {
    pub app: PathBuf,
    pub nueva: PathBuf,
    pub datos: PathBuf,
    /// La clave está en el llavero (al desarrollar, en un fichero, y no hay que pasarla).
    pub llavero: bool,
    pub resto: Vec<String>,
}

impl Relevo {
    pub fn lanzar(&self) -> std::io::Result<()> {
        Command::new(std::env::current_exe()?)
            .arg("--sustituir")
            .args([&self.app, &self.nueva, &self.datos])
            .arg(if self.llavero { "llavero" } else { "fichero" })
            .args(&self.resto)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // Que no se cierre con la app.
            .process_group(0)
            .spawn()
            .map(|_| ())
    }
}

/// Los dos modos sin ventanas. `true`: era uno de ellos y ya ha terminado.
pub fn atender_orden() -> bool {
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == "--recibir-clave" => {
            let Some(datos) = args.next() else { std::process::exit(2) };
            if let Err(e) = recibir_clave(Path::new(&datos)) {
                eprintln!("[zumby] no se pudo guardar la clave: {e}");
                std::process::exit(1);
            }
            true
        }
        // La que no ha arrancado borra la clave que había guardado: solo puede ella.
        Some(a) if a == "--olvidar-clave" => {
            let (datos, entrada) = (args.next().unwrap_or_default(), args.next().unwrap_or_default());
            if let Err(e) = Donde::olvidar(Path::new(&datos), &entrada.to_string_lossy()) {
                eprintln!("[zumby] no se pudo borrar la clave: {e}");
                std::process::exit(1);
            }
            true
        }
        Some(a) if a == "--sustituir" => {
            let (Some(app), Some(nueva), Some(datos), Some(clave)) =
                (args.next(), args.next(), args.next(), args.next())
            else {
                std::process::exit(2)
            };
            let r = Relevo {
                app: app.into(),
                nueva: nueva.into(),
                datos: datos.into(),
                llavero: clave == "llavero",
                resto: args.map(|a| a.to_string_lossy().into_owned()).collect(),
            };
            r.hacer();
            true
        }
        _ => false,
    }
}

fn recibir_clave(datos: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut hex = String::new();
    std::io::stdin().take(256).read_to_string(&mut hex)?;
    Ok(Clave::desde_hex(&hex)?.guardar_en_llavero(datos, VERSION)?)
}

/// La nueva está en marcha, con sus ventanas: el que la ha abierto ya puede irse.
pub fn arranco(datos: &Path) {
    let c = carpeta(datos);
    if c.join("nueva").exists() {
        let _ = std::fs::write(c.join("arranco"), VERSION);
    }
}

impl Relevo {
    fn hacer(&self) {
        let c = carpeta(&self.datos);
        let Some(cerrada) = esperar_cierre(&self.datos, Duration::from_secs(40)) else {
            return eprintln!("[actualizar] Zumby no se ha cerrado: no se cambia nada");
        };
        let _ = std::fs::remove_file(c.join("arranco"));
        let antes = Donde::leer(&self.datos);
        let hecho = self.cambiar(&c, antes.as_ref());
        // La que se abra ahora necesita el bloqueo.
        drop(cerrada);
        if let Err(e) = hecho {
            eprintln!("[actualizar] no se ha podido: {e}");
            apuntar_fallo(&c, &self.nueva);
            return self.abrir();
        }
        self.abrir();
        match self.vigilar(&c) {
            Some(caida) => {
                eprintln!("[actualizar] la nueva no arranca: se vuelve a la {VERSION}");
                // Tras el cambio, la que no arranca está en `app`.
                apuntar_fallo(&c, &self.app);
                if let Err(e) = self.volver(&c, antes.as_ref()) {
                    eprintln!("[actualizar] no se ha podido volver: {e}");
                }
                drop(caida);
                self.abrir();
            }
            None => {
                eprintln!("[actualizar] hecho");
                if self.llavero
                    && let Some(d) = antes
                    && let Err(e) = d.borrar_entrada()
                {
                    eprintln!("[actualizar] la entrada anterior del llavero se queda: {e}");
                }
                let _ = std::fs::remove_dir_all(&c);
            }
        }
    }

    fn cambiar(&self, c: &Path, antes: Option<&Donde>) -> Result<(), String> {
        // Lo primero, lo que puede fallar sin haber tocado nada.
        let clave = if self.llavero {
            Some(Clave::del_llavero(&self.datos, VERSION).map_err(|e| e.to_string())?)
        } else {
            None
        };
        copiar_bases(&self.datos.join("cuentas"), &c.join("copia")).map_err(|e| e.to_string())?;
        intercambiar(&self.app, &self.nueva).map_err(|e| e.to_string())?;
        if let Some(clave) = clave
            && let Err(e) = self.pasar_clave(&clave)
        {
            if let Some(d) = antes {
                let _ = d.escribir(&self.datos);
            }
            intercambiar(&self.app, &self.nueva).map_err(|e| e.to_string())?;
            return Err(format!("la nueva no guarda la clave: {e}"));
        }
        Ok(())
    }

    fn pasar_clave(&self, clave: &Clave) -> Result<(), String> {
        let mal = |e: std::io::Error| e.to_string();
        let mut h = Command::new(self.app.join("Contents/MacOS/zumby-app"))
            .arg("--recibir-clave")
            .arg(&self.datos)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(mal)?;
        // Por la entrada, nunca en la línea de órdenes. Al soltarla se cierra.
        h.stdin.take().ok_or("sin entrada")?.write_all(clave.hex().as_bytes()).map_err(mal)?;
        let desde = Instant::now();
        loop {
            match h.try_wait().map_err(mal)? {
                Some(s) if s.success() => return Ok(()),
                Some(s) => return Err(s.to_string()),
                None if desde.elapsed() > Duration::from_secs(30) => {
                    let _ = h.kill();
                    let _ = h.wait();
                    return Err("no contesta".into());
                }
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn abrir(&self) {
        let mut o = Command::new("/usr/bin/open");
        o.arg("-n").arg(&self.app);
        if !self.resto.is_empty() {
            o.arg("--args").args(&self.resto);
        }
        match o.status() {
            Ok(s) if s.success() => {}
            otro => eprintln!("[actualizar] no se pudo abrir Zumby: {otro:?}"),
        }
    }

    /// Espera a que la nueva diga que ha arrancado. Con el bloqueo, si se ha cerrado sin decirlo. Si
    /// sigue abierta pero no lo dice (está preguntando algo), no se toca nada.
    fn vigilar(&self, c: &Path) -> Option<std::fs::File> {
        let desde = Instant::now();
        let mut cerrada = 0;
        while desde.elapsed() < Duration::from_secs(180) {
            std::thread::sleep(Duration::from_millis(500));
            if c.join("arranco").exists() {
                return None;
            }
            // Tarda un poco en coger el bloqueo.
            if desde.elapsed() < Duration::from_secs(10) {
                continue;
            }
            match esperar_cierre(&self.datos, Duration::ZERO) {
                Some(f) if cerrada >= 5 => return Some(f),
                Some(_) => cerrada += 1,
                None => cerrada = 0,
            }
        }
        None
    }

    fn volver(&self, c: &Path, antes: Option<&Donde>) -> Result<(), String> {
        let suya = Donde::leer(&self.datos);
        if let Some(d) = antes {
            d.escribir(&self.datos).map_err(|e| e.to_string())?;
        }
        if let Some(d) = suya.filter(|_| self.llavero) {
            let exe = self.app.join("Contents/MacOS/zumby-app");
            let _ = Command::new(exe).arg("--olvidar-clave").arg(&self.datos).arg(d.entrada()).status();
        }
        intercambiar(&self.app, &self.nueva).map_err(|e| e.to_string())?;
        let clave = if self.llavero {
            Clave::del_llavero(&self.datos, VERSION)
        } else {
            Clave::de_fichero(&self.datos.join("clave-dev"))
        }
        .map_err(|e| e.to_string())?;
        // Solo las que ya no se pueden abrir: en las demás puede haber mensajes nuevos.
        let cuentas = self.datos.join("cuentas");
        for cuenta in std::fs::read_dir(c.join("copia")).map_err(|e| e.to_string())?.flatten() {
            let base = cuentas.join(cuenta.file_name()).join("zumby.sqlite");
            if matches!(Almacen::abrir(&base, &clave), Err(AlmacenError::VersionFutura(_))) {
                copiar_base(&cuenta.path(), &cuentas.join(cuenta.file_name())).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}

/// El bloqueo de la app (`abierta.lock`), cuando se cierre.
fn esperar_cierre(datos: &Path, cuanto: Duration) -> Option<std::fs::File> {
    let desde = Instant::now();
    loop {
        let f = std::fs::File::create(datos.join("abierta.lock")).ok()?;
        if f.try_lock().is_ok() {
            return Some(f);
        }
        if desde.elapsed() >= cuanto {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Apunta la versión que ha fallado, para no volver a ofrecerla sola.
fn apuntar_fallo(c: &Path, app: &Path) {
    if let Some(v) = crate::actualizar::dato(app, "CFBundleShortVersionString") {
        let _ = std::fs::write(c.join("fallo"), v);
    }
}

/// Las bases de Zumby de cada cuenta (no las de los módulos: una sesión de Signal no se puede hacer
/// retroceder). En APFS son copias instantáneas que no ocupan.
fn copiar_bases(cuentas: &Path, copia: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_dir_all(copia);
    std::fs::create_dir_all(copia)?;
    let Ok(lista) = std::fs::read_dir(cuentas) else { return Ok(()) };
    for c in lista.flatten().filter(|c| c.path().join("zumby.sqlite").is_file()) {
        let a = copia.join(c.file_name());
        std::fs::create_dir_all(&a)?;
        copiar_base(&c.path(), &a)?;
    }
    Ok(())
}

/// La base y lo que aún no había pasado a ella (WAL).
fn copiar_base(de: &Path, a: &Path) -> std::io::Result<()> {
    for f in ["zumby.sqlite", "zumby.sqlite-wal", "zumby.sqlite-shm"] {
        let _ = std::fs::remove_file(a.join(f));
        if de.join(f).is_file() {
            std::fs::copy(de.join(f), a.join(f))?;
        }
    }
    Ok(())
}

fn intercambiar(una: &Path, otra: &Path) -> std::io::Result<()> {
    let c = |r: &Path| std::ffi::CString::new(r.as_os_str().as_bytes()).map_err(std::io::Error::other);
    let (una, otra) = (c(una)?, c(otra)?);
    // SAFETY: dos rutas válidas terminadas en cero.
    match unsafe { libc::renamex_np(una.as_ptr(), otra.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn carpeta_de_prueba(nombre: &str) -> PathBuf {
        let c = std::env::temp_dir().join(format!("zumby-sustituir-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&c);
        std::fs::create_dir_all(&c).unwrap();
        c
    }

    #[test]
    fn el_intercambio_es_entero() {
        let c = carpeta_de_prueba("cambio");
        for n in ["a", "b"] {
            std::fs::create_dir_all(c.join(n).join("dentro")).unwrap();
            std::fs::write(c.join(n).join("dentro/x"), n).unwrap();
        }
        intercambiar(&c.join("a"), &c.join("b")).unwrap();
        assert_eq!(std::fs::read(c.join("a/dentro/x")).unwrap(), b"b");
        assert_eq!(std::fs::read(c.join("b/dentro/x")).unwrap(), b"a");
        assert!(intercambiar(&c.join("a"), &c.join("no-esta")).is_err());
        assert_eq!(std::fs::read(c.join("a/dentro/x")).unwrap(), b"b", "si falla, todo sigue igual");
        std::fs::remove_dir_all(c).unwrap();
    }

    #[test]
    fn se_copian_las_bases_y_nada_mas() {
        let c = carpeta_de_prueba("bases");
        let cuenta = c.join("cuentas/tg-1");
        std::fs::create_dir_all(cuenta.join("modulo")).unwrap();
        for f in ["zumby.sqlite", "zumby.sqlite-wal", "modulo/sesion"] {
            std::fs::write(cuenta.join(f), f).unwrap();
        }
        copiar_bases(&c.join("cuentas"), &c.join("copia")).unwrap();
        let copia = c.join("copia/tg-1");
        assert!(copia.join("zumby.sqlite-wal").exists() && !copia.join("modulo").exists());
        // Al volver no puede quedar el WAL de la otra.
        std::fs::remove_file(copia.join("zumby.sqlite-wal")).unwrap();
        std::fs::write(cuenta.join("zumby.sqlite"), "cambiada").unwrap();
        copiar_base(&copia, &cuenta).unwrap();
        assert_eq!(std::fs::read(cuenta.join("zumby.sqlite")).unwrap(), b"zumby.sqlite");
        assert!(!cuenta.join("zumby.sqlite-wal").exists());
        std::fs::remove_dir_all(c).unwrap();
    }

    #[test]
    fn al_volver_solo_se_cambian_las_bases_de_la_nueva() {
        let c = carpeta_de_prueba("volver");
        let clave = Clave::de_fichero(&c.join("clave-dev")).unwrap();
        let base = |cuenta: &str| c.join("cuentas").join(cuenta).join("zumby.sqlite");
        for (cuenta, titulo) in [("a", "antes"), ("b", "antes")] {
            std::fs::create_dir_all(base(cuenta).parent().unwrap()).unwrap();
            Almacen::abrir(&base(cuenta), &clave).unwrap().poner_ajuste("prueba", titulo).unwrap();
        }
        let act = carpeta(&c);
        copiar_bases(&c.join("cuentas"), &act.join("copia")).unwrap();
        // La nueva escribe en las dos, pero solo cambia la forma de una.
        for cuenta in ["a", "b"] {
            Almacen::abrir(&base(cuenta), &clave).unwrap().poner_ajuste("prueba", "después").unwrap();
        }
        Almacen::abrir(&base("a"), &clave).unwrap().como_de_otra_version(99).unwrap();
        for app in ["app", "nueva"] {
            std::fs::create_dir_all(c.join(app)).unwrap();
        }
        let r = Relevo { app: c.join("app"), nueva: c.join("nueva"), datos: c.clone(), llavero: false, resto: vec![] };
        r.volver(&act, None).unwrap();
        let hay = |cuenta| Almacen::abrir(&base(cuenta), &clave).unwrap().ajuste("prueba").unwrap();
        assert_eq!((hay("a").as_deref(), hay("b").as_deref()), (Some("antes"), Some("después")));
        std::fs::remove_dir_all(c).unwrap();
    }

    #[test]
    fn el_bloqueo_dice_si_esta_abierta() {
        let c = carpeta_de_prueba("bloqueo");
        let abierta = esperar_cierre(&c, Duration::ZERO).unwrap();
        assert!(esperar_cierre(&c, Duration::ZERO).is_none());
        drop(abierta);
        assert!(esperar_cierre(&c, Duration::ZERO).is_some());
        std::fs::remove_dir_all(c).unwrap();
    }
}
