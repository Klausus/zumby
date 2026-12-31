#!/usr/bin/env python3
"""Junta en un fichero las licencias de todo lo que va dentro de Zumby (Ajustes › Acerca de).

Uso: juntar-licencias.py DESTINO. Las de las librerías de Rust salen de sus fuentes; las demás,
de assets/licencias y de .ffmpeg."""

import json
import pathlib
import re
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
OBJETIVO = "aarch64-apple-darwin"
# (manifiesto, paquetes que se distribuyen)
GRUPOS = [
    (REPO / "Cargo.toml", {"zumby-app", "zumby-web", "zumby-mod-telegram"}),
    (REPO / "modules/zumby-mod-signal/Cargo.toml", {"zumby-mod-signal"}),
]
ES_LICENCIA = re.compile(r"^(un)?(licen[sc]e|copying|notice|copyright|ofl)", re.I)
CABECERA = """Zumby es software libre: puedes redistribuirla y modificarla según la licencia AGPL 3.0 o cualquier
versión posterior. Se distribuye sin ninguna garantía. El texto completo va justo debajo.

Zumby incluye software libre de otras personas. Estas son sus licencias.

El módulo de Signal (zumby-mod-signal) usa presage, libsignal-service-rs y libsignal, con licencia
AGPL-3.0. ffmpeg va como un programa aparte (zumby-ffmpeg), con licencia LGPL-2.1, sin sus partes GPL;
LAME, con licencia LGPL. Las versiones exactas, los cambios y cómo se compilan están en el código de
Zumby (carpetas herramientas y parches).
"""


def paquetes():
    """Lo que se enlaza de verdad: sin dependencias de compilación ni de pruebas."""
    todos = {}
    for manifiesto, raices in GRUPOS:
        orden = ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", OBJETIVO,
                 "--manifest-path", str(manifiesto)]
        datos = json.loads(subprocess.run(orden, check=True, capture_output=True, text=True).stdout)
        por_id = {p["id"]: p for p in datos["packages"]}
        nodos = {n["id"]: n for n in datos["resolve"]["nodes"]}
        pendientes = [i for i, p in por_id.items() if p["name"] in raices and not p["source"]]
        vistos = set()
        while pendientes:
            i = pendientes.pop()
            if i in vistos:
                continue
            vistos.add(i)
            for d in nodos[i]["deps"]:
                if any(k["kind"] is None for k in d["dep_kinds"]):
                    pendientes.append(d["pkg"])
        for i in vistos:
            p = por_id[i]
            if not p["name"].startswith("zumby-"):
                todos[(p["name"], p["version"])] = p
    return [todos[k] for k in sorted(todos)]


def textos_de(p):
    carpeta = pathlib.Path(p["manifest_path"]).parent
    # En un workspace (libsignal, presage), la licencia suele estar arriba.
    for c in [carpeta, *list(carpeta.parents)[:3]]:
        hallados = [f for f in sorted(c.iterdir()) if f.is_file() and ES_LICENCIA.match(f.name)]
        if hallados:
            return [f.read_text(errors="replace").strip() for f in hallados]
        if (c / ".git").exists() or c.parent.name in ("src", "checkouts"):
            break
    return []


def incluidas_en(p):
    """Las del código en C que traen dentro las librerías «-sys» (LAME, ThorVG, Opus, SQLCipher…)."""
    if not p["name"].endswith(("-sys", "-src")):
        return []
    carpeta = pathlib.Path(p["manifest_path"]).parent
    return [f for f in sorted(carpeta.glob("*/**/*"))
            if f.is_file() and len(f.relative_to(carpeta).parts) <= 4 and ES_LICENCIA.match(f.name)
            and f.suffix.lower() in ("", ".txt", ".md")]


def main():
    propia = (REPO / "LICENSE").read_text().strip()
    partes, por_texto, sin_texto = [CABECERA, propia], {}, []
    for p in paquetes():
        nombre = f"{p['name']} {p['version']} ({p['license'] or 'ver el texto'})"
        textos = textos_de(p)
        if not textos:
            sin_texto.append(nombre)
        textos += [f.read_text(errors="replace").strip() for f in incluidas_en(p)]
        for t in textos:
            por_texto.setdefault(re.sub(r"\s+", " ", t), (t, []))[1].append(nombre)
    # Las que van dentro de otras librerías y las que no son de Rust.
    sueltas = sorted((REPO / "assets/licencias").glob("*.txt")) + sorted((REPO / ".ffmpeg").glob("LICENCIA-*.txt"))
    for f in sueltas:
        partes.append(f"{'=' * 90}\n{f.stem.replace('LICENCIA-', '')}\n{'=' * 90}\n{f.read_text(errors='replace').strip()}\n")
    for texto, nombres in sorted(por_texto.values(), key=lambda v: v[1][0].lower()):
        partes.append(f"{'=' * 90}\n" + "\n".join(sorted(set(nombres))) + f"\n{'=' * 90}\n{texto}\n")
    if sin_texto:
        partes.append(f"{'=' * 90}\nSu paquete no trae el texto de la licencia; esta es la que declaran:\n{'=' * 90}\n"
                      + "\n".join(sin_texto) + "\n")
    pathlib.Path(sys.argv[1]).write_text("\n".join(partes))
    print(f"licencias: {len(por_texto)} textos de Rust, {len(sueltas)} sueltos, {len(sin_texto)} sin texto")


main()
