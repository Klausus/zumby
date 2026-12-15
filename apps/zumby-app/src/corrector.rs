//! Corrector ortográfico con `spellbook` y el diccionario de español de LibreOffice.

use std::collections::HashSet;
use std::path::Path;

pub struct Corrector {
    diccionario: spellbook::Dictionary,
}

/// Una palabra que no está en el diccionario, con sus sugerencias.
pub struct Dudosa {
    pub palabra: String,
    pub sugerencias: Vec<String>,
}

impl Corrector {
    pub fn cargar(carpeta: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let aff = std::fs::read_to_string(carpeta.join("es_ES.aff"))?;
        let dic = std::fs::read_to_string(carpeta.join("es_ES.dic"))?;
        let diccionario = spellbook::Dictionary::new(&aff, &dic).map_err(|e| format!("{e}"))?;
        Ok(Self { diccionario })
    }

    /// Revisa el texto. La última palabra no se revisa mientras se está escribiendo
    /// (si el texto no acaba en un separador).
    pub fn revisar(&self, texto: &str, max_dudosas: usize) -> Vec<Dudosa> {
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
    use super::reemplazar;

    #[test]
    fn reemplaza_solo_palabras_completas() {
        assert_eq!(reemplazar("ola, hola ola", "ola", "hola"), "hola, hola ola");
        assert_eq!(reemplazar("caza cazador", "caza", "casa"), "casa cazador");
        assert_eq!(reemplazar("nada", "x", "y"), "nada");
    }
}
