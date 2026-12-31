//! Hacer una encuesta y enviar un contacto (CLAUDE.md §13, fase 8), desde el menú de «Adjuntar».

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use slint::{Model, ModelRc, SharedString, VecModel};
use zumby_core::protocolo::{ContactCard, PollAnonymity, PollLimits, SendContactParams, SendPollParams};

use crate::conversacion::Conversacion;
use crate::{App, FilaAgenda, lista};
use zumby_i18n::t;

/// Contactos que se enseñan a la vez: para el resto está el buscador.
const MAXIMO: usize = 200;

#[derive(Default)]
pub struct Formularios {
    /// Lo que admite el servicio en este chat (`None`: nada).
    limites: RefCell<Option<PollLimits>>,
    opciones: RefCell<Rc<VecModel<SharedString>>>,
    agenda: RefCell<Vec<ContactCard>>,
    busqueda: RefCell<String>,
}

impl Conversacion {
    pub fn conectar_formularios(self: &Rc<Self>, app: &Rc<App>) {
        let (c, a) = (Rc::downgrade(self), Rc::downgrade(app));
        let con = Rc::new(move |f: &dyn Fn(&Rc<Conversacion>, &Rc<App>)| {
            if let (Some(c), Some(app)) = (c.upgrade(), a.upgrade()) {
                f(&c, &app);
            }
        });
        let v = &self.ventana;
        v.on_nueva_encuesta({
            let con = con.clone();
            move || con(&|c, _| c.empezar_encuesta())
        });
        v.on_opcion_encuesta({
            let con = con.clone();
            move |i, texto| con(&|c, _| c.opcion_encuesta(i as usize, &texto))
        });
        v.on_enviar_encuesta({
            let con = con.clone();
            move || con(&|c, app| c.enviar_encuesta(app))
        });
        v.on_nuevo_contacto({
            let con = con.clone();
            move || con(&|c, app| c.empezar_contacto(app))
        });
        v.on_buscar_agenda({
            let con = con.clone();
            move |texto| {
                con(&|c, _| {
                    c.formularios.busqueda.replace(texto.to_string());
                    c.pintar_agenda();
                })
            }
        });
        v.on_elegir_agenda({
            let con = con.clone();
            move |i| con(&|c, _| c.elegir_de_la_agenda(i as usize))
        });
        v.on_enviar_contacto({
            let con = con.clone();
            move || con(&|c, app| c.enviar_contacto(app))
        });
        v.on_cerrar_formulario(move || con(&|c, _| c.cerrar_formulario()));
    }

    pub fn limites_de_encuesta(&self, limites: Option<PollLimits>) {
        self.ventana.set_con_encuestas(limites.is_some());
        self.formularios.limites.replace(limites);
    }

    pub fn cerrar_formulario(&self) {
        let v = &self.ventana;
        v.set_formulario(SharedString::new());
        v.set_error_formulario(SharedString::new());
        v.set_enviando_formulario(false);
        v.set_agenda(ModelRc::default());
        self.formularios.agenda.borrow_mut().clear();
    }

    fn abrir_formulario(&self, cual: &str) {
        self.cerrar_formulario();
        if !self.solo_lectura() {
            self.ventana.set_formulario(cual.into());
        }
    }

    pub fn empezar_encuesta(&self) {
        let Some(limites) = self.formularios.limites.borrow().clone() else { return };
        let v = &self.ventana;
        let opciones: Rc<VecModel<SharedString>> = Rc::new(VecModel::from(vec![SharedString::new(); 2]));
        v.set_opciones_encuesta(ModelRc::from(opciones.clone()));
        self.formularios.opciones.replace(opciones);
        v.set_pregunta_encuesta(SharedString::new());
        v.set_encuesta_multiple(false);
        v.set_encuesta_anonima(limites.anonymity != PollAnonymity::Never);
        v.set_anonimato_elegible(limites.anonymity == PollAnonymity::Optional);
        self.abrir_formulario("encuesta");
    }

    /// Al escribir en la última opción sale otra vacía debajo.
    pub fn opcion_encuesta(&self, i: usize, texto: &str) {
        let opciones = self.formularios.opciones.borrow().clone();
        if i >= opciones.row_count() {
            return;
        }
        opciones.set_row_data(i, texto.into());
        let maximo = self.formularios.limites.borrow().as_ref().map_or(0, |l| l.options as usize);
        if i + 1 == opciones.row_count() && !texto.is_empty() && opciones.row_count() < maximo {
            opciones.push(SharedString::new());
        }
    }

