#!/bin/sh
# La clave con la que se firman las actualizaciones, una sola vez. Pide una contraseña.
#
# La privada queda en ~/.config/zumby/actualizaciones.key. HAY QUE GUARDAR UNA COPIA, con su contraseña,
# en otro sitio: las Zumby instaladas solo aceptan esta clave y, si se pierde, ya no se pueden actualizar
# solas. La pública va en el repositorio y dentro de la app.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
mkdir -p "$HOME/.config/zumby"; chmod 700 "$HOME/.config/zumby"
cargo run -q -p zumby-actualizar --example firmar -- crear "$HOME/.config/zumby/actualizaciones.key" crates/zumby-actualizar/clave.pub
echo "Hecho. Guarda una copia de ~/.config/zumby/actualizaciones.key y de la contraseña."
