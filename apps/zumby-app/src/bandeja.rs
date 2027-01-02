//! El icono de la barra de menús (`ui/bandeja.slint`), de momento en macOS.
//!
//! Con él puesto, cerrar la lista de chats (o la ventana del modo lite) no cierra Zumby: sigue
//! recibiendo mensajes, y la lista vuelve desde el icono, el Dock o abriendo Zumby otra vez. Sin él,
//! cerrarla cierra la app, como siempre.

use std::rc::Rc;

use resvg::{tiny_skia, usvg};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use zumby_core::protocolo::ChatSummary;

use crate::{App, ChatBandeja, IconoBandeja, lista, texto};

/// Chats con mensajes sin leer que salen en el menú.
const CHATS: usize = 5;
/// Letras de cada uno: el menú del sistema es tan ancho como su línea más larga.
const LETRAS: usize = 40;

/// Los dos bocadillos del logo, de un color y con un hueco entre ellos. La barra de menús los
/// pone a 18 puntos de alto.
fn dibujo(color: &str) -> Image {
    const LADO: u32 = 54;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="1.5 1.5 21 21">
<mask id="m"><rect width="24" height="24" fill="#fff"/><path id="b" fill="#000" stroke="#000" stroke-width="2.4" stroke-linejoin="round" d="M21 14a5 5 0 0 0-5-5h-1a5 5 0 0 0 0 10h2l3 2.5v-3.6A5 5 0 0 0 21 14z"/></mask>
<path mask="url(#m)" fill="{color}" d="M3 9a6 6 0 0 1 6-6h2a6 6 0 0 1 0 12H8l-4 3v-4.5A6 6 0 0 1 3 9z"/>
<path fill="{color}" d="M21 14a5 5 0 0 0-5-5h-1a5 5 0 0 0 0 10h2l3 2.5v-3.6A5 5 0 0 0 21 14z"/>
</svg>"##
    );
    let Ok(arbol) = usvg::Tree::from_str(&svg, &usvg::Options::default()) else { return Image::default() };
    let mut pixeles = SharedPixelBuffer::<Rgba8Pixel>::new(LADO, LADO);
    let Some(mut lienzo) = tiny_skia::PixmapMut::from_bytes(pixeles.make_mut_bytes(), LADO, LADO) else {
        return Image::default();
    };
    let escala = LADO as f32 / arbol.size().width();
    resvg::render(&arbol, tiny_skia::Transform::from_scale(escala, escala), &mut lienzo);
    Image::from_rgba8_premultiplied(pixeles)
}

/// Lo que sale en el menú: los chats sin leer que cuentan para el número, del más reciente al más
/// antiguo.
fn sin_leer(chats: &[(String, ChatSummary)], modo: &str) -> Vec<ChatBandeja> {
    // Con el número quitado, los de siempre.
    let modo = if modo == "no" { "grupos_pequenos" } else { modo };
    let mut v: Vec<_> = chats.iter().filter(|(_, c)| c.unread > 0 && lista::cuenta_para(c, modo)).collect();
    v.sort_by_key(|(_, c)| std::cmp::Reverse(c.last_activity));
    v.iter()
        .take(CHATS)
        .map(|(cuenta, c)| {
            let titulo = texto::titulo(&c.title);
            let mut corto: String = titulo.chars().take(LETRAS).collect();
            if corto.len() < titulo.len() {
                corto.push('…');
            }
            ChatBandeja {
                cuenta: cuenta.into(),
                chat: c.id.as_str().into(),
                titulo: format!("{corto} ({})", c.unread).into(),
            }
        })
        .collect()
}

/// Lo pone o lo quita, según Ajustes.
pub fn poner(app: &Rc<App>) {
    let si = cfg!(target_os = "macos") && app.prefs().icono_barra;
    if si == app.bandeja.borrow().is_some() {
        return;
    }
    if !si {
        app.bandeja.borrow_mut().take();
        // Nada a lo que volver si la lista ya estaba cerrada.
        return app.traer_lista();
    }
    let b = match IconoBandeja::new() {
        Ok(b) => b,
        Err(e) => return eprintln!("[zumby] no se pudo poner el icono de la barra de menús: {e}"),
    };
    b.set_blanco(dibujo("#fff"));
    b.set_negro(dibujo("#000"));
    let con = |f: fn(&Rc<App>)| {
        let debil = Rc::downgrade(app);
        move || {
            if let Some(app) = debil.upgrade() {
                f(&app);
            }
        }
    };
    b.on_abrir(con(App::traer_lista));
    b.on_ajustes(con(|app| app.abrir_ajustes(None)));
    b.on_salir(|| {
        let _ = slint::quit_event_loop();
    });
    b.on_abrir_chat({
        let debil = Rc::downgrade(app);
        move |cuenta, chat| {
            if let Some(app) = debil.upgrade() {
                app.abrir_desde_aviso(&cuenta, &chat);
            }
        }
    });
    b.on_poner_estado({
        let debil = Rc::downgrade(app);
        move |estado| {
            if let Some(app) = debil.upgrade() {
                app.poner_estado(&estado);
            }
        }
    });
    let _ = b.show();
    *app.bandeja.borrow_mut() = Some(b);
    if let Ok(chats) = app.nucleo.chats() {
        pintar(app, &chats);
    }
}

