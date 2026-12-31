//! `t!("Hola, {nombre}")`: como `format!`, pero con el texto traducido (ver `zumby-i18n`).
//!
//! Es una macro de procedimiento para poder usar las variables por su nombre dentro del texto, que
//! con `macro_rules` no se puede.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, TokenStream, TokenTree};

/// Sin huecos, `&'static str`; con huecos, `String`. Los huecos son `{}` (en orden) y `{nombre}`
/// (la variable, o `nombre = expresión` detrás). No admite formatos (`{:.1}`).
#[proc_macro]
pub fn t(entrada: TokenStream) -> TokenStream {
    match generar(entrada) {
        Ok(t) => t,
        Err(e) => format!("compile_error!({e:?})").parse().unwrap(),
    }
}

fn generar(entrada: TokenStream) -> Result<TokenStream, String> {
    let mut partes = partir(entrada).into_iter();
    let texto = partes.next().unwrap_or_default();
    let [TokenTree::Literal(literal)] = texto.as_slice() else {
        return Err("t! necesita un texto entre comillas".into());
    };
    let huecos = huecos(&literal.to_string())?;

    let mut sueltos = Vec::new();
    let mut nombrados: Vec<(String, TokenStream)> = Vec::new();
    for parte in partes.filter(|p| !p.is_empty()) {
        match parte.as_slice() {
            [TokenTree::Ident(nombre), TokenTree::Punct(igual), valor @ ..]
                if igual.as_char() == '=' && igual.spacing() == Spacing::Alone && !valor.is_empty() =>
            {
                nombrados.push((nombre.to_string(), valor.iter().cloned().collect()));
            }
            _ => sueltos.push(parte.into_iter().collect::<TokenStream>()),
        }
    }
    if huecos.iter().filter(|h| h.is_empty()).count() != sueltos.len() {
        return Err(format!(
            "{} huecos {{}} y {} valores",
            huecos.iter().filter(|h| h.is_empty()).count(),
            sueltos.len()
        ));
    }
    if let Some((n, _)) = nombrados.iter().find(|(n, _)| !huecos.contains(n)) {
        return Err(format!("{n} no sale en el texto"));
    }
    if huecos.is_empty() {
        return Ok(llamada("t", [TokenTree::Literal(literal.clone())].into_iter().collect()));
    }

    // &[("nombre", &(valor)), …]
    let mut lista = TokenStream::new();
    let mut sueltos = sueltos.into_iter();
    for hueco in huecos {
        let valor = if hueco.is_empty() {
            sueltos.next().expect("contados arriba")
        } else if let Some((_, v)) = nombrados.iter().find(|(n, _)| *n == hueco) {
            v.clone()
        } else {
            TokenTree::Ident(Ident::new(&hueco, literal.span())).into()
        };
        let mut par = TokenStream::new();
        par.extend([
            TokenTree::Literal(Literal::string(&hueco)),
            signo(','),
            signo('&'),
            TokenTree::Group(Group::new(Delimiter::Parenthesis, valor)),
        ]);
        par.extend("as &dyn ::std::fmt::Display".parse::<TokenStream>().unwrap());
        lista.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, par)), signo(',')]);
    }
    let mut argumentos = TokenStream::new();
    argumentos.extend([
        TokenTree::Literal(literal.clone()),
        signo(','),
        signo('&'),
        TokenTree::Group(Group::new(Delimiter::Bracket, lista)),
    ]);
    Ok(llamada("con", argumentos))
}

fn signo(c: char) -> TokenTree {
    TokenTree::Punct(Punct::new(c, Spacing::Alone))
}

/// `::zumby_i18n::funcion(argumentos)`
fn llamada(funcion: &str, argumentos: TokenStream) -> TokenStream {
    let mut t: TokenStream = format!("::zumby_i18n::{funcion}").parse().unwrap();
    t.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, argumentos))]);
    t
}

/// Los argumentos, separados por comas (las de dentro de un grupo no cuentan; las de los
/// genéricos sí: mejor una variable).
fn partir(entrada: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut partes = vec![Vec::new()];
    for t in entrada {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' => partes.push(Vec::new()),
            _ => partes.last_mut().expect("siempre hay una").push(t),
        }
    }
    partes
}

/// Los nombres de los huecos del texto (vacío, `{}`). `{{` y `}}` son llaves de verdad.
fn huecos(literal: &str) -> Result<Vec<String>, String> {
    let mut huecos = Vec::new();
    let mut c = literal.chars().peekable();
    while let Some(x) = c.next() {
        if x == '\\' {
            // `\u{1F4F3}` no es un hueco.
            if c.next() == Some('u') {
                for y in c.by_ref() {
                    if y == '}' {
                        break;
                    }
                }
            }
        } else if x == '{' && c.peek() == Some(&'{') {
            c.next();
        } else if x == '{' {
            let nombre: String = c.by_ref().take_while(|y| *y != '}').collect();
            if !nombre.chars().all(|y| y.is_alphanumeric() || y == '_') {
                return Err(format!("t! no admite formatos: {{{nombre}}}"));
            }
            huecos.push(nombre);
        }
    }
    Ok(huecos)
}
