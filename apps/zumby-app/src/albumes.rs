//! Álbumes: varias fotos o vídeos enviados juntos. El servicio los manda como mensajes sueltos con
//! el mismo `album`; en la conversación son un solo mosaico (`Conversacion::juntar_album`).

/// Hueco entre las fotos del mosaico.
const SEPARACION: f32 = 3.0;
/// Alto mínimo y máximo de una fila del mosaico.
const ALTO: (f32, f32) = (80.0, 300.0);
/// Proporciones (ancho / alto) a las que se recorta una foto muy alargada.
const PROPORCION: (f32, f32) = (0.6, 1.9);

/// El sitio de una foto dentro del mosaico.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hueco {
    pub x: f32,
    pub y: f32,
    pub ancho: f32,
    pub alto: f32,
}

/// Reparte las fotos, en su orden, en filas que llenan `ancho`. Recibe las medidas de cada una y
/// devuelve sus huecos y el alto de todo.
pub fn mosaico(medidas: &[(f32, f32)], ancho: f32) -> (Vec<Hueco>, f32) {
    let proporcion =
        |(w, h): (f32, f32)| if w > 0.0 && h > 0.0 { (w / h).clamp(PROPORCION.0, PROPORCION.1) } else { 1.0 };
    let mut huecos = Vec::with_capacity(medidas.len());
    let mut y = 0.0;
    let mut quedan = medidas;
    for cuantas in filas(medidas.len()) {
        let (fila, resto) = quedan.split_at(cuantas);
        quedan = resto;
        if y > 0.0 {
            y += SEPARACION;
        }
        let util = ancho - SEPARACION * (cuantas - 1) as f32;
        let suma: f32 = fila.iter().map(|m| proporcion(*m)).sum();
        let alto = (util / suma).clamp(ALTO.0, ALTO.1).round();
        let mut x = 0.0;
        for (i, m) in fila.iter().enumerate() {
            // La última llega justo hasta el borde.
            let w = if i + 1 == cuantas { ancho - x } else { (util * proporcion(*m) / suma).round() };
            huecos.push(Hueco { x, y, ancho: w, alto });
            x += w + SEPARACION;
        }
        y += alto;
    }
    (huecos, y)
}

/// Cuántas fotos van en cada fila: de 1 a 3, con las filas más llenas abajo.
fn filas(n: usize) -> Vec<usize> {
    match n {
        0 => Vec::new(),
        1..=2 => vec![n],
        3 => vec![1, 2],
        4 => vec![2, 2],
        _ => {
            // Tantas filas de 2 como hagan falta para que el resto sean de 3.
            let de_dos = (3 - n % 3) % 3;
            let mut v = vec![2; de_dos];
            v.resize(de_dos + (n - 2 * de_dos) / 3, 3);
            v
        }
    }
}

/// Medidas de una foto que llena su hueco sin deformarse (sobra por los lados o por arriba): a ese
/// tamaño se decodifica.
pub fn que_llene(medidas: (f32, f32), h: &Hueco) -> (f32, f32) {
    if medidas.0 <= 0.0 || medidas.1 <= 0.0 {
        return (h.ancho, h.alto);
    }
    let escala = (h.ancho / medidas.0).max(h.alto / medidas.1);
    // Una panorámica muy larga no merece decodificarse entera a lo grande.
    ((medidas.0 * escala).min(h.ancho * 3.0), (medidas.1 * escala).min(h.alto * 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filas_de_un_mosaico() {
        for n in 1..=12 {
            let f = filas(n);
            assert_eq!(f.iter().sum::<usize>(), n, "{n}: {f:?}");
            assert!(f.iter().all(|c| (1..=3).contains(c)), "{n}: {f:?}");
        }
        assert_eq!((filas(5), filas(7), filas(10)), (vec![2, 3], vec![2, 2, 3], vec![2, 2, 3, 3]));
    }

    #[test]
    fn el_mosaico_llena_el_ancho() {
        let medidas = [(1280.0, 720.0), (720.0, 1280.0), (0.0, 0.0), (4000.0, 300.0), (800.0, 800.0)];
        let (huecos, alto) = mosaico(&medidas, 456.0);
        assert_eq!(huecos.len(), 5);
        for ultimo in [huecos[1], huecos[4]] {
            assert!((ultimo.x + ultimo.ancho - 456.0).abs() < 0.01);
        }
        assert_eq!(huecos[0].y, 0.0);
        assert!(huecos[2].y > huecos[0].alto && huecos.iter().all(|h| h.y + h.alto <= alto && h.ancho > 40.0));
    }

    #[test]
    fn tamano_que_llena() {
        let h = Hueco { x: 0.0, y: 0.0, ancho: 100.0, alto: 100.0 };
        assert_eq!(que_llene((200.0, 100.0), &h), (200.0, 100.0));
        assert_eq!(que_llene((50.0, 100.0), &h), (100.0, 200.0));
        assert_eq!(que_llene((0.0, 0.0), &h), (100.0, 100.0));
    }
}
