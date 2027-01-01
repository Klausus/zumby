#!/bin/sh
# Crea la app instalable de macOS: dist/Zumby.app y dist/Zumby-<versión>-<arquitectura>.dmg
#
# Antes, una vez: herramientas/compilar-ffmpeg.sh y
#   DESTINO=$PWD/.tdlib/1.8.61-macos13 herramientas/compilar-tdlib.sh
#
# Las credenciales de Telegram (ZUMBY_TG_API_ID y ZUMBY_TG_API_HASH) salen del entorno o de
# ~/.config/zumby/dev.env y quedan dentro del módulo, como en cualquier cliente de Telegram.
# Compila en target/dist, aparte de lo de desarrollo: así no se tocan los binarios de una Zumby abierta.
#
# Se firma con un certificado propio (crear-certificado.sh), no de Apple (CLAUDE.md §16): la primera vez
# hay que permitirla en Ajustes del Sistema › Privacidad y seguridad.
set -eu

[ "$(uname)" = Darwin ] || { echo "Solo en macOS"; exit 1; }
REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
export PATH

TRABAJOS=${TRABAJOS:-4}
TDLIB=${TDLIB:-$REPO/.tdlib/1.8.61-macos13}
DYLIB=libtdjson.1.8.61.dylib
FFMPEG="$REPO/.ffmpeg/zumby-ffmpeg"
RECURSOS="$REPO/datos-dev/descargas"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
MINIMO=13.0

for f in "$TDLIB/lib/$DYLIB" "$FFMPEG" "$RECURSOS/NotoColorEmoji.ttf" "$RECURSOS/es_ES.aff" \
    "$RECURSOS/es_ES.dic" "$RECURSOS/en_US.aff" "$RECURSOS/en_US.dic" assets/icono/Zumby.icns; do
    [ -f "$f" ] || { echo "Falta $f"; exit 1; }
done
if [ -z "${ZUMBY_TG_API_ID:-}" ] || [ -z "${ZUMBY_TG_API_HASH:-}" ]; then
    set -a
    # shellcheck disable=SC1091
    . "$HOME/.config/zumby/dev.env"
    set +a
fi
[ -n "${ZUMBY_TG_API_ID:-}" ] && [ -n "${ZUMBY_TG_API_HASH:-}" ] || { echo "Faltan las credenciales de Telegram"; exit 1; }

# Sin ella, esta versión no podría actualizarse nunca.
[ -s crates/zumby-actualizar/clave.pub ] || { echo "Falta la clave de las actualizaciones (herramientas/crear-clave.sh)"; exit 1; }

# ── Compilar ──
export MACOSX_DEPLOYMENT_TARGET=$MINIMO
export ZUMBY_DISTRIBUIDA=1
export LOCAL_TDLIB_PATH="$TDLIB"
export CARGO_TARGET_DIR="$REPO/target/dist"
export CARGO_BUILD_JOBS="$TRABAJOS"
# Sin las carpetas de quien compila en los mensajes de error.
export RUSTFLAGS="--remap-path-prefix=$REPO=zumby --remap-path-prefix=$HOME=inicio"
export CFLAGS="-ffile-prefix-map=$REPO=zumby -ffile-prefix-map=$HOME=inicio"
export CXXFLAGS="$CFLAGS"
cargo build --release -p zumby-app -p zumby-web -p zumby-mod-telegram
sh herramientas/compilar-signal.sh build --release
BINARIOS="$CARGO_TARGET_DIR/release"

# ── Montar ──
APP="$REPO/dist/Zumby.app"
C="$APP/Contents"
rm -rf "$APP"
mkdir -p "$C/MacOS" "$C/Frameworks" "$C/Resources/es.lproj" "$C/Resources/en.lproj"
for b in zumby-app zumby-web zumby-mod-telegram zumby-mod-signal; do cp "$BINARIOS/$b" "$C/MacOS/"; done
cp "$FFMPEG" "$C/MacOS/"
cp "$TDLIB/lib/$DYLIB" "$C/Frameworks/"
strip -x "$C/Frameworks/$DYLIB" 2>/dev/null
cp "$RECURSOS/NotoColorEmoji.ttf" "$RECURSOS"/es_ES.aff "$RECURSOS"/es_ES.dic "$RECURSOS"/en_US.aff \
    "$RECURSOS"/en_US.dic assets/icono/Zumby.icns "$C/Resources/"
