//! Enseña la vista previa de unos enlaces: `cargo run -p zumby-previas --example ver -- URL…`

fn main() {
    let opciones = zumby_previas::Opciones { carpeta: std::env::temp_dir().join("zumby-previas"), red_local: false };
    for texto in std::env::args().skip(1) {
        let inicio = std::time::Instant::now();
        let resultado = zumby_previas::primer_enlace(&texto).map(|(_, url)| zumby_previas::generar(&url, &opciones));
        println!("{texto} ({:.1?})\n{resultado:#?}\n", inicio.elapsed());
    }
}
