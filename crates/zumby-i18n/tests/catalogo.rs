//! Que a ningún texto de la app le falte su traducción, y que no sobre ninguna.
//!
//! `ZUMBY_FALTAN=fichero cargo test -p zumby-i18n --test catalogo` escribe en el fichero las
//! entradas que faltan, listas para traducir.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const CATALOGO: &str = include_str!("../idiomas/en/LC_MESSAGES/zumby-app.po");

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn ficheros(carpeta: &Path, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(carpeta).unwrap_or_else(|e| panic!("{}: {e}", carpeta.display())).flatten() {
        let ruta = e.path();
        if ruta.is_dir() {
            ficheros(&ruta, v);
        } else if ruta.extension().is_some_and(|x| x == "rs" || x == "slint") {
            v.push(ruta);
        }
    }
}

/// El texto entre comillas que empieza en `desde` (tras los espacios), tal como está escrito.
fn literal(codigo: &str) -> Option<&str> {
    let dentro = codigo.trim_start().strip_prefix('"')?;
    let mut escapado = false;
    let fin = dentro.find(|c| {
        let cierra = c == '"' && !escapado;
        escapado = c == '\\' && !escapado;
        cierra
    })?;
    Some(&dentro[..fin])
}

/// Los `marca("texto"` de un fichero.
fn marcados<'a>(codigo: &'a str, marca: &'a str) -> impl Iterator<Item = &'a str> {
    codigo.match_indices(marca).filter_map(move |(i, _)| {
        let suelto = !codigo[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        literal(&codigo[i + marca.len()..]).filter(|_| suelto)
    })
}

struct Entrada {
    de_modulo: bool,
    id: String,
    traduccion: String,
}

/// Como están escritas: una línea por texto (el catálogo no las parte).
fn entradas() -> Vec<Entrada> {
    let mut v = Vec::new();
    let mut de_modulo = false;
    let mut id = "";
    for linea in CATALOGO.lines() {
        if linea.starts_with("msgctxt ") {
            de_modulo = true;
        } else if let Some(r) = linea.strip_prefix("msgid ") {
            id = literal(r).unwrap();
        } else if let Some(r) = linea.strip_prefix("msgstr ") {
            if !id.is_empty() {
                v.push(Entrada { de_modulo, id: id.into(), traduccion: literal(r).unwrap().into() });
            }
            de_modulo = false;
        }
    }
    v
}

fn huecos(texto: &str) -> usize {
    texto.matches('{').count()
}

#[test]
fn todo_esta_traducido() {
    let mut codigo = Vec::new();
    for c in ["apps/zumby-app/src", "apps/zumby-app/ui", "apps/zumby-web/src"] {
        ficheros(&raiz().join(c), &mut codigo);
    }
    let codigo: Vec<String> = codigo.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    let usados: BTreeSet<&str> =
        codigo.iter().flat_map(|c| ["@tr(", "t!(", "marca!("].into_iter().flat_map(move |m| marcados(c, m))).collect();
    assert!(usados.len() > 500, "solo {} textos: ¿ha cambiado la forma de marcarlos?", usados.len());

    let entradas = entradas();
    let traducidos: BTreeSet<&str> = entradas.iter().filter(|e| !e.de_modulo).map(|e| e.id.as_str()).collect();
    let faltan: Vec<_> = usados.difference(&traducidos).collect();
    if let Some(salida) = std::env::var_os("ZUMBY_FALTAN") {
        let texto: String = faltan.iter().map(|t| format!("msgid \"{t}\"\nmsgstr \"\"\n\n")).collect();
        std::fs::write(salida, texto).unwrap();
    }
    assert!(faltan.is_empty(), "sin traducir ({}): {faltan:#?}", faltan.len());
    let sobran: Vec<_> = traducidos.difference(&usados).collect();
    assert!(sobran.is_empty(), "ya no se usan ({}): {sobran:#?}", sobran.len());

    let mut vistos = BTreeSet::new();
    for e in &entradas {
        assert!(vistos.insert((e.de_modulo, &e.id)), "repetido: {}", e.id);
        assert!(!e.traduccion.is_empty(), "vacío: {}", e.id);
        assert_eq!(huecos(&e.id), huecos(&e.traduccion), "no tiene los mismos huecos: {}", e.id);
    }
}

/// Los de los módulos y el núcleo no van marcados: al menos, que sigan escritos igual.
#[test]
fn los_textos_de_los_modulos_existen() {
    let mut codigo = Vec::new();
    for c in [
        "apps/zumby-app/src",
        "apps/zumby-web/src",
        "crates/zumby-core/src",
        "crates/zumby-previas/src",
        "modules/zumby-mod-telegram/src",
        "modules/zumby-mod-signal/src",
    ] {
        ficheros(&raiz().join(c), &mut codigo);
    }
    let codigo: String = codigo.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
    let viejos: Vec<_> = entradas()
        .into_iter()
        .filter(|e| e.de_modulo)
        .filter(|e| {
            // «📷 Foto: {}» es la etiqueta y el pie.
            let etiqueta = e.id.strip_suffix(" {}").map_or(e.id.as_str(), |t| t.trim_end_matches(':'));
            !codigo.contains(&format!("\"{}\"", e.id)) && !codigo.contains(&format!("\"{etiqueta}\""))
        })
        .map(|e| e.id)
        .collect();
    assert!(viejos.is_empty(), "ya no están en el código: {viejos:#?}");
}
