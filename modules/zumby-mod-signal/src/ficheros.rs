//! Los ficheros: bajarlos del servidor de Signal y descifrarlos, y preparar los que se envían.

use std::path::{Path, PathBuf};

use futures::AsyncReadExt;
use presage::libsignal_service::attachment_cipher::decrypt_in_place;
use presage::libsignal_service::configuration::SignalServers;
use presage::libsignal_service::push_service::PushService;
use presage::proto::AttachmentPointer;
use sha2::{Digest, Sha256};

/// Signal no admite más.
pub const MAX_FICHERO: u64 = 100 * 1024 * 1024;

pub enum Fallo {
    /// Ya no está en el servidor (los borra a las pocas semanas) o nunca se supo dónde.
    NoEsta,
    Otro(String),
}

/// Baja un fichero y lo descifra.
pub async fn bajar(servidores: SignalServers, p: &AttachmentPointer) -> Result<Vec<u8>, Fallo> {
    let clave = <[u8; 64]>::try_from(p.key()).map_err(|_| Fallo::NoEsta)?;
    if p.attachment_identifier.is_none() {
        return Err(Fallo::NoEsta);
    }
    let otro = |e: &dyn std::fmt::Display| Fallo::Otro(e.to_string());
    // Sin las credenciales de la cuenta: no hacen falta.
    let mut servidor = PushService::new(servidores, None, "presage");
    let mut bajada = servidor.get_attachment(p).await.map_err(|e| {
        let texto = format!("{e:?}");
        if ["404", "403", "410"].iter().any(|c| texto.contains(c)) { Fallo::NoEsta } else { otro(&e) }
    })?;
    // El cifrado y el relleno añaden un poco.
    let maximo = MAX_FICHERO + MAX_FICHERO / 10;
    if bajada.content_length.is_some_and(|l| l > maximo) {
        return Err(Fallo::Otro("el fichero es demasiado grande".into()));
    }
    let mut bytes = Vec::new();
    (&mut bajada.stream).take(maximo).read_to_end(&mut bytes).await.map_err(|e| otro(&e))?;
    let (digest, tamano) = (p.digest.clone(), p.size.map(|t| t as usize));
    tokio::task::spawn_blocking(move || descifrar(bytes, clave, digest.as_deref(), tamano))
        .await
        .map_err(|e| otro(&e))?
}

/// `digest` puede faltar en lo que viene del historial: el cifrado ya comprueba que es auténtico.
fn descifrar(
    mut bytes: Vec<u8>,
    clave: [u8; 64],
    digest: Option<&[u8]>,
    tamano: Option<usize>,
) -> Result<Vec<u8>, Fallo> {
    if digest.is_some_and(|d| Sha256::digest(&bytes)[..] != *d) {
        return Err(Fallo::Otro("el fichero no es el que se envió".into()));
    }
    decrypt_in_place(clave, &mut bytes).map_err(|e| Fallo::Otro(e.to_string()))?;
    if let Some(t) = tamano {
        bytes.truncate(t);
    }
    Ok(bytes)
}

/// Cómo empiezan en el disco los ficheros de un mensaje: no dice de quién son.
pub fn prefijo(chat: &str, ts: u64) -> String {
    hex::encode(&Sha256::digest(format!("{chat}/{ts}"))[..16])
}

pub fn ruta(carpeta: &Path, chat: &str, ts: u64, parte: &str, p: &AttachmentPointer) -> PathBuf {
    carpeta.join(format!("{}-{parte}.{}", prefijo(chat, ts), extension(p)))
}

/// La extensión, para que el sistema sepa con qué abrirlo.
fn extension(p: &AttachmentPointer) -> String {
    let del_nombre = Path::new(p.file_name()).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if (1..=8).contains(&del_nombre.len()) && del_nombre.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return del_nombre.to_ascii_lowercase();
    }
    match p.content_type().split(';').next().unwrap_or_default() {
        "image/jpeg" => "jpg",
        "image/png" | "image/apng" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/heic" => "heic",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "audio/aac" => "aac",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/mpeg" => "mp3",
        "audio/ogg" => "ogg",
        "application/pdf" => "pdf",
        _ => "bin",
    }
    .into()
}

