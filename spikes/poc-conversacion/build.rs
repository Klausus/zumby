fn main() {
    // Estilo fijo para que los widgets estándar se vean igual en los tres sistemas.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/conversacion.slint", config).expect("la interfaz Slint no compila");
}