chmod 644 "$C/Resources"/*.*
chmod 755 "$C/Resources"/*.lproj
PATH="$REPO/.signal/protoc/bin:$PATH" python3 herramientas/juntar-licencias.py "$C/Resources/LICENCIAS.txt"

cat >"$C/Info.plist" <<FIN
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>dev.klausus.zumby</string>
    <key>CFBundleName</key><string>Zumby</string>
    <key>CFBundleDisplayName</key><string>Zumby</string>
    <key>CFBundleExecutable</key><string>zumby-app</string>
    <key>CFBundleIconFile</key><string>Zumby</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleDevelopmentRegion</key><string>es</string>
    <key>CFBundleLocalizations</key><array><string>es</string><string>en</string></array>
    <key>LSMinimumSystemVersion</key><string>$MINIMO</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>Zumby usa el micrófono para grabar notas de voz.</string>
</dict>
</plist>
FIN
echo 'NSMicrophoneUsageDescription = "Zumby usa el micrófono para grabar notas de voz.";' >"$C/Resources/es.lproj/InfoPlist.strings"
echo 'NSMicrophoneUsageDescription = "Zumby uses the microphone to record voice messages.";' >"$C/Resources/en.lproj/InfoPlist.strings"
plutil -lint -s "$C/Info.plist"

# ── Firmar, de dentro afuera ──
# El certificado va en un llavero temporal. codesign solo mira en los de la lista del usuario: se le da
# otra carpeta de usuario para no tocar la de verdad.
sh herramientas/crear-certificado.sh
P12="$HOME/.config/zumby/firma-mac.p12"
FIRMA=$(mktemp -d)
LLAVERO="$FIRMA/firma.keychain-db"
trap 'security delete-keychain "$LLAVERO" 2>/dev/null; rm -rf "$FIRMA"' EXIT
mkdir -p "$FIRMA/Library/Preferences"
security create-keychain -p zumby "$LLAVERO"
security unlock-keychain -p zumby "$LLAVERO"
security import "$P12" -k "$LLAVERO" -P zumby -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k zumby "$LLAVERO" >/dev/null 2>&1
HOME="$FIRMA" security list-keychains -d user -s "$LLAVERO"
QUIEN=$(security find-identity -p codesigning "$LLAVERO" | awk '/"Zumby"/ {print $2; exit}')
[ -n "$QUIEN" ] || { echo "No se encuentra el certificado"; exit 1; }
firmar() { HOME="$FIRMA" codesign --force --sign "$QUIEN" --keychain "$LLAVERO" --timestamp=none "$@"; }
firmar "$C/Frameworks/$DYLIB"
for b in zumby-web zumby-mod-telegram zumby-mod-signal zumby-ffmpeg; do
    firmar --identifier "dev.klausus.$b" "$C/MacOS/$b"
done
firmar "$APP"

# ── Comprobar ──
codesign --verify --deep --strict "$APP"
codesign -d -r- "$APP" 2>&1 | grep -q "certificate leaf" || { echo "No lleva el certificado"; exit 1; }
for f in "$C/MacOS"/* "$C/Frameworks"/*; do
    V=$(otool -l "$f" | awk '/LC_BUILD_VERSION/ {b=1} b && /minos/ {print $2; exit}')
    case "$V" in 1[0-3].*) ;; *) echo "$(basename "$f") pide macOS $V"; exit 1 ;; esac
    if otool -L "$f" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/|@rpath/libtdjson)'; then
        echo "$(basename "$f") depende de algo que no va en la app"; exit 1
    fi
    if LC_ALL=C grep -aq "$HOME" "$f"; then echo "Aviso: $(basename "$f") lleva rutas de este equipo"; fi
done

# ── El .dmg ──
MONTAJE=$(mktemp -d)
trap 'security delete-keychain "$LLAVERO" 2>/dev/null; rm -rf "$FIRMA" "$MONTAJE"' EXIT
cp -R "$APP" "$MONTAJE/"
ln -s /Applications "$MONTAJE/Applications"
cat >"$MONTAJE/Cómo abrirla la primera vez.txt" <<FIN
1. Arrastra Zumby a la carpeta Applications (Aplicaciones).
2. Ábrela. macOS dirá que no puede comprobar quién la ha hecho: pulsa «OK» o «Listo».
3. Ve a Ajustes del Sistema › Privacidad y seguridad, baja hasta «Zumby» y pulsa «Abrir igualmente».
Solo hace falta la primera vez.

---

1. Drag Zumby to the Applications folder.
2. Open it. macOS will say it can't verify the developer: click "OK" or "Done".
3. Go to System Settings › Privacy & Security, scroll down to "Zumby" and click "Open Anyway".
You only need to do this once.
FIN
DMG="$REPO/dist/Zumby-$VERSION-$(uname -m).dmg"
rm -f "$DMG"
hdiutil create -quiet -volname Zumby -srcfolder "$MONTAJE" -fs HFS+ -format ULMO "$DMG"
hdiutil verify -quiet "$DMG"
du -sh "$APP" "$DMG"
