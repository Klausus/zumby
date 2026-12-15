//! `zumby-app`: la interfaz nativa (Slint).
//!
//! Esqueleto: muestra la lista de contactos con el estilo del mockup y la rellena con los
//! chats del módulo de pruebas (`zumby-mod-fake`), que se arranca como proceso hijo.

use std::path::PathBuf;

use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};
use tokio::sync::mpsc;
use zumby_core::modulo::ModuloError;
use zumby_core::protocolo::{ChatSummary, methods};
use zumby_core::supervisor::{ConfigCuenta, Cuenta, EstadoCuenta, EventoCuenta, Politica};

slint::slint! {
    #[edition = "1.19"]
    import { ListView } from "std-widgets.slint";

    export struct ChatItem {
        title: string,
        preview: string,
        unread: int,
    }

    export component MainWindow inherits Window {
        title: "Zumby";
        preferred-width: 380px;
        preferred-height: 640px;
        background: #ffffff;
        default-font-family: "Segoe UI";
        default-font-size: 13px;

        in property <string> status: "Arrancando el módulo de pruebas…";
        in property <[ChatItem]> chats;

        VerticalLayout {
            // Barra de título (CLAUDE.md §5, estilo visual).
            Rectangle {
                height: 34px;
                background: @linear-gradient(180deg, #f5f9fe 0%, #d6e4f5 100%);
                HorizontalLayout {
                    padding-left: 10px;
                    spacing: 4px;
                    Text { text: "Zumby"; font-weight: 600; color: #16406f; vertical-alignment: center; }
                    Text { text: "· Chat con Zumbidos"; color: #4f5f73; vertical-alignment: center; }
                    Rectangle { }
                }
            }
            Rectangle { height: 1px; background: #b5cbe6; }

            ListView {
                vertical-stretch: 1;
                for chat in root.chats: Rectangle {
                    height: 36px;
                    HorizontalLayout {
                        padding-left: 12px;
                        padding-right: 12px;
                        spacing: 6px;
                        Text {
                            text: chat.title;
                            color: #1b2633;
                            font-weight: chat.unread > 0 ? 700 : 400;
                            vertical-alignment: center;
                        }
                        Text {
                            text: "– " + chat.preview;
                            color: #5b6b7f;
                            overflow: elide;
                            horizontal-stretch: 1;
                            vertical-alignment: center;
                        }
                        if chat.unread > 0: VerticalLayout {
                            alignment: center;
                            Rectangle {
                                width: 24px;
                                height: 16px;
                                border-radius: 8px;
                                background: #d13438;
                                Text { text: chat.unread; color: #ffffff; font-size: 10px; font-weight: 700; }
                            }
                        }
                    }
                }
            }

            Rectangle { height: 1px; background: #b5cbe6; }
            Rectangle {
                height: 26px;
                background: #eef4fb;
                Text { x: 10px; text: root.status; color: #4f5f73; font-size: 11px; vertical-alignment: center; }
            }
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let weak = ui.as_weak();

    // El core corre en su propio hilo con tokio; la interfaz se actualiza en el hilo de Slint.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("no se pudo crear el runtime de tokio");
        runtime.block_on(conectar_modulo_de_pruebas(weak));
    });

    ui.run()
}

/// Lanza la cuenta de pruebas bajo el supervisor: si el módulo se cae, se reinicia solo.
async fn conectar_modulo_de_pruebas(weak: slint::Weak<MainWindow>) {
    let (tx, mut eventos) = mpsc::unbounded_channel();
    let config = ConfigCuenta {
        id: "fake-1".into(),
        binario: ruta_modulo("zumby-mod-fake"),
        args: Vec::new(),
        carpeta_datos: std::env::temp_dir(),
    };
    let cuenta = Cuenta::lanzar(config, Politica::default(), tx);
    let poner_estado = |texto: String| {
        let _ = weak.upgrade_in_event_loop(move |ui| ui.set_status(SharedString::from(texto)));
    };

    while let Some(evento) = eventos.recv().await {
        let EventoCuenta::Estado(estado) = evento.evento else { continue };
        match estado {
            EstadoCuenta::Conectada { modulo, .. } => match pedir_chats(&cuenta).await {
                Ok(chats) => {
                    poner_estado(format!("Módulo «{modulo}» conectado · {} chats", chats.len()));
                    let filas: Vec<ChatItem> = chats
                        .into_iter()
                        .map(|c| ChatItem {
                            title: c.title.into(),
                            preview: c.last_message.unwrap_or_default().into(),
                            unread: c.unread as i32,
                        })
                        .collect();
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.set_chats(ModelRc::new(VecModel::from(filas))));
                }
                Err(e) => poner_estado(format!("Error al pedir los chats: {e}")),
            },
            EstadoCuenta::Arrancando => poner_estado("Conectando con el módulo de pruebas…".into()),
            EstadoCuenta::Reiniciando { intento, espera } => {
                poner_estado(format!("El módulo se ha caído; reintento {intento} en {} s", espera.as_secs()))
            }
            EstadoCuenta::Pausada { motivo } => poner_estado(format!("Cuenta pausada: {motivo}")),
            EstadoCuenta::Parada => break,
        }
    }
}

async fn pedir_chats(cuenta: &Cuenta) -> Result<Vec<ChatSummary>, ModuloError> {
    Ok(serde_json::from_value(cuenta.llamar(methods::LIST_CHATS, Value::Null).await?)?)
}

/// Los binarios de los módulos se instalan junto al de la app.
fn ruta_modulo(nombre: &str) -> PathBuf {
    let carpeta = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or_default();
    carpeta.join(format!("{nombre}{}", std::env::consts::EXE_SUFFIX))
}
