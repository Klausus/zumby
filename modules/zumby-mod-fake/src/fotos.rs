//! Fotos de perfil de algunos chats y participantes (dibujadas con ffmpeg, propias).

use std::path::Path;

const PREFIJO: &str = "perfil:";
/// Como en Signal: dice que puede tener foto, pero al pedirla no hay.
const SIN_FOTO: &str = "marc";

const FOTOS: &[(&str, &[u8])] = &[
    ("ana", include_bytes!("../fotos/ana.jpg")),
    ("familia", include_bytes!("../fotos/familia.jpg")),
    ("tech", include_bytes!("../fotos/tech.jpg")),
    ("laura", include_bytes!("../fotos/laura.jpg")),
    ("joan", include_bytes!("../fotos/joan.jpg")),
];

/// La foto de un chat (por su id) o de un participante (por su nombre).
pub fn de(quien: &str) -> Option<String> {
    let foto = match quien {
        "1" | "Ana García" => "ana",
        "2" | "Marc Puig" => SIN_FOTO,
        "4" => "familia",
        "7" => "tech",
        "Laura Vidal" => "laura",
        "yo" => "joan",
        _ => return None,
    };
    Some(format!("{PREFIJO}{foto}"))
}

/// La ruta de una foto, que se escribe en `carpeta` (vacía: no tiene). `None`: no es una foto.
pub fn descargar(id: &str, carpeta: &Path) -> Option<std::io::Result<String>> {
    let nombre = id.strip_prefix(PREFIJO)?;
    let Some((_, bytes)) = FOTOS.iter().find(|(n, _)| *n == nombre) else { return Some(Ok(String::new())) };
    let ruta = carpeta.join(format!("perfil-{nombre}.jpg"));
    Some(std::fs::write(&ruta, bytes).map(|()| ruta.display().to_string()))
}
