#!/bin/sh
# Prueba una actualización entera en macOS, sin publicar nada y sin tocar la Zumby instalada: otro
# identificador, otros datos, claves de usar y tirar y un servidor de este equipo.
#
#   1. Una 0.1.0 encuentra la 0.2.0, la descarga, se cambia por ella y le pasa la clave del llavero.
#   2. La 0.2.0 se cambia por una 0.3.0 que estropea las bases y se cae: se vuelve a la 0.2.0.
#
# Abre y cierra ventanas de Zumby con la cuenta de pruebas. Necesita una Zumby.app de la que copiar lo
# demás (BASE; por defecto, la de dist/ o la instalada). Todo queda en target/prueba-actualizacion.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
D="$REPO/target/prueba-actualizacion"
BASE=${BASE:-$REPO/dist/Zumby.app}
[ -d "$BASE" ] || BASE=/Applications/Zumby.app
[ -d "$BASE" ] || { echo "Falta una Zumby.app"; exit 1; }
APP="$D/Zumby.app"
DATOS="$D/datos"
EXE=Contents/MacOS/zumby-app
SERVIDOR=

olvidar() {
    ENTRADA=$(plutil -extract entrada raw -o - "$DATOS/llavero.json" 2>/dev/null) || return 0
    echo '{"entrada": "ninguna", "version": ""}' >"$DATOS/llavero.json"
    "$APP/$EXE" --olvidar-clave "$DATOS" "$ENTRADA" 2>/dev/null || echo "Queda en el llavero: $ENTRADA"
}
sueltas() { security dump-keychain 2>/dev/null | grep -c '"acct"<blob>="clave-datos-0.3.0-' || true; }
cerrar() { pkill -f "^$APP/$EXE" 2>/dev/null || true; }
terminar() {
    cerrar
    [ -z "$SERVIDOR" ] || { kill "$SERVIDOR"; wait "$SERVIDOR"; } 2>/dev/null || true
    sleep 1
    # La entrada del llavero solo la puede borrar quien la creó.
    [ ! -x "$APP/$EXE" ] || olvidar
}
trap terminar EXIT
mal() {
    echo "MAL: $1"
    tail -n 20 "$DATOS"/registro-*.log 2>/dev/null || true
    exit 1
}
version() { plutil -extract CFBundleShortVersionString raw -o - "$APP/Contents/Info.plist"; }
# esperar SEGUNDOS ORDEN…
esperar() {
    n=$(($1 * 2)); shift
    while [ "$n" -gt 0 ]; do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.5; n=$((n - 1))
    done
    return 1
}
ha_terminado() { [ "$(version)" = "$1" ] && [ ! -d "$DATOS/actualizacion/nueva" ]; }
ha_vuelto() { [ "$(version)" = 0.2.0 ] && [ -f "$DATOS/actualizacion/fallo" ]; }
abierta() { pgrep -f "^$APP/$EXE"; }
registro() { grep -hq "$1" "$DATOS"/registro-*.log; }

# ── Las tres versiones ──
if [ "${1:-}" != --sin-compilar ]; then
    rm -rf "$D"; mkdir -p "$D"
    cargo build -q -p zumby-actualizar --example firmar
    cargo build -q -p zumby-mod-fake
    for v in 0.1.0 0.2.0 0.3.0; do
        ROMPER=; [ $v = 0.3.0 ] && ROMPER=ZUMBY_ROMPER_PRUEBA=1
        env ZUMBY_DISTRIBUIDA=1 ZUMBY_VERSION_PRUEBA=$v ${ROMPER:+"$ROMPER"} \
            cargo build -q -p zumby-app --features actualizar-pruebas
        M="$D/$v/Zumby.app"; mkdir -p "$D/$v"
        ditto "$BASE" "$M"
        cp target/debug/zumby-app target/debug/zumby-mod-fake "$M/Contents/MacOS/"
        plutil -replace CFBundleIdentifier -string dev.klausus.zumby-prueba "$M/Contents/Info.plist"
        plutil -replace CFBundleShortVersionString -string $v "$M/Contents/Info.plist"
        codesign --force --sign - "$M/Contents/MacOS/zumby-mod-fake" 2>/dev/null
        codesign --force --sign - "$M" 2>/dev/null
        [ $v = 0.1.0 ] || hdiutil create -quiet -srcfolder "$D/$v" -volname Zumby -format UDZO "$D/Zumby-$v-arm64.dmg"
    done
fi

# ── El servidor ──
rm -rf "$APP" "$DATOS" "$D/web" "$D/privada"; mkdir -p "$DATOS" "$D/web/r/latest/download"
ditto "$D/0.1.0/Zumby.app" "$APP"
FIRMAR="env ZUMBY_FIRMA_DE_PRUEBA=1 target/debug/examples/firmar"
$FIRMAR crear "$D/privada" "$DATOS/prueba-clave"
echo '{"es": ["Prueba"], "en": ["Test"]}' >"$D/novedades.json"
publicar() {
    mkdir -p "$D/web/r/download/v$1"
    cp "$D/Zumby-$1-arm64.dmg" "$D/web/r/download/v$1/"
    $FIRMAR firmar "$D/privada" "$1" "$D/Zumby-$1-arm64.dmg" "$D/novedades.json" "$D/web/r/latest/download" >/dev/null
}
PUERTO=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -I -m http.server -b 127.0.0.1 -d "$D/web" "$PUERTO" >/dev/null 2>&1 &
SERVIDOR=$!
echo "http://127.0.0.1:$PUERTO/r/" >"$DATOS/prueba-servidor"
echo '{"al_iniciar_puesto": true, "avisos": "ninguno"}' >"$DATOS/preferencias.json"
# Para que no mire la entrada del llavero de la app instalada.
echo '{"entrada": "prueba-que-no-existe", "version": "0.1.0"}' >"$DATOS/llavero.json"
abrir() { open -n "$APP" --args --datos "$DATOS" --llavero --accion actualizar:sola; }

# ── 1. De la 0.1.0 a la 0.2.0 ──
publicar 0.2.0
abrir
esperar 60 ha_terminado 0.2.0 || mal "no se ha actualizado"
esperar 5 abierta || mal "la 0.2.0 no está abierta"
grep -q '"version":"0.2.0"' "$DATOS/llavero.json" || mal "la clave no es de la 0.2.0"
registro "entrada anterior del llavero se queda" && mal "no se ha borrado la entrada anterior"
codesign --verify --deep --strict "$APP" || mal "la firma de la app"
echo "1. De la 0.1.0 a la 0.2.0, con su clave: bien"
cerrar; sleep 2

# ── 2. La 0.3.0 no arranca ──
publicar 0.3.0
abrir
esperar 90 ha_vuelto || mal "no ha vuelto a la 0.2.0"
esperar 10 abierta || mal "la 0.2.0 no se ha vuelto a abrir"
registro "rota a propósito" || mal "la 0.3.0 no ha llegado a abrirse"
grep -q '"version":"0.2.0"' "$DATOS/llavero.json" || mal "la clave no es de la 0.2.0"
# Si la base siguiera estropeada se cerraría, y no se vuelve a ofrecer la 0.3.0.
sleep 12
abierta >/dev/null || mal "la 0.2.0 se ha cerrado"
[ "$(version)" = 0.2.0 ] || mal "se ha vuelto a poner la que falla"
[ "$(sueltas)" = 0 ] || mal "la clave de la 0.3.0 sigue en el llavero"
echo "2. Vuelta atrás desde una 0.3.0 rota: bien"
