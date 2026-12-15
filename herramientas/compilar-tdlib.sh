#!/bin/sh
# Compila TDLib 1.8.61 (la que pide tdlib-rs 1.4.0) desde el código oficial y la instala en
# .tdlib/1.8.61 del repositorio, donde la busca zumby-mod-telegram (.cargo/config.toml).
#
# Necesita: git, cmake, un compilador de C++, gperf y OpenSSL 3 (en macOS: brew install
# cmake openssl@3). OpenSSL se enlaza estático para que la librería no dependa de Homebrew.
# Tarda unos 10-40 minutos. Con poca RAM, bajar TRABAJOS a 1.
set -eu

VERSION=1.8.61
COMMIT=11e254af695060d8890024dd7faa1cc2d6685ef8
TRABAJOS=${TRABAJOS:-2}
REPO=$(cd "$(dirname "$0")/.." && pwd)
FUENTES=${FUENTES:-$HOME/.local/src/td}
DESTINO="$REPO/.tdlib/$VERSION"

mkdir -p "$FUENTES"
cd "$FUENTES"
[ -d .git ] || git init -q
git remote get-url origin >/dev/null 2>&1 || git remote add origin https://github.com/tdlib/td.git
git fetch -q --depth 1 origin "$COMMIT"
git checkout -q --force FETCH_HEAD

# Con el clang de Xcode 26 un literal de 64 bits es `long` y no `int64` (td lo arregla en
# versiones posteriores).
sed -i.orig 's/UserId(G()->is_test_dc() ? \([0-9]*\) : \([0-9]*\))/UserId(static_cast<int64>(G()->is_test_dc() ? \1 : \2))/g' \
    td/telegram/StarManager.cpp

OPENSSL=""
if command -v brew >/dev/null 2>&1; then
    OPENSSL="-DOPENSSL_ROOT_DIR=$(brew --prefix openssl@3)"
fi

mkdir -p build
cd build
cmake -DCMAKE_BUILD_TYPE=Release $OPENSSL -DOPENSSL_USE_STATIC_LIBS=TRUE \
    -DCMAKE_INSTALL_PREFIX:PATH="$DESTINO" ..
cmake --build . --target install -j "$TRABAJOS"
echo "TDLib $VERSION instalada en $DESTINO"
