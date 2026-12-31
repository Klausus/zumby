"""Las caras y los paisajes de las cuentas de demostración: dibujos propios en SVG, pasados a PNG con
`sips` (macOS). Uso: python3 dibujos.py CARPETA"""

import pathlib
import subprocess
import sys

PIEL = {"clara": ("#f6d0b1", "#e8b591"), "media": ("#e3ab7f", "#cd9064"), "oscura": ("#8d5a3b", "#754729")}


def svg(ancho, alto, vista, cuerpo):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{ancho}" '
        f'height="{alto}" viewBox="{vista}" preserveAspectRatio="xMidYMid slice">{cuerpo}</svg>'
    )


def degradado(i, *colores, x2=0, y2=1):
    n = len(colores) - 1
    paradas = "".join(f'<stop offset="{k / n}" stop-color="{c}"/>' for k, c in enumerate(colores))
    return f'<linearGradient id="{i}" x1="0" y1="0" x2="{x2}" y2="{y2}">{paradas}</linearGradient>'


# Por detrás y por delante de la cara.
PELO = {
    "largo": (
        "M27 48C25 20 38 12 50 12s25 8 23 36c0 12 3 22 5 28H22c3-6 5-16 5-28z",
        "M32 43c1-9 8-13 19-17 3 8 10 12 17 15 0-14-6-23-18-23S31 28 32 43z",
    ),
    "corto": ("", "M31 43c-3-19 6-28 20-28 13 0 21 9 18 28-2-7-4-10-8-13-8 2-17 2-23-1-4 4-6 8-7 14z"),
    "mono": (
        "M50 3a10 10 0 1 1 0 20 10 10 0 0 1 0-20zM30 46c-3-20 6-31 20-31s23 11 20 31z",
        "M32 42c0-12 7-20 18-20s18 8 18 20c-4-8-9-13-18-13s-14 5-18 13z",
    ),
    "rizado": (
        "M50 9c8-3 16 1 18 8 8 2 10 11 6 17 3 7-1 14-7 15H33c-6-1-10-8-7-15-4-6-2-15 6-17 2-7 10-11 18-8z",
        "M33 41c0-6 3-10 7-10 2-4 8-5 11-2 4-3 9-1 10 3 4 0 6 4 6 9 3-14-4-23-17-23S30 27 33 41z",
    ),
    "canoso": ("", "M31 46c-3-12 0-21 5-25 9-7 21-6 28 1 5 5 7 14 5 24-2-6-2-12-5-17-8-3-19-3-27 0-3 5-4 11-6 17z"),
    "melena": (
        "M28 58C24 24 36 13 50 13s26 11 22 45c-5 4-9 4-12 2H40c-3 2-7 2-12-2z",
        "M32 42c0-6 0-11 2-14 9 3 23 3 32 0 2 3 2 8 2 14 3-17-5-26-18-26S29 25 32 42z",
    ),
}


def cara(fondo, piel, pelo, tinte, ropa, gafas=False, barba=None):
    p, sombra = PIEL[piel]
    detras, delante = PELO[pelo]
    c = f"<defs>{degradado('f', *fondo, x2=1)}</defs>" + '<rect width="100" height="100" fill="url(#f)"/>'
    c += f'<path d="{detras}" fill="{tinte}"/>' if detras else ""
    c += f'<path d="M43 58h14v16H43z" fill="{sombra}"/>'
    c += f'<path d="M14 104c0-22 16-32 29-33 2 5 12 5 14 0 13 1 29 11 29 33z" fill="{ropa}"/>'
    c += f'<circle cx="32" cy="46" r="4" fill="{sombra}"/><circle cx="68" cy="46" r="4" fill="{sombra}"/>'
    c += f'<path d="M32 40c0-13 7-20 18-20s18 7 18 20c0 16-8 26-18 26S32 56 32 40z" fill="{p}"/>'
    if barba:
        c += (
            f'<path d="M32 44c0 16 8 24 18 24s18-8 18-24c-2 6-5 8-9 8-6-2-12-2-18 0-4 0-7-2-9-8z" fill="{barba}"/>'
            f'<path d="M45 57q5 4 10 0" stroke="{p}" stroke-width="1.8" stroke-linecap="round" fill="none"/>'
        )
    else:
        c += '<path d="M44 55q6 6 12 0" stroke="#8a3b32" stroke-width="2" stroke-linecap="round" fill="none"/>'
    c += '<circle cx="43" cy="43" r="1.9" fill="#2a2320"/><circle cx="57" cy="43" r="1.9" fill="#2a2320"/>'
    if gafas:
        c += (
            '<g fill="none" stroke="#2b3340" stroke-width="1.6"><circle cx="42.5" cy="43" r="6"/>'
            '<circle cx="57.5" cy="43" r="6"/><path d="M48.500 43h3"/></g>'
        )
    c += f'<path d="{delante}" fill="{tinte}"/>'
    return svg(320, 320, "0 0 100 100", c)


