use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;

type Paginas = Arc<Mutex<HashMap<String, Result<Vec<u8>, String>>>>;

/// Un servidor de este equipo: `Ok`, el contenido; `Err`, a dónde redirige.
struct Servidor {
    base: String,
    paginas: Paginas,
    clave: minisign::KeyPair,
    carpeta: PathBuf,
}

const SISTEMA: &str = "macos-arm64";

impl Servidor {
    fn nuevo() -> Self {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let puerto = oyente.local_addr().unwrap().port();
        let paginas = Paginas::default();
        let p = paginas.clone();
        std::thread::spawn(move || {
            for c in oyente.incoming().flatten() {
                let mut lineas = BufReader::new(c.try_clone().unwrap()).lines().map_while(Result::ok);
                let primera = lineas.next().unwrap_or_default();
                let _ = lineas.find(|l| l.is_empty());
                let ruta = primera.split(' ').nth(1).unwrap_or("").to_string();
                let mut c = c;
                let _ = match p.lock().unwrap().get(&ruta) {
                    Some(Ok(b)) => {
                        write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len())
                            .and_then(|_| c.write_all(b))
                    }
                    Some(Err(a)) => write!(
                        c,
                        "HTTP/1.1 302 Found\r\nLocation: {a}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    None => write!(c, "HTTP/1.1 404 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                };
            }
        });
        let carpeta = std::env::temp_dir().join(format!("zumby-actualizar-{}-{puerto}", std::process::id()));
        Self {
            base: format!("http://127.0.0.1:{puerto}/r/"),
            paginas,
            clave: minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519).unwrap(),
            carpeta,
        }
    }

    fn poner(&self, ruta: &str, que: Result<Vec<u8>, String>) {
        self.paginas.lock().unwrap().insert(format!("/r/{ruta}"), que);
    }

    fn firmar(&self, datos: &[u8]) -> Vec<u8> {
        minisign::sign(None, &self.clave.sk, datos, None, None).unwrap().into_string().into_bytes()
    }

    fn publicar(&self, version: &str, app: &[u8]) {
        let m = manifiesto(version, app);
        self.poner("latest/download/actualizacion.json.minisig", Ok(self.firmar(&m)));
        self.poner("latest/download/actualizacion.json", Ok(m));
        self.poner(&format!("download/v{version}/Zumby-{version}-arm64.dmg"), Ok(app.to_vec()));
    }

    fn origen(&self) -> Origen {
        Origen::de_pruebas(&self.base, &self.clave.pk.to_base64())
    }

    fn buscar(&self, instalada: &str) -> Result<Option<Nueva>, Error> {
        buscar(&self.origen(), &equipo(instalada))
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.carpeta);
    }
}

fn equipo(version: &str) -> Equipo {
    Equipo { version: Version::leer(version).unwrap(), sistema: SISTEMA.into(), version_sistema: "15.2".into() }
}

fn manifiesto(version: &str, app: &[u8]) -> Vec<u8> {
    serde_json::json!({
        "version": version,
        "novedades": { "es": ["Una cosa"], "en": ["One thing"] },
        "ficheros": { SISTEMA: { "tamano": app.len(), "sha256": hex(&Sha256::digest(app)), "sistema_minimo": "13.0" } },
    })
    .to_string()
    .into_bytes()
}

fn es_firma<T>(r: Result<T, Error>) -> bool {
    matches!(r, Err(Error::Firma(_)))
}

#[test]
fn versiones() {
    let v = |t| Version::leer(t);
    assert!(v("0.10.0") > v("0.9.9") && v("1.0.0") > v("0.99.99"));
    for mala in
        ["", "1", "1.2", "1.2.3.4", "v1.2.3", "01.2.3", "+1.2.3", "1.2.3-beta", "1.2.3/../x", " 1.2.3", "1.-2.3"]
    {
        assert_eq!(v(mala), None, "{mala:?}");
    }
}

#[test]
fn el_recorrido_entero() {
    let s = Servidor::nuevo();
    s.publicar("0.2.0", b"la app nueva");
    let n = s.buscar("0.1.0").unwrap().expect("hay una nueva");
    assert_eq!((n.version, n.tamano), (Version(0, 2, 0), 12));
    assert_eq!((n.novedades("en"), n.novedades("fr")), (&["One thing".to_string()][..], &["Una cosa".to_string()][..]));
    let mut llevo = 0;
    let d = n.descargar(&s.carpeta, |b| llevo = b).unwrap();
    assert_eq!((std::fs::read(&d.ruta).unwrap().as_slice(), llevo), (&b"la app nueva"[..], 12));
    // Ya estaba: no se vuelve a pedir.
    s.paginas.lock().unwrap().clear();
    let d = n.descargar(&s.carpeta, |_| panic!("no hacía falta")).unwrap();
    // Alguien la cambia en el disco antes de instalar.
    std::fs::write(&d.ruta, b"otra app cual").unwrap();
    assert!(es_firma(d.comprobar()));
}

#[test]
fn solo_versiones_mas_nuevas() {
    let s = Servidor::nuevo();
    s.publicar("0.2.0", b"app");
    assert!(s.buscar("0.1.9").unwrap().is_some());
    assert!(s.buscar("0.2.0").unwrap().is_none(), "la misma");
    assert!(s.buscar("0.3.0").unwrap().is_none(), "una más antigua, aunque la firma sea buena");
}

