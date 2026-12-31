"""Stands in for the bridge: keeps what the session copies in /tmp/got-<number>, and sends /tmp/send."""

import os
import socket
import struct
import threading
import time

listener = socket.socket(socket.AF_UNIX)
listener.bind("/tmp/bridge.sock")
listener.listen()
session, _ = listener.accept()


def read(length):
    data = b""
    while len(data) < length:
        part = session.recv(length - len(data))
        if not part:
            raise SystemExit
        data += part
    return data


def keep():
    number = 0
    while True:
        kind = read(1)
        (length,) = struct.unpack(">I", read(4))
        data = read(length)
        number += 1
        with open(f"/tmp/new-{number}", "wb") as file:
            file.write(kind + data)
        os.rename(f"/tmp/new-{number}", f"/tmp/got-{number}")


threading.Thread(target=keep, daemon=True).start()
while True:
    if os.path.exists("/tmp/send"):
        with open("/tmp/send", "rb") as file:
            data = file.read()
        os.remove("/tmp/send")
        session.sendall(data[:1] + struct.pack(">I", len(data) - 1) + data[1:])
    time.sleep(0.1)
