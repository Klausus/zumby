#!/bin/sh
# Compila TDLib 1.8.61 (la que pide tdlib-rs 1.4.0) desde el código oficial y la instala en
# .tdlib/1.8.61 del repositorio, donde la busca zumby-mod-telegram (.cargo/config.toml).
#
# Necesita: git, cmake, un compilador de C++ y gperf; en Linux, también OpenSSL 3. Se enlaza
# estático. En macOS se compila aquí: el de Homebrew solo vale para la versión de macOS de quien
# compila, y Zumby se distribuye desde macOS 13.
# Tarda unos 10-40 minutos. Con poca RAM, bajar TRABAJOS a 1.
#
# DESTINO=carpeta la instala en otro sitio (no hay que cambiarla con Zumby abierto).
set -eu

VERSION=1.8.61
COMMIT=11e254af695060d8890024dd7faa1cc2d6685ef8
TRABAJOS=${TRABAJOS:-2}
REPO=$(cd "$(dirname "$0")/.." && pwd)
FUENTES=${FUENTES:-$HOME/.local/src/td}
DESTINO=${DESTINO:-$REPO/.tdlib/$VERSION}
OPENSSL_VERSION=3.5.10
OPENSSL_SHA256=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03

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
CARPETA=build
if [ "$(uname)" = Darwin ]; then
    export MACOSX_DEPLOYMENT_TARGET=13.0
    CARPETA=build-macos13
    # Se configura para /usr y se instala aparte (DESTDIR): esa ruta queda escrita dentro de la
    # librería, y así no es la carpeta de quien compila ni una en la que pueda escribir cualquiera.
    SSL="$FUENTES-openssl/$OPENSSL_VERSION-usr"
    if [ ! -f "$SSL/instalada/usr/lib/libssl.a" ]; then
        mkdir -p "$SSL"
        cd "$SSL"
        curl -fsSL -o fuentes.tar.gz \
            "https://github.com/openssl/openssl/releases/download/openssl-$OPENSSL_VERSION/openssl-$OPENSSL_VERSION.tar.gz"
        echo "$OPENSSL_SHA256  fuentes.tar.gz" | shasum -a 256 -c -
        tar xzf fuentes.tar.gz
        cd "openssl-$OPENSSL_VERSION"
        # Los certificados, los del sistema.
        ./Configure "darwin64-$(uname -m)-cc" no-shared no-tests no-docs no-apps no-module \
            --prefix=/usr --libdir=lib --openssldir=/etc/ssl >/dev/null
        make -j "$TRABAJOS" >/dev/null 2>&1
        make install_dev DESTDIR="$SSL/instalada" >/dev/null
    fi
    OPENSSL="-DOPENSSL_ROOT_DIR=$SSL/instalada/usr"
    cd "$FUENTES"
fi

# Sin las carpetas de quien compila en los mensajes de error. Va como opción de cmake: las
# variables de entorno solo las mira la primera vez.
SIN_RUTAS="-ffile-prefix-map=$FUENTES=td"
mkdir -p "$CARPETA"
cd "$CARPETA"
cmake -UOPENSSL_* -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS="$SIN_RUTAS" -DCMAKE_CXX_FLAGS="$SIN_RUTAS" $OPENSSL -DOPENSSL_USE_STATIC_LIBS=TRUE \
    -DCMAKE_INSTALL_PREFIX:PATH="$DESTINO" ..
cmake --build . --target install -j "$TRABAJOS"
echo "TDLib $VERSION instalada en $DESTINO"
