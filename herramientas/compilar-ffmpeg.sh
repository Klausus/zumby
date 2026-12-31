#!/bin/sh
# Compila el ffmpeg mínimo que va dentro de Zumby y lo deja en .ffmpeg/zumby-ffmpeg.
#
# Solo lleva lo que usa la app: pasar los stickers WebM a PNG animado (con libvpx, que es quien
# guarda la transparencia) y preparar los vídeos de los estados. Sin x264 ni x265 (GPL): en macOS
# codifica el sistema (VideoToolbox). Queda en LGPL-2.1, sin depender de Homebrew y en unos 6 MB.
#
# De momento solo macOS 13 o posterior. Tarda un par de minutos.
set -eu

FFMPEG=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
VPX=1.17.0
VPX_SHA256=1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a
TRABAJOS=${TRABAJOS:-3}
REPO=$(cd "$(dirname "$0")/.." && pwd)
DESTINO="$REPO/.ffmpeg"

[ "$(uname)" = Darwin ] || { echo "De momento solo en macOS (en los demás se usa el ffmpeg del sistema)"; exit 1; }
export MACOSX_DEPLOYMENT_TARGET=13.0
mkdir -p "$DESTINO/fuentes"
cd "$DESTINO/fuentes"

# bajar FICHERO SUMA DIRECCION
bajar() {
    [ -f "$1" ] || curl -fsSL -o "$1" "$3"
    echo "$2  $1" | shasum -a 256 -c -
    tar xf "$1"
}
bajar "libvpx-$VPX.tar.gz" "$VPX_SHA256" "https://github.com/webmproject/libvpx/archive/refs/tags/v$VPX.tar.gz"
bajar "ffmpeg-$FFMPEG.tar.xz" "$FFMPEG_SHA256" "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz"

case "$(uname -m)" in
arm64) DESTINO_VPX=arm64-darwin22-gcc ;;
*) DESTINO_VPX=x86_64-darwin22-gcc ;;
esac
(
    cd "libvpx-$VPX"
    ./configure --target="$DESTINO_VPX" --prefix="$DESTINO/vpx" --disable-examples --disable-tools \
        --disable-docs --disable-unit-tests --disable-vp8-encoder --disable-vp9-encoder \
        --enable-pic --disable-shared --enable-static >/dev/null
    # libvpx guarda dentro su configuración: sin las carpetas de quien compila.
    sed -i "" "s#$DESTINO#/zumby#g" vpx_config.c
    make -j "$TRABAJOS" >/dev/null
    make install >/dev/null
)

cd "ffmpeg-$FFMPEG"
PKG_CONFIG_LIBDIR="$DESTINO/vpx/lib/pkgconfig" ./configure \
    --disable-everything --disable-autodetect --disable-doc --disable-network --disable-debug \
    --disable-ffplay --disable-ffprobe --disable-avdevice --enable-small --enable-zlib \
    --enable-videotoolbox --enable-libvpx --pkg-config-flags=--static \
    --enable-decoder=libvpx_vp9,libvpx_vp8,vp9,h264,hevc,mpeg4,prores,mjpeg,aac,alac,mp3,opus,pcm_s16le,pcm_s16be,pcm_s24le \
    --enable-encoder=h264_videotoolbox,hevc_videotoolbox,aac,apng \
    --enable-demuxer=matroska,mov --enable-muxer=mp4,apng --enable-protocol=file,pipe \
    --enable-parser=vp9,vp8,h264,hevc,aac,mpeg4video,mjpeg \
    --enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,vp9_superframe_split,aac_adtstoasc,extract_extradata \
    --enable-filter=fps,scale,split,crop,gblur,lutyuv,overlay,setsar,format,aresample,aformat,anull,null \
    >configuracion.txt
# make no se entera de si ha cambiado libvpx.
rm -f ffmpeg ffmpeg_g
make -j "$TRABAJOS" ffmpeg >/dev/null 2>&1
cp ffmpeg "$DESTINO/zumby-ffmpeg"
cp COPYING.LGPLv2.1 "$DESTINO/LICENCIA-ffmpeg.txt"
cp "../libvpx-$VPX/LICENSE" "$DESTINO/LICENCIA-libvpx.txt"
grep '^License' configuracion.txt
ls -l "$DESTINO/zumby-ffmpeg"
