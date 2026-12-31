#!/bin/sh
# Baja a datos-dev/descargas lo que usa la app y no va en el repositorio: la fuente de emojis Noto
# (OFL-1.1) y los diccionarios del corrector (LibreOffice). Solo lo que falte, comprobando su suma.
# Sin ellos la app funciona, pero con los emojis del sistema y sin corrector.
set -eu

NOTO=https://raw.githubusercontent.com/googlefonts/noto-emoji/3f09871afd5de7289104b2feb6192f5c196af32a/2D/fonts
DICCIONARIOS=https://raw.githubusercontent.com/LibreOffice/dictionaries/79195b017e6d70151337856c59e7d13d311d6630
DESTINO="$(cd "$(dirname "$0")/.." && pwd)/datos-dev/descargas"
mkdir -p "$DESTINO"
cd "$DESTINO"

# DIRECCIÓN SUMA
bajar() {
    fichero=${1##*/}
    [ -e "$fichero" ] && return
    echo "Bajando $fichero"
    curl -fsSL "$1" -o "$fichero.parte"
    if ! echo "$2  $fichero.parte" | shasum -a 256 -c - >/dev/null; then
        rm "$fichero.parte"
        echo "$fichero no es el esperado" >&2
        exit 1
    fi
    mv "$fichero.parte" "$fichero"
}

bajar "$NOTO/NotoColorEmoji.ttf" 15671215ab769fdc7162a045d56fd7d7e477c51b04e6b3c761d914d8fdd6cc44
bajar "$DICCIONARIOS/es/es_ES.aff" e73a9bf8e1383f4986a5dc9e2fbed49371c0c61f511c626d15586bd433c1cad9
bajar "$DICCIONARIOS/es/es_ES.dic" 6975dddec3d5d2c676069537bc67b4b5f786c65c5d4cf6703a82acf779ac9ec1
bajar "$DICCIONARIOS/en/en_US.aff" e746c882dd6f303c2c46e7452804b9201115a6942cfeb15f18f8edf774d2e24e
bajar "$DICCIONARIOS/en/en_US.dic" f0b1a234bd178bdd01875b2a392a9647f888b8fe879f79c52aae62c2759b3647
echo "Recursos en $DESTINO"