def monte(cielo, lejos, medio, cerca, agua, sol="#fff3cf"):
    """Un lago entre montañas (180 × 120, para fotos de cualquier forma)."""
    return (
        f"<defs>{degradado('c', *cielo)}{degradado('a', *agua)}</defs>"
        f'<rect x="-60" y="-140" width="300" height="230" fill="{cielo[0]}"/><rect x="-60" width="300" height="80" fill="url(#c)"/>'
        f'<circle cx="124" cy="38" r="10" fill="{sol}"/><circle cx="124" cy="38" r="17" fill="{sol}" opacity=".25"/>'
        f'<path d="M-60 80V58l28-20 22 16 26-28 24 24 20-16 30 30 26-22 24 18 30-24 70 34v20z" fill="{lejos}"/>'
        f'<path d="M12 31l4-5 8 8-5 2-3-3z" fill="#fff" opacity=".85"/>'
        f'<path d="M-60 86V70l34-12 26 14 30-18 34 22 30-14 34 16 30-10 82 14v8z" fill="{medio}"/>'
        f'<rect x="-60" y="80" width="300" height="180" fill="url(#a)"/>'
        f'<path d="M112 84h24M108 89h32M115 94h18M110 99h28" stroke="{sol}" stroke-width="1.6" stroke-linecap="round" opacity=".7"/>'
        f'<path d="M-60 260V104c30-8 60-8 84 2 30 12 60 8 90 4 40-6 80-4 126 4v146z" fill="{cerca}"/>'
        + "".join(
            f'<path d="M{x} {y}l{5 * e} {16 * e}h-{3 * e}l{5 * e} {14 * e}h-{14 * e}l{5 * e}-{14 * e}h-{3 * e}z" fill="{cerca}"/>'
            for x, y, e in [(14, 74, 1.1), (28, 84, 0.8), (3, 80, 0.9), (160, 82, 1), (172, 76, 1.2), (150, 92, 0.6)]
        )
    )


TARDE = dict(cielo=("#3b4a86", "#e98a6b", "#ffd08a"), lejos="#6a5a8c", medio="#443f6b", cerca="#1f2340", agua=("#f0a07a", "#4b4a80"))
MANANA = dict(cielo=("#7cc0ea", "#c9e8f5", "#fdf3da"), lejos="#8fb3cc", medio="#4e8a78", cerca="#1f5245", agua=("#bfe3ef", "#4d9bb8"))

