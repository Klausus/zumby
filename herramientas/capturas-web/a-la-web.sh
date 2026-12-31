#!/bin/sh
# Las capturas de capturar.sh → web/capturas, y la imagen para compartir la web.
# Uso: a-la-web.sh CARPETA (la que se le dio a capturar.sh). Necesita cwebp y Google Chrome.
set -eu
ORIGEN=$(cd "$1" && pwd)
AQUI=$(cd "$(dirname "$0")" && pwd)
WEB="$AQUI/../../web"

# FICHERO NOMBRE ANCHO
pasar() { cwebp -quiet -q 88 -alpha_q 100 -resize "$3" 0 "$ORIGEN/$b/$1.png" -o "$WEB/capturas/$b-$2.webp"; }
for b in mac zumby; do
    pasar iconos/lista iconos 760
    pasar fotos/lista fotos 760
    pasar iconos/tg-1-lucia lucia 1320
    pasar iconos/tg-1-piso grupo 1320
    pasar iconos/sg-1-papa papa 1320
    pasar moderno/moderno moderno 2000
    pasar estados/estados estados 1500
done

PERFIL=$(mktemp -d)
"${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}" --headless=new --user-data-dir="$PERFIL" \
    --allow-file-access-from-files --hide-scrollbars --window-size=1200,630 --virtual-time-budget=3000 \
    --screenshot="$WEB/compartir.png" "file://$AQUI/compartir.html" 2>/dev/null
rm -rf "$PERFIL"
ls -l "$WEB/capturas" "$WEB/compartir.png"
