"""Lanza la prueba con N ciclos de vídeo y mide la huella de la app y de WebKit tras cada cierre."""
import re, subprocess, sys, time

binario, ciclos, log = sys.argv[1], int(sys.argv[2]), sys.argv[3]

def huella(pid):
    out = subprocess.run(["footprint", str(pid)], capture_output=True, text=True).stdout
    m = re.search(r"Footprint: ([\d.]+) ([KMG]B)", out)
    if not m:
        return 0.0
    v, u = float(m.group(1)), m.group(2)
    return v / 1024 if u == "KB" else v * 1024 if u == "GB" else v

def webkit():
    pids = subprocess.run(["pgrep", "-f", "com.apple.WebKit"], capture_output=True, text=True).stdout.split()
    return sum(huella(p) for p in pids), len(pids)

with open(log, "w") as f:
    p = subprocess.Popen([binario, "--mensajes", "13", "--inicio", "--sin-animacion",
                          "--ciclos-video", str(ciclos), "--salir-tras", str(5 * ciclos + 14)],
                         stdout=f, stderr=subprocess.STDOUT)
t0 = time.monotonic()
time.sleep(0.9)
print(f"antes de ningún vídeo: app {huella(p.pid):.0f} MB")
muestras = sorted({1, 2, 3, 5, 10, 15, 20, 25, 30, ciclos} & set(range(1, ciclos + 1)))
for c in muestras:
    # Ciclo c: se abre en 1+5(c-1) s y se cierra en 4+5(c-1) s; se mide 1,6 s después.
    objetivo = 5.6 + 5 * (c - 1)
    time.sleep(max(0, objetivo - (time.monotonic() - t0)))
    w, n = webkit()
    print(f"tras cerrar el vídeo {c:>2}: app {huella(p.pid):5.1f} MB · WebKit {w:5.1f} MB en {n} procesos")
time.sleep(8)
w, n = webkit()
print(f"8 s después del último: app {huella(p.pid):5.1f} MB · WebKit {w:5.1f} MB en {n} procesos")
p.wait()
