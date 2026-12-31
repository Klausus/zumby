//! `tdlib-rs` enlaza con la TDLib de LOCAL_TDLIB_PATH; aquí solo se graba su ruta (rpath) en el
//! binario para que la encuentre al ejecutarse. (Usar `tdlib_rs::build` desde aquí enlazaría el
//! propio script de compilación con TDLib, y en depuración no arranca.)
fn main() {
    println!("cargo:rerun-if-env-changed=LOCAL_TDLIB_PATH");
    println!("cargo:rerun-if-env-changed=ZUMBY_DISTRIBUIDA");
    if std::env::var_os("ZUMBY_DISTRIBUIDA").is_some() {
        // Dentro de Zumby.app (herramientas/empaquetar-macos.sh).
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        return;
    }
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|so| so == "windows");
    if let Ok(ruta) = std::env::var("LOCAL_TDLIB_PATH")
        && !windows
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{ruta}/lib");
    }
}
