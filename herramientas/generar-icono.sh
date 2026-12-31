#!/bin/sh
# assets/icono/zumby.svg → assets/icono/Zumby.icns (solo en macOS; el resultado va en el repositorio).
set -eu
cd "$(dirname "$0")/.."
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
CARPETA=$(mktemp -d)/Zumby.iconset
cargo run -q -p zumby-app --example icono -- assets/icono/zumby.svg "$CARPETA"
iconutil -c icns -o assets/icono/Zumby.icns "$CARPETA"
ls -l assets/icono/Zumby.icns
