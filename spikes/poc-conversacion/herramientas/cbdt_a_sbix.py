"""Convierte una fuente de emojis CBDT/CBLC (Noto Color Emoji) a sbix (formato de Apple)."""
import sys
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables._s_b_i_x import table__s_b_i_x
from fontTools.ttLib.tables.sbixStrike import Strike
from fontTools.ttLib.tables.sbixGlyph import Glyph

origen, destino = sys.argv[1], sys.argv[2]
f = TTFont(origen)
cbdt, cblc = f["CBDT"], f["CBLC"]
strike_cbdt = cbdt.strikeData[0]
ppem = cblc.strikes[0].bitmapSizeTable.ppemY
sbix = newTable("sbix"); sbix.version = 1; sbix.flags = 1
st = Strike(ppem=ppem, resolution=72)
n = 0
for nombre, bmp in strike_cbdt.items():
    datos = getattr(bmp, "imageData", None)
    if not datos:
        continue
    m = bmp.metrics
    # Origen: bearingX a la izquierda; la base de la imagen queda bearingY - alto por debajo de la línea base.
    st.glyphs[nombre] = Glyph(glyphName=nombre, graphicType="png ", imageData=datos,
                              originOffsetX=m.BearingX, originOffsetY=m.BearingY - m.height)
    n += 1
sbix.strikes[ppem] = st
f["sbix"] = sbix
del f["CBDT"]; del f["CBLC"]
f.save(destino)
print(f"{n} glifos, ppem {ppem} -> {destino}")
