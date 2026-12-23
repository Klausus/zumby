//! Direcciones de las tarjetas de vista previa (CLAUDE.md §7): de qué web son y si son de un
//! vídeo de YouTube, que se ve en Zumby. Los demás enlaces se abren en el navegador.

/// Un vídeo de YouTube: su id y el segundo por el que empieza (`t=`).
#[derive(Clone, Debug, PartialEq)]
pub struct YouTube {
    pub id: String,
    pub desde: u32,
}

/// "blog.ejemplo.dev" de "https://www.blog.ejemplo.dev/entrada?x=1".
pub fn dominio(url: &str) -> &str {
    let resto = url.split_once("://").map_or(url, |(_, r)| r);
    let servidor = resto.split(['/', '?', '#']).next().unwrap_or("");
    // Sin usuario ni puerto: "https://youtube.com@otra.web/" es de otra.web.
    let servidor = servidor.rsplit('@').next().unwrap_or("");
    let servidor = servidor.split(':').next().unwrap_or("");
    servidor.strip_prefix("www.").unwrap_or(servidor)
}

/// El vídeo de YouTube al que lleva el enlace: `watch?v=`, `youtu.be/`, `shorts/`, `live/` y
/// `embed/`.
pub fn youtube(url: &str) -> Option<YouTube> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let sin_ancla = url.split('#').next().unwrap_or(url);
    let (direccion, parametros) = sin_ancla.split_once('?').unwrap_or((sin_ancla, ""));
    let parametro =
        |nombre: &str| parametros.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == nombre).map(|p| p.1);
    let mut ruta = direccion.splitn(4, '/').nth(3).unwrap_or("").split('/');
    let id = match dominio(url).to_ascii_lowercase().as_str() {
        "youtu.be" => ruta.next(),
        "youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtube-nocookie.com" => match ruta.next() {
            Some("watch") => parametro("v"),
            Some("shorts" | "live" | "embed") => ruta.next(),
            _ => None,
        },
        _ => None,
    }?;
    if !zumby_web::id_youtube_valido(id) {
        return None;
    }
    let desde = parametro("t").or_else(|| parametro("start")).map_or(0, segundos);
    Some(YouTube { id: id.into(), desde })
}

/// Si es una invitación a un canal o grupo privado de Telegram (`t.me/+…`, `t.me/joinchat/…` o
/// `tg://join?invite=…`), el enlace con su forma de siempre. `t.me/+34600…` es un teléfono.
pub fn invitacion(url: &str) -> Option<String> {
    let url = url.trim();
    let codigo = if let Some(c) = url.strip_prefix("tg://join?invite=") {
        c
    } else {
        let sin_web = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
        let (servidor, ruta) = sin_web.split_once('/')?;
        let servidor = servidor.to_ascii_lowercase();
        if !["t.me", "www.t.me", "telegram.me", "telegram.dog"].contains(&servidor.as_str()) {
            return None;
        }
        ruta.strip_prefix('+').filter(|c| !solo_cifras(c)).or_else(|| ruta.strip_prefix("joinchat/"))?
    };
    let codigo = codigo.split(['/', '?', '#', '&']).next().unwrap_or_default();
    let vale = !codigo.is_empty() && codigo.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    vale.then(|| format!("https://t.me/+{codigo}"))
}

fn solo_cifras(texto: &str) -> bool {
    let codigo = texto.split(['/', '?', '#']).next().unwrap_or_default();
    codigo.chars().all(|c| c.is_ascii_digit())
}

/// "90", "90s" o "1h2m3s" en segundos (0 si no se entiende).
fn segundos(texto: &str) -> u32 {
    let (mut total, mut numero) = (0u32, 0u32);
    for c in texto.chars() {
        let unidad = match c {
            '0'..='9' => {
                numero = numero.saturating_mul(10).saturating_add(c as u32 - '0' as u32);
                continue;
            }
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return 0,
        };
        total = total.saturating_add(numero.saturating_mul(unidad));
        numero = 0;
    }
    total.saturating_add(numero)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominios() {
        assert_eq!(dominio("https://www.ejemplo.dev/a/b?c"), "ejemplo.dev");
        assert_eq!(dominio("http://ejemplo.dev:8080"), "ejemplo.dev");
        assert_eq!(dominio("https://youtube.com@malo.dev/watch"), "malo.dev");
    }

    #[test]
    fn invitaciones_de_telegram() {
        let si = Some("https://t.me/+AbC-1_x".to_string());
        for url in [
            "https://t.me/+AbC-1_x",
            "t.me/+AbC-1_x?a=b",
            "http://telegram.me/joinchat/AbC-1_x/",
            "tg://join?invite=AbC-1_x",
        ] {
            assert_eq!(invitacion(url), si, "{url}");
        }
        for url in
            ["https://t.me/+34600112233", "https://t.me/rustaldia", "https://t.me/+", "https://malo.dev/+AbC", "hola"]
        {
            assert_eq!(invitacion(url), None, "{url}");
        }
    }

    #[test]
    fn enlaces_de_youtube() {
        let v = |desde| Some(YouTube { id: "M7lc1UVf-VE".into(), desde });
        assert_eq!(youtube("https://www.youtube.com/watch?v=M7lc1UVf-VE"), v(0));
        assert_eq!(youtube("https://m.youtube.com/watch?app=x&v=M7lc1UVf-VE&t=1m30s#c"), v(90));
        assert_eq!(youtube("https://youtu.be/M7lc1UVf-VE?si=abc&t=30"), v(30));
        assert_eq!(youtube("https://youtube.com/shorts/M7lc1UVf-VE"), v(0));
        assert_eq!(youtube("https://www.youtube.com/@canal"), None);
        assert_eq!(youtube("https://www.youtube.com/watch?v=corto"), None);
        assert_eq!(youtube("https://youtube.com@malo.dev/watch?v=M7lc1UVf-VE"), None);
        assert_eq!(youtube("https://ejemplo.dev/watch?v=M7lc1UVf-VE"), None);
    }
}
