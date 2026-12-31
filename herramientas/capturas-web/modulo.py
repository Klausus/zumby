#!/usr/bin/env python3
"""Módulo de demostración para las capturas de la web: habla el protocolo de Zumby (JSON-RPC por
stdio) con gente y conversaciones inventadas. `capturar.sh` lo pone con los nombres de los módulos de
Telegram y de Signal; cuál de los dos es lo dice su propio nombre. Los dibujos, en ZUMBY_DEMO_DIBUJOS."""

import json
import os
import sys
import time

SIGNAL = "signal" in os.path.basename(sys.argv[0])
DIBUJOS = os.environ.get("ZUMBY_DEMO_DIBUJOS", ".")
AHORA = int(time.time())
YO = "Irene"
ZUMBIDO = "\U0001f4f3"
MARCAS = {"*": "bold", "_": "italic"}


def utf16(t):
    return len(t.encode("utf-16-le")) // 2


def texto(t):
    """`*negrita*` y `_cursiva_` como entidades."""
    limpio, entidades, abiertas = "", [], {}
    for letra in t:
        if letra not in MARCAS:
            limpio += letra
        elif letra in abiertas:
            desde = abiertas.pop(letra)
            entidades.append({"offset": desde, "length": utf16(limpio) - desde, "type": MARCAS[letra]})
        else:
            abiertas[letra] = utf16(limpio)
    return {"text": limpio, "entities": entidades}


def foto(nombre, ancho, alto, pie=""):
    fichero = {"id": nombre, "mime": "image/png", "width": ancho, "height": alto}
    return {"type": "photo", "file": fichero, "caption": texto(pie)}


def nota(segundos):
    onda = [4, 9, 16, 22, 14, 8, 19, 27, 24, 12, 6, 11, 21, 29, 23, 15, 9, 5, 13, 25, 28, 18, 10, 7, 16, 23, 20, 11, 6, 4] * 2
    fichero = {"id": "nota", "mime": "audio/ogg", "size": segundos * 4000, "waveform": onda}
    return {"type": "voice", "file": fichero, "duration": segundos}


def encuesta(pregunta, opciones, elegida):
    total = sum(n for _, n in opciones)
    lista = [{"text": t, "votes": n, "chosen": i == elegida} for i, (t, n) in enumerate(opciones)]
    return {"type": "poll", "question": pregunta, "options": lista, "voters": total}


# Cada mensaje: (hace cuántos minutos, quién —None, tú—, contenido, extras).
LUCIA = [
    (46, "Lucía Marín", "¡Ya hemos vuelto de la sierra! 🏔️"),
    (45, "Lucía Marín", foto("lago", 1200, 600), {"reactions": [["😍", 1, True]]}),
    (41, None, "Qué *pasada* de luz"),
    (12, "Lucía Marín", "El sábado repetimos, ¿te apuntas?"),
    (4, "Lucía Marín", ZUMBIDO),
    (3, None, "Voy, voy 😂 Cuenta conmigo"),
    (2, None, ZUMBIDO),
]
PISO = [
    (75, "Iker", "He comprado pan, leche y café ☕"),
    (71, "Noa Vidal", "Te debo la mitad, luego te hago un bizum"),
    (38, "Pau Ribas", encuesta("¿Qué cenamos hoy?", [("Tortilla", 3), ("Pizza", 1), ("Sobras de ayer", 0)], 0)),
    (30, None, "Tortilla. Y con *cebolla*, que nos conocemos"),
    (28, "Noa Vidal", "Eso no se discute 🙌", {"reactions": [["❤️", 2, True], ["😂", 1, False]]}),
    (9, "Iker", "Ya está la cena en la mesa"),
    (8, "Iker", "¿Bajas o subimos la tele?", {"reply_to": 4}),
]
PAPA = [
    (190, "Papá", "¿Has llegado bien?"),
    (184, None, "Sí, ya en casa. Un beso"),
    (52, "Papá", nota(14)),
    (47, None, "Jajaja, dile a mamá que sí, que el domingo voy"),
    (21, "Papá", "Perfecto. Hago yo la paella 🥘", {"reactions": [["👍", 1, True]]}),
]
SENDERISMO = [
    (300, "Bruno Sáez", foto("ruta", 1200, 800, "La ruta del sábado: 11 km y muy poca cuesta")),
    (240, "Marta Solís", "¡Me apunto!"),
    (95, "Bruno Sáez", "Quedamos a las 9 en la estación"),
]