    pub fn enviar_encuesta(&self, app: &App) {
        let Some(limites) = self.formularios.limites.borrow().clone() else { return };
        let v = &self.ventana;
        if v.get_enviando_formulario() {
            return;
        }
        let opciones = self.formularios.opciones.borrow().iter().map(|o| o.to_string()).collect::<Vec<_>>();
        match revisar_encuesta(&v.get_pregunta_encuesta(), &opciones, &limites) {
            Err(e) => v.set_error_formulario(e.into()),
            Ok((question, options)) => {
                self.enviando();
                app.nucleo.enviar_encuesta(
                    &self.cuenta,
                    SendPollParams {
                        chat_id: self.chat.clone(),
                        question,
                        options,
                        multiple: v.get_encuesta_multiple(),
                        anonymous: v.get_encuesta_anonima(),
                        reply_to: self.a_quien_responde(),
                    },
                );
            }
        }
    }

    pub fn empezar_contacto(&self, app: &App) {
        let v = &self.ventana;
        v.set_contacto_nombre(SharedString::new());
        v.set_contacto_telefono(SharedString::new());
        v.set_contacto_correo(SharedString::new());
        v.set_contacto_empresa(SharedString::new());
        self.formularios.busqueda.borrow_mut().clear();
        self.abrir_formulario("contacto");
        app.nucleo.agenda(&self.cuenta);
    }

    /// Han llegado los contactos de la cuenta. Sin ellos se escriben los datos a mano.
    pub fn agenda_recibida(&self, contactos: &Result<Vec<ContactCard>, String>) {
        if self.ventana.get_formulario() != "contacto" {
            return;
        }
        match contactos {
            Ok(c) => {
                // Sin teléfono no hay nada que mandar.
                let mut c: Vec<_> = c.iter().filter(|c| !c.phones.is_empty()).cloned().collect();
                c.sort_by_cached_key(|c| lista::normalizar(&c.name));
                self.formularios.agenda.replace(c);
                self.pintar_agenda();
            }
            Err(e) => eprintln!("[zumby] {}: no se pueden ver los contactos: {e}", self.cuenta),
        }
    }

    fn pintar_agenda(&self) {
        let agenda = self.formularios.agenda.borrow();
        self.ventana.set_hay_agenda(!agenda.is_empty());
        let busca = lista::normalizar(self.formularios.busqueda.borrow().trim());
        let filas: Vec<FilaAgenda> = (0..)
            .zip(agenda.iter())
            .filter(|(_, c)| lista::normalizar(&c.name).contains(&busca) || c.phones.iter().any(|t| t.contains(&busca)))
            .take(MAXIMO)
            .map(|(indice, c)| FilaAgenda {
                indice,
                nombre: crate::texto::una_linea(&c.name).into(),
                telefono: c.phones.first().map(String::as_str).unwrap_or_default().into(),
            })
            .collect();
        self.ventana.set_agenda(ModelRc::new(VecModel::from(filas)));
    }

    pub fn elegir_de_la_agenda(&self, i: usize) {
        let agenda = self.formularios.agenda.borrow();
        let Some(c) = agenda.get(i) else { return };
        let primero = |v: &[String]| SharedString::from(v.first().map(String::as_str).unwrap_or_default());
        let v = &self.ventana;
        v.set_contacto_nombre(c.name.as_str().into());
        v.set_contacto_telefono(primero(&c.phones));
        v.set_contacto_correo(primero(&c.emails));
        v.set_contacto_empresa(c.organization.as_deref().unwrap_or_default().into());
        v.set_error_formulario(SharedString::new());
    }

    pub fn enviar_contacto(&self, app: &App) {
        let v = &self.ventana;
        if v.get_enviando_formulario() {
            return;
        }
        let datos =
            [v.get_contacto_nombre(), v.get_contacto_telefono(), v.get_contacto_correo(), v.get_contacto_empresa()];
        match revisar_contacto(&datos.each_ref().map(SharedString::as_str)) {
            Err(e) => v.set_error_formulario(e.into()),
            Ok(contact) => {
                self.enviando();
                let p = SendContactParams { chat_id: self.chat.clone(), contact, reply_to: self.a_quien_responde() };
                app.nucleo.enviar_contacto(&self.cuenta, p);
            }
        }
    }

    fn enviando(&self) {
        self.ventana.set_error_formulario(SharedString::new());
        self.ventana.set_enviando_formulario(true);
    }

    /// `--accion formulario:QUE`. Espera a que lleguen lo que admite el chat y los contactos.
    pub fn probar_formulario(self: &Rc<Self>, app: &Rc<App>, que: &str) {
        let (c, a, que) = (Rc::downgrade(self), Rc::downgrade(app), que.to_string());
        slint::Timer::single_shot(Duration::from_millis(700), move || {
            let (Some(c), Some(app)) = (c.upgrade(), a.upgrade()) else { return };
            if que.starts_with("encuesta") {
                c.empezar_encuesta();
                c.ventana.set_pregunta_encuesta("¿Qué pedimos para cenar?".into());
                for (i, o) in ["Pizza", "Sushi", "Tacos"].iter().enumerate() {
                    c.opcion_encuesta(i, o);
                }
            } else {
                c.empezar_contacto(&app);
            }
            slint::Timer::single_shot(Duration::from_millis(500), move || match que.as_str() {
                "encuesta-ya" => c.enviar_encuesta(&app),
                "contacto" | "contacto-ya" => {
                    c.elegir_de_la_agenda(1);
                    if que == "contacto-ya" {
                        c.enviar_contacto(&app);
                    }
                }
                _ => {}
            });
        });
    }

