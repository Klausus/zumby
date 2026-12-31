//! Convierte imágenes de emojis en una fuente en mapa de bits (sbix), que es lo que dibuja el
//! motor de texto (CLAUDE.md §10).
//!
//! Cada emoji es un glifo con su PNG. Los de un solo carácter van en la tabla `cmap`; las
//! secuencias (familias, tonos de piel, banderas), como ligaduras en `GSUB`. Las ligaduras no
//! llevan U+FE0F: una primera regla lo quita de detrás de cualquier carácter.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::gsub::{
    Gsub, Ligature, LigatureSet, LigatureSubstFormat1, SubstitutionLookup, SubstitutionLookupList,
};
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::layout::{
    CoverageTable, Feature, FeatureList, FeatureRecord, LangSys, Lookup, LookupFlag, Script, ScriptList, ScriptRecord,
};
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{FWord, GlyphId, GlyphId16, NameId, Tag, UfWord};
use zumby_i18n::t;

/// Lado de las imágenes, en píxeles: un emoji grande (34 px) en una pantalla Retina mide 68.
pub const LADO: u32 = 72;
/// Píxeles por em: la imagen ocupa algo más que la altura de la letra, como en Noto.
const PPEM: u16 = 64;
const UPEM: u16 = 1024;
/// Ancho de un emoji y altura de su centro, en unidades de la fuente (los de Noto).
const AVANCE: u16 = 1278;
const CENTRO: i32 = 347;

const SELECTOR: char = '\u{FE0F}';

/// Los emojis (la secuencia sin U+FE0F y su PNG de 72×72), convertidos en una fuente.
pub fn crear(emojis: &BTreeMap<Vec<char>, Vec<u8>>, familia: &str) -> Result<Vec<u8>, String> {
    // Glifos: 0, el vacío; luego los emojis; y al final, los caracteres que solo salen dentro de una
    // secuencia (el que une las familias, las letras de las banderas…), sin dibujo ni ancho.
    let mut glifos: Vec<Option<&[u8]>> = vec![None];
    let mut caracteres: BTreeMap<char, u16> = BTreeMap::new();
    let mut secuencias: Vec<(&[char], u16)> = Vec::new();
    for (secuencia, png) in emojis {
        let id = u16::try_from(glifos.len()).map_err(|_| t!("Demasiados emojis."))?;
        match secuencia.as_slice() {
            [] => continue,
            [c] => {
                caracteres.insert(*c, id);
            }
            varios => secuencias.push((varios, id)),
        }
        glifos.push(Some(png));
    }
    let sueltos = secuencias.iter().flat_map(|(s, _)| s.iter().copied()).chain([SELECTOR]);
    for c in sueltos {
        if let Entry::Vacant(sitio) = caracteres.entry(c) {
            sitio.insert(u16::try_from(glifos.len()).map_err(|_| t!("Demasiados emojis."))?);
            glifos.push(None);
        }
    }

    let error = |e: &dyn std::fmt::Display| t!("No se pudo crear la fuente: {e}");
    let mut f = FontBuilder::new();
    let cmap = Cmap::from_mappings(caracteres.iter().map(|(c, g)| (*c, GlyphId::new(u32::from(*g)))))
        .map_err(|e| error(&e))?;
    let medidas = glifos.iter().map(|g| LongMetric::new(if g.is_some() { AVANCE } else { 0 }, 0)).collect();
    let total = glifos.len() as u16;
    let (sube, baja) = (950, -250);
    f.add_table(&cmap).map_err(|e| error(&e))?;
    f.add_table(&gsub(&caracteres, &secuencias)).map_err(|e| error(&e))?;
    f.add_table(&Head {
        units_per_em: UPEM,
        x_max: AVANCE as i16,
        y_min: baja,
        y_max: sube,
        lowest_rec_ppem: 8,
        ..Head::default()
    })
    .map_err(|e| error(&e))?;
    f.add_table(&Hhea {
        ascender: FWord::new(sube),
        descender: FWord::new(baja),
        advance_width_max: UfWord::new(AVANCE),
        caret_slope_rise: 1,
        number_of_h_metrics: total,
        ..Hhea::default()
    })
    .map_err(|e| error(&e))?;
    f.add_table(&Hmtx::new(medidas, Vec::new())).map_err(|e| error(&e))?;
    f.add_table(&Maxp::new(total)).map_err(|e| error(&e))?;
    let nombre = |id: u16, valor: &str| NameRecord::new(3, 1, 0x409, NameId::new(id), valor.to_string().into());
    f.add_table(&Name::new(vec![
        nombre(1, familia),
        nombre(2, "Regular"),
        nombre(4, familia),
        nombre(6, "ZumbyEmojis"),
    ]))
    .map_err(|e| error(&e))?;
    f.add_table(&Os2 {
        us_weight_class: 400,
        us_width_class: 5,
        s_typo_ascender: sube,
        s_typo_descender: baja,
        us_win_ascent: sube as u16,
        us_win_descent: baja.unsigned_abs(),
        ..Os2::default()
    })
    .map_err(|e| error(&e))?;
    f.add_table(&Post::default()).map_err(|e| error(&e))?;
    f.add_raw(Tag::new(b"sbix"), sbix(&glifos));
    Ok(f.build())
}

