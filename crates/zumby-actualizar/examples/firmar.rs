//! Las firmas de las actualizaciones (CLAUDE.md §16).
//!
//! - `crear PRIVADA PUBLICA`: las dos claves. Pregunta la contraseña de la privada.
//! - `comprobar DESTINO`: que las Zumby instaladas lo aceptan, con la clave pública de ahora.
//! - `firmar PRIVADA VERSION DMG NOVEDADES.json DESTINO`: `actualizacion.json` y su firma en DESTINO.
//!
//! La contraseña se escribe en el terminal. Para las pruebas, con claves de usar y tirar,
//! `ZUMBY_FIRMA_DE_PRUEBA=1` las crea y las usa sin contraseña.

use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::Path;

use minisign::{KeyAlgorithm, KeyPair, SecretKeyBox};
use sha2::{Digest, Sha256};
use zumby_actualizar::Version;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let de_prueba = std::env::var_os("ZUMBY_FIRMA_DE_PRUEBA").is_some();
    match args[..] {
        ["crear", privada, publica] => {
            if Path::new(privada).exists() {
                return Err(format!("{privada} ya existe: no se pisa").into());
            }
            let claves = if de_prueba {
                KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)?
            } else {
                println!("Elige la contraseña de la clave. Sin ella no se puede publicar: guárdala bien.");
                KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, None)?
            };
            escribir_privado(privada, &claves.sk.to_box(Some("Zumby: clave de las actualizaciones"))?.into_string())?;
            fs::write(publica, format!("{}\n", claves.pk.to_base64()))?;
        }
        ["comprobar", destino] => {
            let leer = |f: &str| fs::read(Path::new(destino).join(f));
            let v = zumby_actualizar::comprobar_publicado(
                &leer("actualizacion.json")?,
                &leer("actualizacion.json.minisig")?,
            )?;
            println!("La {v} se acepta");
        }
        ["firmar", privada, version, dmg, novedades, destino] => {
            let version = Version::leer(version).ok_or("la versión tiene que ser como 1.2.3")?;
            let bytes = fs::read(dmg)?;
            let suma: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            let novedades: serde_json::Value = serde_json::from_slice(&fs::read(novedades)?)?;
            let datos = serde_json::to_vec_pretty(&serde_json::json!({
                "version": version.to_string(),
                "novedades": novedades,
                "ficheros": { "macos-arm64": { "tamano": bytes.len(), "sha256": suma, "sistema_minimo": "13.0" } },
            }))?;
            let caja = SecretKeyBox::from_string(&fs::read_to_string(privada)?)?;
            let clave = if de_prueba { caja.into_unencrypted_secret_key()? } else { caja.into_secret_key(None)? };
            let comentario = format!("Zumby {version}");
            let firma = minisign::sign(None, &clave, &datos[..], Some(&comentario), None)?;
            let fichero = Path::new(destino).join("actualizacion.json");
            fs::write(&fichero, datos)?;
            fs::write(fichero.with_extension("json.minisig"), firma.into_string())?;
            println!("{} firmado", fichero.display());
        }
        _ => return Err("firmar crear PRIVADA PUBLICA | firmar firmar PRIVADA VERSION DMG NOVEDADES DESTINO".into()),
    }
    Ok(())
}

/// Solo la puede leer quien la crea, y nunca se escribe encima de otra.
fn escribir_privado(ruta: &str, texto: &str) -> std::io::Result<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(ruta)?.write_all(texto.as_bytes())
}