def chat(id, titulo, tipo, mensajes, foto=None, sin_leer=0, estado=None, bio=None, gente=(), total=None, **mas):
    return dict(id=id, titulo=titulo, tipo=tipo, mensajes=mensajes, foto=foto, sin_leer=sin_leer, estado=estado, bio=bio, gente=gente, total=total, mas=mas)


EN_LINEA = {"state": "online"}


def visto(minutos):
    return {"state": "offline", "last_seen": AHORA - minutos * 60}


TELEGRAM = [
    chat("lucia", "Lucía Marín", "direct", LUCIA, "lucia", estado=EN_LINEA, bio="Con la mochila medio hecha"),
    chat("piso", "Piso Fuencarral", "group", PISO, "piso", 2, gente=("Iker", "Noa Vidal", "Pau Ribas")),
    chat("senderismo", "Senderismo", "group", SENDERISMO, "monte", gente=("Bruno Sáez", "Marta Solís", "Lucía Marín", "Pau Ribas")),
    chat("cine", "Cine clásico", "group", [(33, "Olga", "Esta semana toca _Con faldas y a lo loco_")], "cine", 14, total=318),
    chat("pau", "Pau Ribas", "direct", [(16, None, "¿Has visto la encuesta?"), (15, "Pau Ribas", "¡Voto tortilla!")], "pau", 1, EN_LINEA),
    chat("noa", "Noa Vidal", "direct", [(130, "Noa Vidal", "Te dejo las llaves en el buzón 🔑")], "noa", estado={"state": "recently"}),
    chat("bot", "Recordatorios", "bot", [(420, "Recordatorios", "Mañana: cumpleaños de Noa 🎂")], None),
    chat("bruno", "Bruno Sáez", "direct", [(520, "Bruno Sáez", "¡Gracias!")], "bruno", estado=visto(95)),
    chat("recetas", "Recetas de temporada", "channel", [(200, "Recetas", "Crema de calabaza en 20 minutos")], "cocina", 3, total=48200, read_only=True),
]
DE_SIGNAL = [
    chat("papa", "Papá", "direct", PAPA, "papa", bio="El domingo, paella"),
    chat("marta", "Marta Solís", "direct", [(66, "Marta Solís", "Te paso el libro el lunes 📚")], "marta", 1),
    chat("cumple", "Cumple de Noa", "group", [(58, "Iker", "Shhh, que no se entere 🤫")], "tarta", 4, gente=("Iker", "Marta Solís", "Pau Ribas")),
]
CHATS = {c["id"]: c for c in (DE_SIGNAL if SIGNAL else TELEGRAM)}
FOTOS = {c["titulo"]: c["foto"] for c in TELEGRAM + DE_SIGNAL if c["tipo"] == "direct"} | {"Iker": "iker", YO: "irene"}


def mensajes(c):
    lista = []
    for i, (hace, quien, que, *extras) in enumerate(c["mensajes"]):
        extras = extras[0] if extras else {}
        contenido = {"type": "text", "text": texto(que)} if isinstance(que, str) else que
        m = {
            "id": str(i + 1),
            "chat_id": c["id"],
            "sender_id": quien or "yo",
            "sender_name": quien or YO,
            "outgoing": quien is None,
            "date": AHORA - hace * 60,
            "content": contenido,
        }
        if quien is None:
            m["status"] = "read"
        if "reply_to" in extras:
            m["reply_to"] = str(extras["reply_to"])
        if "reactions" in extras:
            m["reactions"] = [{"emoji": e, "count": n, "chosen": mia} for e, n, mia in extras["reactions"]]
        lista.append(m)
    return lista


