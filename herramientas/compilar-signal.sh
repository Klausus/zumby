#!/bin/sh
# Compila zumby-mod-signal (CLAUDE.md §13, fase 8) y lo deja en target/release, junto a la app.
#
# - Baja presage y libsignal-service (AGPL-3.0) de su repositorio oficial, en la versión fijada, a
#   .signal/ (ignorada por git), y les pone los parches de parches/signal.
# - protoc: el del sistema o, si no hay, el oficial, comprobando su suma (solo macOS).
#
# Uso: herramientas/compilar-signal.sh [orden de cargo, por defecto: build --release]
set -eu

PRESAGE=ce0802f902dfab4ab44111edef0e6a1b25cd0331
SERVICIO=e4b545d588102fb21782c88cfef8e2e9f29d45d4
PROTOC=37.1
PROTOC_SHA256=54960dc0dd71d714d653ec2050bd3f3b0e8393f4c3f174dffc89445e5cee601f

REPO=$(cd "$(dirname "$0")/.." && pwd)
FUENTES="$REPO/.signal"
mkdir -p "$FUENTES"

# preparar CARPETA COMMIT PARCHE: solo si ha cambiado la versión o el parche.
preparar() {
    destino="$FUENTES/$1"
    parche="$REPO/parches/signal/$3"
    marca="$2 $(shasum -a 256 "$parche" | cut -d' ' -f1)"
    if [ "$(cat "$destino/.zumby" 2>/dev/null || true)" = "$marca" ]; then
        return
    fi
    echo "Preparando $1 ($2)"
    if [ ! -d "$destino/.git" ]; then
        git init -q "$destino"
        git -C "$destino" remote add origin "https://github.com/whisperfish/$1.git"
    fi
    git -C "$destino" fetch -q --depth 1 origin "$2"
    git -C "$destino" checkout -q --force FETCH_HEAD
    git -C "$destino" apply "$parche"
    echo "$marca" >"$destino/.zumby"
}
preparar presage "$PRESAGE" presage.patch
preparar libsignal-service-rs "$SERVICIO" libsignal-service.patch

# libsignal lo busca en el PATH: la variable PROTOC no basta.
if ! command -v protoc >/dev/null 2>&1; then
    if [ ! -x "$FUENTES/protoc/bin/protoc" ]; then
        case "$(uname -sm)" in
        "Darwin arm64") ;;
        *) echo "Falta protoc (paquete protobuf o protobuf-compiler)"; exit 1 ;;
        esac
        mkdir -p "$FUENTES/protoc"
        curl -fsSL -o "$FUENTES/protoc.zip" \
            "https://github.com/protocolbuffers/protobuf/releases/download/v$PROTOC/protoc-$PROTOC-osx-aarch_64.zip"
        echo "$PROTOC_SHA256  $FUENTES/protoc.zip" | shasum -a 256 -c -
        unzip -q -o "$FUENTES/protoc.zip" -d "$FUENTES/protoc"
    fi
    PATH="$FUENTES/protoc/bin:$PATH"
    export PATH
fi

command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
cd "$REPO/modules/zumby-mod-signal"
[ $# -gt 0 ] || set -- build --release
exec cargo "$@"
