#!/usr/bin/env python3
"""Genera assets/emojis/emojis-es.tsv y emojis-en.tsv: los emojis del selector, con nombre y palabras.

Uso: generar-emojis.py CARPETA, con estos ficheros de Unicode (licencia Unicode v3):
  emoji-test.txt  https://unicode.org/Public/emoji/latest/emoji-test.txt
  es.json, en.json              cldr-json: cldr-annotations-full/annotations/IDIOMA/annotations.json
  es-deriv.json, en-deriv.json  cldr-json: cldr-annotations-derived-full/annotationsDerived/IDIOMA/annotations.json

Cada línea: emoji, su variante con el tono de piel claro (o vacío), nombre y palabras. Las
líneas «#N» empiezan la categoría N. Solo hasta Emoji 16: los más nuevos aún no se ven en muchos
móviles.
"""
import json
import pathlib
import re
import sys

ENTRADA = pathlib.Path(sys.argv[1])
SALIDA = pathlib.Path(__file__).resolve().parent.parent / "assets/emojis"
MAXIMA = 16.0
CLARO = "\U0001F3FB"
TONOS = re.compile("[\U0001F3FB-\U0001F3FF]")
CATEGORIAS = {
    "Smileys & Emotion": 0, "People & Body": 1, "Animals & Nature": 2, "Food & Drink": 3,
    "Travel & Places": 4, "Activities": 5, "Objects": 6, "Symbols": 7, "Flags": 8,
}
# Un mensaje que es solo este emoji es un zumbido (§8): tiene su propio botón.
FUERA = {"\U0001F4F3"}

def limpio(e):
    return e.replace("\uFE0F", "")


filas, claros, categoria = [], {}, None
for linea in (ENTRADA / "emoji-test.txt").read_text().splitlines():
    if linea.startswith("# group:"):
        categoria = CATEGORIAS.get(linea.split(":", 1)[1].strip())
        continue
    m = re.match(r"([0-9A-F ]+?)\s*; fully-qualified\s+# \S+ E([\d.]+) (.+)", linea)
    if not m or categoria is None or float(m[2]) > MAXIMA:
        continue
    e = "".join(chr(int(c, 16)) for c in m[1].split())
    if TONOS.search(e):
        if set(TONOS.findall(e)) == {CLARO}:
            base = limpio(TONOS.sub("", e))
            if base not in claros or len(e) < len(claros[base]):
                claros[base] = e
        continue
    if e not in FUERA:
        filas.append((categoria, e, m[3]))

for idioma in ("es", "en"):
    nombres = {}
    for fichero, clave in ((f"{idioma}.json", "annotations"), (f"{idioma}-deriv.json", "annotationsDerived")):
        nombres.update(json.loads((ENTRADA / fichero).read_text())[clave]["annotations"])
    sin_nombre, salida, actual = [], [], None
    for categoria, e, ingles in filas:
        if categoria != actual:
            salida.append(f"#{categoria}")
            actual = categoria
        datos = nombres.get(limpio(e)) or nombres.get(e)
        if not datos:
            sin_nombre.append(f"{e} {ingles}")
            datos = {"tts": [ingles], "default": []}
        nombre = datos.get("tts", [ingles])[0]
        palabras = [p for p in datos.get("default", []) if p != nombre]
        salida.append("\t".join([e, claros.get(limpio(e), ""), nombre, ", ".join(palabras)]))
    (SALIDA / f"emojis-{idioma}.tsv").write_text("\n".join(salida) + "\n")
    print(f"{idioma}: {len(filas)} emojis, {sum(1 for f in filas if limpio(f[1]) in claros)} con tono de piel; sin nombre: {sin_nombre}")
