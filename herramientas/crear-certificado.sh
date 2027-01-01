#!/bin/sh
# El certificado propio con el que se firma Zumby.app en macOS, en ~/.config/zumby/firma-mac.p12. Lo
# usa empaquetar-macos.sh, que lo crea la primera vez.
#
# No lo da Apple ni quita el aviso de la primera apertura: sirve para que todas las versiones tengan la
# misma identidad y macOS no vuelva a pedir los permisos (el micrófono) en cada actualización. Si se
# pierde, se crea otro y los pide una vez más.
set -eu
CARPETA="$HOME/.config/zumby"
P12="$CARPETA/firma-mac.p12"
[ ! -e "$P12" ] || { echo "Ya existe: $P12"; exit 0; }
mkdir -p "$CARPETA"; chmod 700 "$CARPETA"
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
umask 077
cat >"$T/cert.cnf" <<FIN
[req]
distinguished_name=nombre
x509_extensions=usos
prompt=no
[nombre]
CN=Zumby
[usos]
basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=critical,codeSigning
FIN
# El openssl del sistema: su .p12 lo entiende el llavero.
/usr/bin/openssl req -x509 -newkey rsa:3072 -nodes -keyout "$T/k.pem" -out "$T/c.pem" -days 9000 -config "$T/cert.cnf" 2>/dev/null
# La contraseña no protege nada aquí (el fichero solo lo lee el usuario), pero el formato la pide.
/usr/bin/openssl pkcs12 -export -inkey "$T/k.pem" -in "$T/c.pem" -out "$P12" -passout pass:zumby -name Zumby
echo "Creado: $P12"
