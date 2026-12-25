//! Las tarjetas de una encuesta y de un contacto, dentro de un mensaje (`ui/encuestas.slint`).

use slint::{ModelRc, SharedString, VecModel};
use zumby_core::protocolo::Poll;

use crate::{Contacto, Encuesta, OpcionEncuesta};

pub fn de(p: &Poll) -> Encuesta {
    // El 100 % es la gente que ha votado, no la suma: se puede votar más de una.
    let total = p.voters.max(p.options.iter().filter_map(|o| o.votes).max().unwrap_or(0)).max(1);
    let opciones: Vec<OpcionEncuesta> = p
        .options
        .iter()
        .map(|o| OpcionEncuesta {
            texto: crate::texto::una_linea(&o.text).into(),
            votos: o.votes.map(|v| v.to_string()).unwrap_or_default().into(),
            parte: o.votes.unwrap_or(0) as f32 / total as f32,
            elegida: o.chosen,
            correcta: o.correct,
        })
        .collect();
    Encuesta {
        pregunta: crate::texto::para_mostrar(&p.question).into(),
        detalle: detalle(p).into(),
        opciones: ModelRc::new(VecModel::from(opciones)),
        multiple: p.multiple,
        votable: p.can_vote,
        cerrada: p.closed,
    }
}

fn detalle(p: &Poll) -> String {
    // TODO(i18n): con Fluent (§9).
    let tipo = match (p.closed, p.multiple) {
        (true, _) => "Encuesta cerrada",
        (false, true) => "Encuesta · puedes elegir varias",
        (false, false) => "Encuesta · elige una",
    };
    match p.voters {
        0 => format!("{tipo} · sin votos"),
        1 => format!("{tipo} · 1 persona ha votado"),
        n => format!("{tipo} · {} personas han votado", crate::canales::compacto(n)),
    }
}

pub fn contacto(nombre: &str, empresa: Option<&str>, telefonos: &[String], correos: &[String]) -> Contacto {
    let datos: Vec<SharedString> = telefonos.iter().chain(correos).map(|d| crate::texto::una_linea(d).into()).collect();
    let nombre = crate::texto::una_linea(nombre);
    Contacto {
        iniciales: crate::conversacion::iniciales(&nombre).into(),
        empresa: empresa.map(crate::texto::una_linea).filter(|e| *e != nombre).unwrap_or_default().into(),
        nombre: nombre.into(),
        datos: ModelRc::new(VecModel::from(datos)),
    }
}

#[cfg(test)]
mod tests {
    use slint::Model;
    use zumby_core::protocolo::PollOption;

    use super::*;

    #[test]
    fn partes_y_detalle() {
        let o = |votes| PollOption { text: "a".into(), votes, ..Default::default() };
        let mut p = Poll { options: vec![o(Some(3)), o(Some(1))], voters: 4, multiple: true, ..Default::default() };
        let e = de(&p);
        assert_eq!(e.opciones.iter().map(|o| o.parte).collect::<Vec<_>>(), [0.75, 0.25]);
        assert_eq!(e.detalle, "Encuesta · puedes elegir varias · 4 personas han votado");
        // Sin saber los votos, ni barras ni números.
        p.options = vec![o(None)];
        let e = de(&p);
        assert_eq!((e.opciones.row_data(0).unwrap().votos.as_str(), e.opciones.row_data(0).unwrap().parte), ("", 0.0));
    }
}
