//! Corrector ortográfico con `spellbook` y los diccionarios de LibreOffice, en el idioma de la app.

use std::collections::HashSet;
use std::path::Path;

use zumby_i18n::Idioma;

pub struct Corrector {
    diccionario: spellbook::Dictionary,
}

/// Una palabra que no está en el diccionario, con sus sugerencias.
pub struct Dudosa {
    pub palabra: String,
    pub sugerencias: Vec<String>,
}

impl Corrector {
    pub fn cargar(carpeta: &Path, idioma: Idioma) -> Result<Self, Box<dyn std::error::Error>> {
        let nombre = match idioma {
            Idioma::Espanol => "es_ES",
            Idioma::Ingles => "en_US",
        };
        let aff = std::fs::read_to_string(carpeta.join(nombre).with_extension("aff"))?;
        let dic = std::fs::read_to_string(carpeta.join(nombre).with_extension("dic"))?;
        let diccionario = spellbook::Dictionary::new(&aff, &dic).map_err(|e| format!("{e}"))?;
        Ok(Self { diccionario })
    }

    /// Revisa el texto. La última palabra no se revisa mientras se está escribiendo
    /// (si el texto no acaba en un separador).
    pub fn revisar(&self, texto: &str, max_dudosas: usize) -> Vec<Dudosa> {
        let texto = &sin_direcciones(texto);
        let mut palabras: Vec<&str> = palabras(texto).collect();
        if texto.chars().last().is_some_and(es_parte_de_palabra) {
            palabras.pop();
        }
        let mut vistas = HashSet::new();
        let mut dudosas = Vec::new();
        for palabra in palabras {
            if dudosas.len() >= max_dudosas {
                break;
            }
            if palabra.chars().any(|c| c.is_numeric()) || self.diccionario.check(palabra) || !vistas.insert(palabra) {
                continue;
            }
            let mut sugerencias = Vec::new();
            self.diccionario.suggest(palabra, &mut sugerencias);
            sugerencias.truncate(3);
            dudosas.push(Dudosa { palabra: palabra.to_string(), sugerencias });
        }
        dudosas
    }
}

fn es_parte_de_palabra(c: char) -> bool {
    c.is_alphanumeric() || c == '\''
}

/// El texto sin las direcciones web, que no son palabras.
fn sin_direcciones(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = ["https://", "http://", "www."].iter().filter_map(|p| resto.find(p)).min() {
        salida.push_str(&resto[..i]);
        salida.push(' ');
        resto = resto[i..].find(char::is_whitespace).map_or("", |fin| &resto[i + fin..]);
    }
    salida + resto
}

fn palabras(texto: &str) -> impl Iterator<Item = &str> {
    texto.split(|c: char| !es_parte_de_palabra(c)).filter(|p| !p.is_empty())
}

/// Sustituye la primera aparición de `palabra` como palabra completa.
pub fn reemplazar(texto: &str, palabra: &str, nueva: &str) -> String {
    let mut desde = 0;
    while let Some(pos) = texto[desde..].find(palabra) {
        let inicio = desde + pos;
        let fin = inicio + palabra.len();
        let antes_ok = !texto[..inicio].chars().last().is_some_and(es_parte_de_palabra);
        let despues_ok = !texto[fin..].chars().next().is_some_and(es_parte_de_palabra);
        if antes_ok && despues_ok {
            return format!("{}{}{}", &texto[..inicio], nueva, &texto[fin..]);
        }
        desde = fin;
    }
    texto.to_string()
}

#[cfg(test)]
mod tests {
    use super::{reemplazar, sin_direcciones};

    #[test]
    fn las_direcciones_no_se_revisan() {
        assert_eq!(sin_direcciones("ve a https://a.es/xyz ya"), "ve a   ya");
        assert_eq!(sin_direcciones("[camión](https://a.es) y www.b.es"), "[camión](  y  ");
        assert_eq!(sin_direcciones("nada"), "nada");
    }

    #[test]
    fn reemplaza_solo_palabras_completas() {
        assert_eq!(reemplazar("ola, hola ola", "ola", "hola"), "hola, hola ola");
        assert_eq!(reemplazar("caza cazador", "caza", "casa"), "casa cazador");
        assert_eq!(reemplazar("nada", "x", "y"), "nada");
    }
}