    /// Si ha fallado, el formulario se queda como estaba para volver a intentarlo.
    pub fn tarjeta_enviada(&self, error: Option<&str>) {
        match error {
            None => {
                self.tomar_respuesta();
                self.cerrar_formulario();
                self.ventana.invoke_enfocar_entrada();
            }
            Some(e) => {
                self.ventana.set_enviando_formulario(false);
                self.ventana.set_error_formulario(t!("No se pudo enviar: {e}").into());
            }
        }
    }
}

/// La pregunta y las opciones ya limpias, o qué les pasa.
fn revisar_encuesta(pregunta: &str, opciones: &[String], l: &PollLimits) -> Result<(String, Vec<String>), String> {
    let pregunta = pregunta.trim().to_string();
    if pregunta.is_empty() {
        return Err(t!("Falta la pregunta.").into());
    }
    let largo = |t: &str| t.chars().count();
    let sobran = |t: &str, maximo: u32| largo(t).saturating_sub(maximo as usize);
    if sobran(&pregunta, l.question_length) > 0 {
        let (sobran, maximo) = (sobran(&pregunta, l.question_length), l.question_length);
        return Err(t!("A la pregunta le sobran {sobran} letras (como mucho, {maximo})."));
    }
    let opciones: Vec<String> = opciones.iter().map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
    if opciones.len() < 2 {
        return Err(t!("Escribe al menos dos opciones.").into());
    }
    if let Some(o) = opciones.iter().find(|o| sobran(o, l.option_length) > 0) {
        let trozo: String = o.chars().take(20).collect();
        return Err(t!("La opción «{trozo}…» es demasiado larga (como mucho, {} letras).", l.option_length));
    }
    let mut vistas = HashSet::new();
    if let Some(o) = opciones.iter().find(|o| !vistas.insert(o.as_str())) {
        return Err(t!("La opción «{o}» está repetida."));
    }
    Ok((pregunta, opciones))
}

fn revisar_contacto([nombre, telefono, correo, empresa]: &[&str; 4]) -> Result<ContactCard, String> {
    let nombre = nombre.trim();
    if nombre.is_empty() {
        return Err(t!("Falta el nombre.").into());
    }
    let telefono = telefono.trim();
    let cifras = telefono.chars().filter(char::is_ascii_digit).count();
    let raro = telefono.chars().any(|c| !c.is_ascii_digit() && !" +-().".contains(c));
    if !telefono.starts_with('+') || raro || !(7..=15).contains(&cifras) {
        return Err(t!("Escribe el teléfono con el prefijo del país: +34 600 000 000.").into());
    }
    let correo = correo.trim();
    if !correo.is_empty() && (!correo.contains('@') || correo.contains(char::is_whitespace)) {
        return Err(t!("El correo no parece válido.").into());
    }
    Ok(ContactCard {
        id: None,
        name: nombre.into(),
        organization: Some(empresa.trim().to_string()).filter(|e| !e.is_empty()),
        phones: vec![telefono.into()],
        emails: Some(correo.to_string()).filter(|c| !c.is_empty()).into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisa_la_encuesta() {
        let l = PollLimits { options: 10, question_length: 10, option_length: 5, ..Default::default() };
        let r = |p: &str, o: &[&str]| revisar_encuesta(p, &o.iter().map(|o| o.to_string()).collect::<Vec<_>>(), &l);
        assert_eq!(r(" ¿Qué? ", &["a ", "", "b"]).unwrap(), ("¿Qué?".into(), vec!["a".into(), "b".into()]));
        assert!(r("", &["a", "b"]).unwrap_err().contains("pregunta"));
        assert!(r("¿Qué día es hoy?", &["a", "b"]).unwrap_err().contains("sobran 6"));
        assert!(r("¿Qué?", &["a", " "]).unwrap_err().contains("dos opciones"));
        assert!(r("¿Qué?", &["a", "seis__"]).unwrap_err().contains("larga"));
        assert!(r("¿Qué?", &["a", "b", "a"]).unwrap_err().contains("repetida"));
    }

    #[test]
    fn revisa_el_contacto() {
        let c = revisar_contacto(&[" Ana ", "+34 600-000-000", "", " "]).unwrap();
        assert_eq!((c.name.as_str(), c.organization, c.emails.len()), ("Ana", None, 0));
        assert!(revisar_contacto(&["", "+34600000000", "", ""]).is_err());
        assert!(revisar_contacto(&["Ana", "600000000", "", ""]).is_err());
        assert!(revisar_contacto(&["Ana", "+34 llámame", "", ""]).is_err());
        assert!(revisar_contacto(&["Ana", "+34600000000", "ana", ""]).is_err());
    }
}