/// Dos reglas, en orden: «X + U+FE0F → X» y las secuencias.
fn gsub(caracteres: &BTreeMap<char, u16>, secuencias: &[(&[char], u16)]) -> Gsub {
    let id = |c: char| GlyphId16::new(caracteres[&c]);
    let selector = id(SELECTOR);
    let mut quitar: BTreeMap<GlyphId16, Vec<Ligature>> = BTreeMap::new();
    for (c, g) in caracteres {
        if *c != SELECTOR {
            let g = GlyphId16::new(*g);
            quitar.insert(g, vec![Ligature::new(g, vec![selector])]);
        }
    }
    let mut unir: BTreeMap<GlyphId16, Vec<Ligature>> = BTreeMap::new();
    // Primero las más largas: 👨‍👩‍👧‍👦 antes que 👨‍👩‍👧.
    let mut largas = secuencias.to_vec();
    largas.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
    for (s, g) in largas {
        let resto = s[1..].iter().map(|c| id(*c)).collect();
        unir.entry(id(s[0])).or_default().push(Ligature::new(GlyphId16::new(g), resto));
    }
    let reglas: Vec<SubstitutionLookup> =
        [quitar, unir].into_iter().filter(|r| !r.is_empty()).map(|r| SubstitutionLookup::Ligature(regla(r))).collect();
    let indices: Vec<u16> = (0..reglas.len() as u16).collect();
    Gsub::new(
        ScriptList::new(vec![ScriptRecord::new(
            Tag::new(b"DFLT"),
            Script::new(Some(LangSys::new(vec![0])), Vec::new()),
        )]),
        FeatureList::new(vec![FeatureRecord::new(Tag::new(b"ccmp"), Feature::new(None, indices))]),
        SubstitutionLookupList::new(reglas),
    )
}

/// En trozos: los desplazamientos dentro de cada tabla son de 16 bits (64 KB).
fn regla(ligaduras: BTreeMap<GlyphId16, Vec<Ligature>>) -> Lookup<LigatureSubstFormat1> {
    let peso = |l: &[Ligature]| 4 + l.iter().map(|l| 8 + 2 * l.component_glyph_ids.len()).sum::<usize>();
    let mut tablas = Vec::new();
    let mut parte: Vec<(GlyphId16, Vec<Ligature>)> = Vec::new();
    let mut ocupado = 0;
    let cerrar = |parte: &mut Vec<(GlyphId16, Vec<Ligature>)>| {
        let cobertura: CoverageTable = parte.iter().map(|(g, _)| *g).collect();
        LigatureSubstFormat1::new(cobertura, parte.drain(..).map(|(_, l)| LigatureSet::new(l)).collect())
    };
    for (g, l) in ligaduras {
        if ocupado + peso(&l) > 24_000 && !parte.is_empty() {
            tablas.push(cerrar(&mut parte));
            ocupado = 0;
        }
        ocupado += peso(&l);
        parte.push((g, l));
    }
    if !parte.is_empty() {
        tablas.push(cerrar(&mut parte));
    }
    Lookup::new(LookupFlag::empty(), tablas)
}

/// La tabla de las imágenes, a mano: `write-fonts` no escribe los PNG.
fn sbix(glifos: &[Option<&[u8]>]) -> Vec<u8> {
    let escala = |unidades: i32| (unidades * i32::from(PPEM) + i32::from(UPEM) / 2) / i32::from(UPEM);
    let x = (escala(i32::from(AVANCE)) - LADO as i32) / 2;
    let y = escala(CENTRO) - LADO as i32 / 2;
    let mut t = Vec::new();
    // Versión, «dibujar también el contorno» (siempre 1), un tamaño y dónde está.
    t.extend(1u16.to_be_bytes());
    t.extend(1u16.to_be_bytes());
    t.extend(1u32.to_be_bytes());
    t.extend(12u32.to_be_bytes());
    t.extend(PPEM.to_be_bytes());
    t.extend(72u16.to_be_bytes());
    let mut sitio = 4 + 4 * (glifos.len() as u32 + 1);
    for g in glifos {
        t.extend(sitio.to_be_bytes());
        sitio += g.map_or(0, |png| 8 + png.len() as u32);
    }
    t.extend(sitio.to_be_bytes());
    for png in glifos.iter().flatten() {
        t.extend((x as i16).to_be_bytes());
        t.extend((y as i16).to_be_bytes());
        t.extend(b"png ");
        t.extend(*png);
    }
    t
}