def previa(que):
    if isinstance(que, str):
        return texto(que)["text"]
    return {"photo": "🖼️ Foto", "voice": "🎤 Nota de voz", "poll": "📊 Encuesta"}[que["type"]]


def resumen(c):
    ultimo = c["mensajes"][-1]
    r = {
        "id": c["id"],
        "title": c["titulo"],
        "kind": c["tipo"],
        "unread": c["sin_leer"],
        "last_message": previa(ultimo[2]),
        "last_activity": AHORA - ultimo[0] * 60,
        "encryption": "end_to_end" if SIGNAL else "client_server",
        "photo": c["foto"],
        "members": c["total"] or (len(c["gente"]) + 1 if c["gente"] else None),
    }
    return r | c["mas"]


def info(c):
    gente = [{"id": n, "name": n, "photo": FOTOS.get(n)} for n in c["gente"]]
    if gente:
        gente.append({"id": "yo", "name": YO, "is_self": True, "photo": "irene"})
    return {"member_count": c["total"] or len(gente) or None, "members": gente, "description": c["bio"]}


ESTADOS = [("papa", [70])] if SIGNAL else [("lucia", [44, 40]), ("pau", [150])]


def estados():
    return [
        {
            "chat_id": id,
            "title": CHATS[id]["titulo"],
            "kind": "direct",
            "stories": [{"id": str(i + 1), "date": AHORA - m * 60, "seen": False} for i, m in enumerate(hace)],
        }
        for id, hace in ESTADOS
    ]


def estado(p):
    return {
        "id": p["story_id"],
        "date": AHORA - 44 * 60,
        "content": {"type": "photo", "file": {"id": f"estado-{p['chat_id']}-{p['story_id']}", "mime": "image/png", "width": 720, "height": 1280}},
        "caption": texto("Así se ha despedido hoy el sol 🌄"),
        "can_reply": True,
        "reactions": ["❤️", "🔥", "😍", "👏"],
    }


def escribir(m):
    sys.stdout.write(json.dumps(m, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def evento(metodo, params):
    escribir({"jsonrpc": "2.0", "method": metodo, "params": params})


CAPACIDADES = {c: True for c in ("statuses", "qr_login", "reactions", "edit", "delete", "typing", "receipts", "stable_file_ids")}
CAPACIDADES |= {"presence": not SIGNAL, "bots": not SIGNAL}


def atender(metodo, p):
    if metodo == "hello":
        return {"protocol_version": p["protocol_version"], "module": "demo", "module_version": "1", "capabilities": CAPACIDADES}
    if metodo == "get_capabilities":
        return CAPACIDADES
    if metodo == "list_chats":
        return [resumen(c) for c in CHATS.values()]
    if metodo == "get_history":
        return [] if p.get("before") else mensajes(CHATS[p["chat_id"]])
    if metodo == "get_chat_info":
        return info(CHATS[p["chat_id"]])
    if metodo == "download_file":
        ruta = os.path.join(DIBUJOS, os.path.basename(p["file_id"]).split("-")[0] + ".png")
        return {"path": ruta if os.path.exists(ruta) else ""}
    if metodo == "list_stories":
        return estados()
    if metodo == "get_story":
        return estado(p)
    if metodo in ("list_contacts", "check_chats", "view_messages"):
        return []
    return None


for linea in sys.stdin:
    m = json.loads(linea)
    if "id" not in m:
        continue
    escribir({"jsonrpc": "2.0", "id": m["id"], "result": atender(m["method"], m.get("params") or {})})
    if m["method"] == "hello":
        evento("logged_in", {"display_name": YO})
        evento("own_profile", {"about": None, "photo": "irene"})
    if m["method"] == "list_chats":
        for c in CHATS.values():
            if c["estado"]:
                evento("presence", {"chat_id": c["id"], "status": c["estado"]})