BLOQUE = (
    f"<defs>{degradado('f', '#8fc7ef', '#dff0fb')}</defs>"
    '<rect width="100" height="100" fill="url(#f)"/><path d="M18 100V38h28v62zM50 100V22h34v78z" fill="#d9674f"/>'
    '<path d="M50 100V22h34v78z" fill="#f0a24a"/><path d="M14 38h36v-6H14zM46 22h42v-6H46z" fill="#8c3d33"/>'
    + "".join(f'<rect x="{x}" y="{y}" width="7" height="10" rx="1" fill="#fff4cf"/>' for x in (23, 34) for y in (46, 63, 80))
    + "".join(f'<rect x="{x}" y="{y}" width="7" height="10" rx="1" fill="#fff8e2"/>' for x in (56, 70) for y in (30, 47, 64, 81))
)
TARTA = (
    f"<defs>{degradado('f', '#f7b7c8', '#f9e3b4', x2=1)}</defs>"
    '<rect width="100" height="100" fill="url(#f)"/><path d="M22 58h56v24H22z" fill="#8a4b3a"/><path d="M30 42h40v18H30z" fill="#a85f48"/>'
    '<path d="M22 58h56v6q-7 8-14 0-7 8-14 0-7 8-14 0-7 8-14 0zM30 42h40v5q-5 6-10 0-5 6-10 0-5 6-10 0-5 6-10 0z" fill="#fff6ea"/>'
    '<path d="M39 30h4v12h-4zM48 30h4v12h-4zM57 30h4v12h-4z" fill="#3d8be6"/>'
    '<path d="M41 20q5 6 0 9-5-3 0-9zM50 20q5 6 0 9-5-3 0-9zM59 20q5 6 0 9-5-3 0-9z" fill="#f28c28"/><path d="M14 82h72v5H14z" fill="#fff"/>'
)
CINE = (
    f"<defs>{degradado('f', '#2d2550', '#7a3b69')}</defs>"
    '<rect width="100" height="100" fill="url(#f)"/><path d="M58 50l42-24v52z" fill="#ffe9a8" opacity=".55"/>'
    '<circle cx="32" cy="32" r="14" fill="#f3d9a4"/><circle cx="54" cy="36" r="10" fill="#f3d9a4"/><circle cx="32" cy="32" r="4" fill="#2d2550"/>'
    '<circle cx="54" cy="36" r="3" fill="#2d2550"/><rect x="20" y="46" width="42" height="26" rx="4" fill="#e0564f"/><path d="M62 54l10-5v20l-10-5z" fill="#b83e3a"/>'
    '<path d="M36 72l-8 18M46 72l8 18" stroke="#f3d9a4" stroke-width="3.500" stroke-linecap="round"/>'
)
COCINA = (
    f"<defs>{degradado('f', '#ffd98a', '#f5a24b')}</defs>"
    '<rect width="100" height="100" fill="url(#f)"/><path d="M20 48h60v18a16 16 0 0 1-16 16H36a16 16 0 0 1-16-16z" fill="#c23f3a"/>'
    '<path d="M16 42h68v7H16z" fill="#8f2a2a"/><path d="M8 52h12v6H8zM80 52h12v6H80z" fill="#8f2a2a"/>'
    '<path d="M36 34q-6-6 0-12M50 34q-6-6 0-12M64 34q-6-6 0-12" stroke="#fff" stroke-width="3.500" fill="none" stroke-linecap="round"/>'
)

DIBUJOS = {
    "irene": cara(("#f7c873", "#ef8f5c"), "clara", "melena", "#7a3422", "#2f6f8f"),
    "lucia": cara(("#8fd0d8", "#3f8fb5"), "clara", "largo", "#3a2620", "#e2574c"),
    "pau": cara(("#b9dba0", "#5fa777"), "media", "corto", "#2b2320", "#3c4f8a", barba="#3a2c26"),
    "noa": cara(("#e6b5e0", "#8d6cc4"), "oscura", "rizado", "#231a1a", "#f2b84b"),
    "bruno": cara(("#c7d3e0", "#7e93ad"), "clara", "corto", "#b8772f", "#46705a", gafas=True),
    "marta": cara(("#ffc2a8", "#e87a7a"), "media", "mono", "#4a2a1c", "#1f6f6b", gafas=True),
    "papa": cara(("#a9c8ee", "#5a83c0"), "clara", "canoso", "#c9ccd2", "#7a4a35"),
    "iker": cara(("#f3df8c", "#d9a63a"), "media", "rizado", "#4b2e1f", "#a03c4c"),
    "piso": svg(320, 320, "0 0 100 100", BLOQUE),
    "tarta": svg(320, 320, "0 0 100 100", TARTA),
    "cine": svg(320, 320, "0 0 100 100", CINE),
    "cocina": svg(320, 320, "0 0 100 100", COCINA),
    "monte": svg(320, 320, "85 5 100 100", monte(**MANANA)),
    "lago": svg(1200, 600, "0 14 180 90", monte(**TARDE)),
    "ruta": svg(1200, 800, "0 0 180 120", monte(**MANANA)),
    "estado": svg(720, 1280, "80 -30 90 160", monte(**TARDE)),
}


def main():
    carpeta = pathlib.Path(sys.argv[1])
    carpeta.mkdir(parents=True, exist_ok=True)
    for nombre, texto in DIBUJOS.items():
        origen = carpeta / f"{nombre}.svg"
        origen.write_text(texto)
        orden = ["sips", "-s", "format", "png", str(origen), "--out", str(carpeta / f"{nombre}.png")]
        subprocess.run(orden, check=True, stdout=subprocess.DEVNULL)
        origen.unlink()


main()
