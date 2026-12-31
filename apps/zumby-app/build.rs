fn main() {
    // Estilo fijo para que los widgets estándar se vean igual en los tres sistemas.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        // Los mismos catálogos que usa el código (`zumby-i18n`).
        .with_bundled_translations("../../crates/zumby-i18n/idiomas")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("la interfaz Slint no compila");
}