pub fn guardar(ruta: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    let nuevo = ruta.with_extension("nuevo");
    std::fs::write(&nuevo, bytes)?;
    std::fs::rename(nuevo, ruta)
}

/// Borra los ficheros de unos mensajes.
pub fn borrar(carpeta: &Path, chat: &str, marcas: &[u64]) {
    let prefijos: Vec<String> = marcas.iter().map(|ts| prefijo(chat, *ts)).collect();
    for f in std::fs::read_dir(carpeta).into_iter().flatten().flatten() {
        let nombre = f.file_name();
        if prefijos.iter().any(|p| nombre.to_string_lossy().starts_with(p.as_str())) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Una nota de voz (OGG Opus) en MP3: los iPhone no reproducen OGG. Es el formato de Signal en
/// el ordenador.
pub fn a_mp3(ogg: &[u8]) -> Result<Vec<u8>, String> {
    use mp3lame_encoder::{Bitrate, Builder, FlushNoGap, MonoPcm, Quality};
    let error = |e: &dyn std::fmt::Debug| format!("{e:?}");
    let mut lector = ogg::PacketReader::new(std::io::Cursor::new(ogg));
    let mut opus = opus_decoder::OpusDecoder::new(48_000, 1).map_err(|e| error(&e))?;
    let mut mp3 = Builder::new()
        .ok_or("sin memoria")?
        .with_num_channels(1)
        .and_then(|b| b.with_sample_rate(48_000))
        .and_then(|b| b.with_brate(Bitrate::Kbps64))
        .and_then(|b| b.with_quality(Quality::Good))
        .and_then(|b| b.build())
        .map_err(|e| error(&e))?;
    // Un paquete Opus dura 120 ms como mucho.
    let mut bloque = vec![0.0f32; 5760];
    let mut salida = Vec::new();
    let mut paquetes = 0;
    while let Some(paquete) = lector.read_packet().map_err(|e| error(&e))? {
        paquetes += 1;
        // Los dos primeros son cabeceras.
        if paquetes <= 2 {
            continue;
        }
        let n = opus.decode_float(&paquete.data, &mut bloque, false).map_err(|e| error(&e))?;
        salida.reserve(mp3lame_encoder::max_required_buffer_size(n));
        mp3.encode_to_vec(MonoPcm(&bloque[..n]), &mut salida).map_err(|e| error(&e))?;
    }
    salida.reserve(mp3lame_encoder::max_required_buffer_size(0));
    mp3.flush_to_vec::<FlushNoGap>(&mut salida).map_err(|e| error(&e))?;
    Ok(salida)
}

/// Una foto sin sus metadatos: dónde se hizo, con qué móvil, la miniatura… Se queda el giro.
/// Signal no los quita en el servidor (no puede ver la foto).
pub fn sin_metadatos(foto: &[u8]) -> Result<Vec<u8>, String> {
    let limpia = match foto {
        [0xFF, 0xD8, ..] => jpeg(foto),
        [0x89, b'P', b'N', b'G', ..] => png(foto),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp(foto),
        _ => None,
    };
    limpia.ok_or_else(|| "la foto está dañada".into())
}

/// El tipo de una foto que ha pasado por [`sin_metadatos`].
pub fn tipo_foto(foto: &[u8]) -> &'static str {
    match foto.first() {
        Some(0x89) => "image/png",
        Some(b'R') => "image/webp",
        _ => "image/jpeg",
    }
}

fn jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut v = vec![0xFF, 0xD8];
    let mut resto = Vec::with_capacity(b.len());
    let mut giro = None;
    let mut i = 2;
    loop {
        // Puede haber relleno (0xFF) antes de cada marca.
        while b.get(i)? == &0xFF && b.get(i + 1)? == &0xFF {
            i += 1;
        }
        if b[i] != 0xFF {
            return None;
        }
        let marca = b[i + 1];
        // Fin de la imagen: lo que venga detrás (el vídeo de una foto con movimiento) no se manda.
        if marca == 0xD9 {
            resto.extend([0xFF, 0xD9]);
            break;
        }
        let largo = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
        let mut fin = i + 2 + largo;
        let datos = b.get(i + 4..fin)?;
        match marca {
            // Exif o XMP, IPTC y comentarios.
            0xE1 => giro = giro.or_else(|| orientacion(datos)),
            0xED | 0xFE => {}
            // Índice de otras imágenes que ya no van.
            0xE2 if datos.starts_with(b"MPF\0") => {}
            0xDA => {
                // Los datos de la imagen: hasta la siguiente marca.
                while !(b.get(fin)? == &0xFF && !matches!(b.get(fin + 1)?, 0x00 | 0xD0..=0xD7 | 0xFF)) {
                    fin += 1;
                }
                resto.extend(&b[i..fin]);
            }
            _ => resto.extend(&b[i..fin]),
        }
        i = fin;
    }
    if let Some(giro @ 2..=8) = giro {
        v.extend([0xFF, 0xE1, 0, 34]);
        v.extend(b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
        v.extend([giro, 0, 0, 0, 0, 0, 0]);
    }
    v.extend(resto);
    Some(v)
}

/// El giro que dice el Exif (etiqueta 0x0112).
fn orientacion(app1: &[u8]) -> Option<u8> {
    let t = app1.strip_prefix(b"Exif\0\0")?;
    let grande = t.starts_with(b"MM");
    let u16_en = |i: usize| {
        let p = [*t.get(i)?, *t.get(i + 1)?];
        Some(if grande { u16::from_be_bytes(p) } else { u16::from_le_bytes(p) })
    };
    let p = t.get(4..8)?.try_into().ok()?;
    let ifd = if grande { u32::from_be_bytes(p) } else { u32::from_le_bytes(p) } as usize;
    (0..u16_en(ifd)? as usize)
        .map(|n| ifd + 2 + n * 12)
        .find(|e| u16_en(*e) == Some(0x0112))
        .and_then(|e| u16_en(e + 8))
        .and_then(|g| g.try_into().ok())
}

fn png(b: &[u8]) -> Option<Vec<u8>> {
    let mut v = b.get(..8)?.to_vec();
    let mut i = 8;
    loop {
        let largo = u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
        let tipo = b.get(i + 4..i + 8)?;
        let trozo = b.get(i..i.checked_add(largo)?.checked_add(12)?)?;
        if !matches!(tipo, b"eXIf" | b"tEXt" | b"iTXt" | b"zTXt" | b"tIME") {
            v.extend(trozo);
        }
        if tipo == b"IEND" {
            return Some(v);
        }
        i += trozo.len();
    }
}

fn webp(b: &[u8]) -> Option<Vec<u8>> {
    let mut v = b.get(..12)?.to_vec();
    let mut i = 12;
    while i + 8 <= b.len() {
        let largo = u32::from_le_bytes(b.get(i + 4..i + 8)?.try_into().ok()?) as usize;
        let fin = i.checked_add(8)?.checked_add(largo)?;
        let trozo = b.get(i..(fin + largo % 2).min(b.len()).max(fin))?;
        match &b[i..i + 4] {
            b"EXIF" | b"XMP " => {}
            b"VP8X" => {
                let donde = v.len() + 8;
                v.extend(trozo);
                // Ya no los lleva.
                *v.get_mut(donde)? &= !0x0C;
            }
            _ => v.extend(trozo),
        }
        i += trozo.len();
    }
    let total = u32::try_from(v.len() - 8).ok()?;
    v[4..8].copy_from_slice(&total.to_le_bytes());
    Some(v)
}

#[cfg(test)]
mod tests {
    use presage::libsignal_service::attachment_cipher::encrypt_in_place;

    use super::*;

    #[test]
    fn descifrar_un_fichero() {
        let clave = [5; 64];
        let mut cifrado = b"hola con relleno\0\0\0".to_vec();
        encrypt_in_place([1; 16], clave, &mut cifrado);
        let digest = Sha256::digest(&cifrado).to_vec();
        let bien = |d: Option<&[u8]>, c: [u8; 64]| descifrar(cifrado.clone(), c, d, Some(16)).ok();
        assert_eq!(bien(Some(&digest), clave).unwrap(), b"hola con relleno");
        assert_eq!(bien(None, clave).unwrap(), b"hola con relleno");
        assert!(bien(Some(&[0; 32]), clave).is_none());
        assert!(bien(None, [6; 64]).is_none());
    }

    #[test]
    fn la_extension_no_se_fia_del_nombre() {
        let e = |nombre: &str, tipo: &str| {
            extension(&AttachmentPointer {
                file_name: Some(nombre.into()),
                content_type: Some(tipo.into()),
                ..Default::default()
            })
        };
        assert_eq!(e("Informe.PDF", ""), "pdf");
        assert_eq!(e("a.b/../../x", "image/jpeg"), "jpg");
        assert_eq!(e("", "audio/ogg; codecs=opus"), "ogg");
        assert_eq!(e("nada", "raro"), "bin");
    }

    /// Con `ZUMBY_FOTOS_PRUEBA=carpeta`: cada foto pierde el texto «SECRETO» de sus metadatos.
    #[test]
    fn metadatos_de_fotos() {
        // A mano: Exif con giro 6 y un texto, un comentario, datos con un 0xFF escapado y cola.
        let mut exif = b"Exif\0\0II\x2A\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0SECRETO".to_vec();
        let mut foto = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, exif.len() as u8 + 2];
        foto.append(&mut exif);
        foto.extend(b"\xFF\xFE\0\x09SECRETO\xFF\xDA\0\x04ab\x01\xFF\0\x02\xFF\xD9SECRETO");
        let limpia = sin_metadatos(&foto).unwrap();
        assert!(!limpia.windows(7).any(|v| v == b"SECRETO"));
        assert!(limpia.ends_with(b"\xFF\xDA\0\x04ab\x01\xFF\0\x02\xFF\xD9"));
        assert_eq!(&limpia[2..4], [0xFF, 0xE1]);
        let largo = u16::from_be_bytes([limpia[4], limpia[5]]) as usize;
        assert_eq!(orientacion(&limpia[6..4 + largo]), Some(6));
        assert_eq!(limpia[4 + largo], 0xFF);
        assert!(sin_metadatos(&foto[..20]).is_err());
        assert!(sin_metadatos(b"otra cosa").is_err());

        let Ok(carpeta) = std::env::var("ZUMBY_FOTOS_PRUEBA") else { return };
        for f in std::fs::read_dir(carpeta).unwrap().flatten().filter(|f| f.path().is_file()) {
            let limpia = sin_metadatos(&std::fs::read(f.path()).unwrap()).unwrap();
            assert!(!limpia.windows(7).any(|v| v == b"SECRETO"), "{:?}", f.path());
            std::fs::create_dir_all(f.path().parent().unwrap().join("limpias")).unwrap();
            std::fs::write(f.path().parent().unwrap().join("limpias").join(f.file_name()), limpia).unwrap();
        }
    }

    /// Con `ZUMBY_NOTA_PRUEBA=nota.ogg`, deja la nota en MP3 al lado.
    #[test]
    fn nota_a_mp3() {
        assert!(a_mp3(b"no es un ogg").is_err() || a_mp3(b"no es un ogg").unwrap().len() < 2000);
        let Ok(nota) = std::env::var("ZUMBY_NOTA_PRUEBA") else { return };
        let mp3 = a_mp3(&std::fs::read(&nota).unwrap()).unwrap();
        std::fs::write(Path::new(&nota).with_extension("mp3"), mp3).unwrap();
    }
}
