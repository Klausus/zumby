//! Pinta `assets/icono/zumby.svg` a los tamaños del icono de macOS en una carpeta `.iconset`
//! (`herramientas/generar-icono.sh`).

use resvg::{tiny_skia, usvg};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [svg, destino] = &args[..] else { panic!("uso: icono FICHERO.svg CARPETA.iconset") };
    let arbol = usvg::Tree::from_data(&std::fs::read(svg).unwrap(), &usvg::Options::default()).unwrap();
    std::fs::create_dir_all(destino).unwrap();
    for lado in [16u32, 32, 128, 256, 512] {
        for (escala, sufijo) in [(1, ""), (2, "@2x")] {
            let px = lado * escala;
            let mut lienzo = tiny_skia::Pixmap::new(px, px).unwrap();
            let e = px as f32 / arbol.size().width();
            resvg::render(&arbol, tiny_skia::Transform::from_scale(e, e), &mut lienzo.as_mut());
            lienzo.save_png(format!("{destino}/icon_{lado}x{lado}{sufijo}.png")).unwrap();
        }
    }
}
