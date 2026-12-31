#!/bin/sh
# Las capturas de la web, con gente inventada (`modulo.py`) y dibujos propios (`dibujos.py`): los tres
# diseños (clásico con iconos, clásico con fotos y moderno), con los botones de ventana de Zumby y con
# los de macOS. No toca ninguna cuenta ni los datos de desarrollo.
#   herramientas/capturas-web/capturar.sh DESTINO [target/debug|target/release]
set -eu
AQUI=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$AQUI/../.." && pwd)
mkdir -p "$1"
DESTINO=$(cd "$1" && pwd)
BINARIOS="$REPO/${2:-target/debug}"
T=$(mktemp -d)
mkdir -p "$T/bin" "$T/dibujos"
python3 "$AQUI/dibujos.py" "$T/dibujos"
cp "$BINARIOS/zumby-app" "$T/bin/"
for m in telegram signal; do
    cp "$AQUI/modulo.py" "$T/bin/zumby-mod-$m"
    chmod +x "$T/bin/zumby-mod-$m"
done
export ZUMBY_DEMO_DIBUJOS="$T/dibujos"

# NOMBRE BOTONES opciones de la app…
tomar() {
    nombre=$1 botones=$2
    shift 2
    datos="$T/datos-$nombre-$botones"
    mkdir -p "$datos"
    echo '[{"id":"tg-1","servicio":"telegram"},{"id":"sg-1","servicio":"signal"}]' >"$datos/cuentas.json"
    echo '{"mensaje_personal":"Por fin todo en una ventanita","favoritos":["tg-1/lucia","sg-1/papa"],"idioma":"es","avisos":"ninguno","sonido_zumbido":"ninguno","contador":"no"}' >"$datos/preferencias.json"
    "$T/bin/zumby-app" --datos "$datos" --render cpu --botones "$botones" --capturas "$DESTINO/$botones/$nombre" "$@" \
        >"$DESTINO/$botones-$nombre.log" 2>&1
}

CHATS=abrir=tg-1/piso+abrir=sg-1/papa+abrir=tg-1/lucia
for b in zumby mac; do
    tomar iconos "$b" --alto 694 --accion "lista:$CHATS" &
    tomar fotos "$b" --accion lista:imagenes &
    tomar moderno "$b" --modo lite --accion "lista:$CHATS" &
    tomar estados "$b" --estados lucia --espera 6500 &
done
wait
echo "Capturas en $DESTINO"
