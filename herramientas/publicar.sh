#!/bin/sh
# Publica en GitHub la versión de dist/ (CLAUDE.md §16):
#
#   Zumby-X.Y.Z-arm64.dmg        el de esa versión; es el que baja el actualizador
#   Zumby-arm64.dmg              el mismo, con un nombre que no cambia: releases/latest/download/Zumby-arm64.dmg
#   actualizacion.json (+ firma) lo que miran las Zumby instaladas
#
# Antes: subir la versión en los dos Cargo.toml, escribir docs/novedades/X.Y.Z.json, commit, push y
# empaquetar-macos.sh. Pide la contraseña de la clave de las actualizaciones y una confirmación.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
PRIVADA=${PRIVADA:-$HOME/.config/zumby/actualizaciones.key}
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DMG="dist/Zumby-$V-arm64.dmg"
NOVEDADES="docs/novedades/$V.json"
no() { echo "$1"; exit 1; }

[ -s crates/zumby-actualizar/clave.pub ] || no "Falta la clave pública (herramientas/crear-clave.sh)"
[ -f "$PRIVADA" ] || no "Falta la clave privada: $PRIVADA"
[ -f "$DMG" ] || no "Falta $DMG (herramientas/empaquetar-macos.sh)"
[ -f "$NOVEDADES" ] || no "Falta $NOVEDADES"
[ -z "$(git status --porcelain)" ] || no "Hay cambios sin guardar en git"
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || no "Este commit no es el de origin/main"
! gh release view "v$V" >/dev/null 2>&1 || no "La v$V ya está publicada"

# Lo que hay dentro del .dmg es de verdad esta versión y lleva nuestra clave.
D=$(mktemp -d)
trap 'hdiutil detach -quiet "$D/m" 2>/dev/null; rm -rf "$D"' EXIT
mkdir "$D/m"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$D/m" "$DMG"
DENTRO=$(plutil -extract CFBundleShortVersionString raw -o - "$D/m/Zumby.app/Contents/Info.plist")
[ "$DENTRO" = "$V" ] || no "El .dmg lleva la $DENTRO"
codesign --verify --deep --strict "$D/m/Zumby.app"
LC_ALL=C grep -aqF "$(tr -d '\n' <crates/zumby-actualizar/clave.pub)" "$D/m/Zumby.app/Contents/MacOS/zumby-app" ||
    no "La app del .dmg no lleva la clave pública de ahora"
hdiutil detach -quiet "$D/m"

cargo run -q -p zumby-actualizar --example firmar -- firmar "$PRIVADA" "$V" "$DMG" "$NOVEDADES" "$D"
# Con la clave que llevan las apps: si no cuadra, ninguna se actualizaría.
cargo run -q -p zumby-actualizar --example firmar -- comprobar "$D"
cp "$DMG" "$D/Zumby-arm64.dmg"
python3 -I - "$NOVEDADES" >"$D/notas.md" <<'FIN'
import json, sys
n = json.load(open(sys.argv[1], encoding="utf-8"))
print("\n".join("- " + l for l in n["es"]))
print("""
**Para instalarla:** descarga `Zumby-arm64.dmg`, ábrelo y arrastra Zumby a Aplicaciones. La primera vez, macOS avisará de que no puede comprobar quién la ha hecho: cierra el aviso y pulsa «Abrir igualmente» en Ajustes del Sistema › Privacidad y seguridad. Necesita un Mac con chip de Apple y macOS 13 o posterior.

---
""")
print("\n".join("- " + l for l in n["en"]))
print("""
**To install it:** download `Zumby-arm64.dmg`, open it and drag Zumby to Applications. The first time, macOS will say it can't verify the developer: close the warning and click "Open Anyway" in System Settings › Privacy & Security. Requires a Mac with Apple silicon and macOS 13 or later.""")
FIN
echo; echo "Zumby $V:"; cat "$D/notas.md"; echo
printf "Se publica para todo el mundo. Escribe la versión para seguir: "
read -r SI
[ "$SI" = "$V" ] || no "No se publica"
# De una vez: hasta que está todo subido no es la última versión para nadie.
gh release create "v$V" --target "$(git rev-parse HEAD)" --title "Zumby $V" --notes-file "$D/notas.md" --latest \
    "$DMG" "$D/Zumby-arm64.dmg" "$D/actualizacion.json" "$D/actualizacion.json.minisig"