#[test]
fn sin_firma_valida_no_hay_actualizacion() {
    let s = Servidor::nuevo();
    s.publicar("0.2.0", b"app");
    let m = manifiesto("0.2.0", b"app");
    // Cambiado después de firmarlo.
    s.poner("latest/download/actualizacion.json", Ok(manifiesto("0.2.1", b"app")));
    assert!(es_firma(s.buscar("0.1.0")));
    // Firmado con otra clave.
    s.poner("latest/download/actualizacion.json", Ok(m.clone()));
    s.poner("latest/download/actualizacion.json.minisig", Ok(Servidor::nuevo().firmar(&m)));
    assert!(es_firma(s.buscar("0.1.0")));
    // Una firma que no lo es, y ninguna.
    s.poner("latest/download/actualizacion.json.minisig", Ok(b"hola".to_vec()));
    assert!(es_firma(s.buscar("0.1.0")));
    s.paginas.lock().unwrap().remove("/r/latest/download/actualizacion.json.minisig");
    assert!(s.buscar("0.1.0").is_err());
}

#[test]
fn el_fichero_tiene_que_ser_el_firmado() {
    let s = Servidor::nuevo();
    s.publicar("0.2.0", b"la app buena");
    let n = s.buscar("0.1.0").unwrap().unwrap();
    for (malo, por) in [(&b"la app mala!"[..], "igual de larga"), (&b"la app buena y algo mas"[..], "más larga")] {
        s.poner("download/v0.2.0/Zumby-0.2.0-arm64.dmg", Ok(malo.to_vec()));
        assert!(es_firma(n.descargar(&s.carpeta, |_| {})), "{por}");
        assert!(!s.carpeta.join("Zumby-0.2.0-arm64.dmg").exists());
    }
    s.poner("download/v0.2.0/Zumby-0.2.0-arm64.dmg", Ok(b"la app".to_vec()));
    assert!(matches!(n.descargar(&s.carpeta, |_| {}), Err(Error::Red(_))), "cortada");
}

#[test]
fn no_se_sale_del_origen() {
    let (s, otro) = (Servidor::nuevo(), Servidor::nuevo());
    s.publicar("0.2.0", b"app");
    let n = s.buscar("0.1.0").unwrap().unwrap();
    let fichero = "download/v0.2.0/Zumby-0.2.0-arm64.dmg";
    // El mismo fichero, bien firmado, pero en otro servidor.
    otro.poner("x.dmg", Ok(b"app".to_vec()));
    s.poner(fichero, Err(format!("{}x.dmg", otro.base)));
    assert!(matches!(n.descargar(&s.carpeta, |_| {}), Err(Error::Origen(_))));
    // Dentro del mismo, sí.
    s.poner("guardado", Ok(b"app".to_vec()));
    s.poner(fichero, Err("/r/guardado".into()));
    assert!(n.descargar(&s.carpeta, |_| {}).is_ok());
}

#[test]
fn el_origen_oficial() {
    let o = Origen::oficial();
    assert_eq!(o.manifiesto().as_str(), "https://github.com/Klausus/zumby/releases/latest/download/actualizacion.json");
    assert_eq!(
        o.fichero(Version(0, 2, 0), &equipo("0.1.0").nombre_fichero(Version(0, 2, 0))).as_str(),
        "https://github.com/Klausus/zumby/releases/download/v0.2.0/Zumby-0.2.0-arm64.dmg"
    );
    let admite = |u: &str| o.admite(&Url::parse(u).unwrap());
    assert!(admite("https://github.com/Klausus/zumby/releases/download/v0.2.0/Zumby-0.2.0-arm64.dmg"));
    assert!(admite("https://release-assets.githubusercontent.com/github-production-release-asset/1?sp=r"));
    for mala in [
        "http://github.com/Klausus/zumby/releases/download/v0.2.0/x.dmg",
        "https://github.com/Otro/zumby/releases/download/v0.2.0/x.dmg",
        "https://github.com/Klausus/zumby2/releases/download/v0.2.0/x.dmg",
        "https://github.com/Klausus/zumby/raw/main/x.dmg",
        "https://github.com/Klausus/zumby/releases/../../../Otro/x.dmg",
        "https://github.com/Klausus/zumby/releases/%2e%2e/x.dmg",
        "https://github.com:8443/Klausus/zumby/releases/download/v0.2.0/x.dmg",
        "https://yo@github.com/Klausus/zumby/releases/download/v0.2.0/x.dmg",
        "https://raw.githubusercontent.com/Klausus/zumby/main/x.dmg",
        "https://github.com.ejemplo.dev/Klausus/zumby/releases/download/v0.2.0/x.dmg",
        "https://ejemplo.dev/x.dmg",
    ] {
        assert!(!admite(mala), "{mala}");
    }
}

#[test]
fn otros_sistemas() {
    let m = manifiesto("0.2.0", b"app");
    let con = |sistema: &str, version: &str| {
        let e = Equipo { sistema: sistema.into(), version_sistema: version.into(), ..equipo("0.1.0") };
        elegir(&m, &Origen::oficial(), &e).unwrap().is_some()
    };
    assert!(con(SISTEMA, "13.0") && con(SISTEMA, "26.1") && con(SISTEMA, ""));
    assert!(!con(SISTEMA, "12.7") && !con("windows-x86_64", "10"));
}
