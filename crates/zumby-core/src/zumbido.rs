//! Detección de zumbidos (CLAUDE.md §8).
//!
//! Convención: un zumbido es un mensaje cuyo texto es solo el emoji 📳 (U+1F4F3).
//! Se detecta en el core, no en los módulos, para que valga para cualquier servicio.

/// Devuelve `true` si el texto es un zumbido: solo 📳, ignorando espacios y el selector FE0F.
pub fn es_zumbido(texto: &str) -> bool {
    let mut resto = texto.chars().filter(|c| !c.is_whitespace() && *c != '\u{FE0F}');
    resto.next() == Some('\u{1F4F3}') && resto.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::es_zumbido;

    #[test]
    fn reconoce_zumbidos() {
        assert!(es_zumbido("📳"));
        assert!(es_zumbido("📳\u{FE0F}"));
        assert!(es_zumbido("  📳 \n"));
    }

    #[test]
    fn descarta_lo_demas() {
        assert!(!es_zumbido(""));
        assert!(!es_zumbido("   "));
        assert!(!es_zumbido("📳📳"));
        assert!(!es_zumbido("hola 📳"));
        assert!(!es_zumbido("📱"));
    }
}