/// El número, los chats sin leer y tu estado. Solo se toca lo que cambia: con cada cambio, el
/// sistema vuelve a hacer el menú.
pub fn pintar(app: &App, chats: &[(String, ChatSummary)]) {
    let b = app.bandeja.borrow();
    let Some(b) = b.as_ref() else { return };
    let p = app.prefs();
    let numero = match lista::sin_leer(chats, &p.contador) {
        0 => String::new(),
        n @ 1..=999 => n.to_string(),
        _ => "999+".into(),
    };
    if b.get_numero() != numero.as_str() {
        b.set_numero(numero.into());
    }
    if b.get_estado() != p.estado.as_str() {
        b.set_estado(p.estado.as_str().into());
    }
    let nuevos = sin_leer(chats, &p.contador);
    use slint::Model;
    if !b.get_chats().iter().eq(nuevos.iter().cloned()) {
        b.set_chats(ModelRc::new(VecModel::from(nuevos)));
    }
}

/// Enseña la ventana, aunque estuviera cerrada o minimizada, y la pone delante.
pub fn traer<C: ComponentHandle + 'static>(c: &C) {
    c.window().set_minimized(false);
    let _ = crate::mostrar(c);
    c.window().with_winit_window(|w| w.focus_window());
}

/// Para probar sin ratón: `--accion bandeja:cerrar,abrir,estado=ausente,chat,ajustes,quitar,poner,cmd-q,salir`, uno
/// cada 2 s.
pub fn probar(app: &Rc<App>, que: &str) {
    for (i, que) in que.split(',').enumerate() {
        let (app, que) = (app.clone(), que.to_string());
        slint::Timer::single_shot(std::time::Duration::from_secs(3 + 2 * i as u64), move || {
            use slint::Model;
            let b = app.bandeja.borrow().as_ref().map(|b| b.as_weak()).and_then(|b| b.upgrade());
            match (que.as_str(), b) {
                ("cerrar", _) => app.cerrar_lista(),
                ("quitar", _) => app.marcar_ajuste("icono_barra", false),
                ("poner", _) => app.marcar_ajuste("icono_barra", true),
                // Como con ⌘Q.
                #[cfg(target_os = "macos")]
                ("cmd-q", _) => crate::sistema::terminar(),
                ("abrir", Some(b)) => b.invoke_abrir(),
                ("ajustes", Some(b)) => b.invoke_ajustes(),
                ("salir", Some(b)) => b.invoke_salir(),
                ("chat", Some(b)) => {
                    if let Some(c) = b.get_chats().row_data(0) {
                        b.invoke_abrir_chat(c.cuenta, c.chat);
                    }
                }
                (q, Some(b)) if q.starts_with("estado=") => b.invoke_poner_estado(q["estado=".len()..].into()),
                _ => {}
            }
            let b = app.bandeja.borrow();
            eprintln!(
                "[zumby] bandeja:{que}: lista a la vista {}, montadas {}, icono {}, número «{}», {} chats, estado {}",
                app.lista_a_la_vista(),
                app.conversaciones.borrow().len(),
                b.is_some(),
                b.as_ref().map(|b| b.get_numero()).unwrap_or_default(),
                b.as_ref().map_or(0, |b| b.get_chats().row_count()),
                b.as_ref().map(|b| b.get_estado()).unwrap_or_default(),
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use zumby_core::protocolo::ChatKind;

    use super::*;

    #[test]
    fn el_menu_lleva_los_ultimos_sin_leer() {
        let chat = |id: &str, tipo, sin_leer, cuando| {
            let mut c = ChatSummary::new(id, format!("Chat {id}"), tipo);
            (c.unread, c.last_activity) = (sin_leer, Some(cuando));
            ("p-1".to_string(), c)
        };
        let mut chats: Vec<_> = (0..7).map(|i| chat(&i.to_string(), ChatKind::Direct, i, i64::from(i))).collect();
        chats.push(chat("canal", ChatKind::Channel, 9, 100));
        let mut silenciado = chat("callado", ChatKind::Direct, 9, 100);
        silenciado.1.muted = true;
        chats.push(silenciado);
        let ids = |modo| sin_leer(&chats, modo).iter().map(|c| c.chat.to_string()).collect::<Vec<_>>();
        assert_eq!(ids("grupos_pequenos"), ["6", "5", "4", "3", "2"]);
        // Sin número también salen, y con «todos», los canales.
        assert_eq!(ids("no"), ids("grupos_pequenos"));
        assert_eq!(ids("todos")[0], "canal");
        assert_eq!(sin_leer(&chats, "no")[0].titulo, "Chat 6 (6)");

        let largo = vec![("p-1".to_string(), {
            let mut c = ChatSummary::new("1", "ñ".repeat(100), ChatKind::Direct);
            c.unread = 1;
            c
        })];
        assert_eq!(sin_leer(&largo, "todos")[0].titulo.chars().count(), LETRAS + "… (1)".chars().count());
    }

    #[test]
    fn el_dibujo_tiene_los_dos_bocadillos_separados() {
        let i = dibujo("#000").to_rgba8().unwrap();
        let alfa = |x: f32, y: f32| {
            let p = |v: f32| ((v - 1.5) / 21.0 * 54.0) as usize;
            i.as_slice()[p(y) * i.width() as usize + p(x)].a
        };
        assert_eq!((alfa(8.0, 8.0), alfa(16.0, 14.0)), (255, 255));
        // El hueco entre los dos, y fuera.
        assert_eq!((alfa(9.8, 12.0), alfa(22.0, 2.0)), (0, 0));
    }
}
