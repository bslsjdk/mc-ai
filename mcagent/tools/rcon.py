"""Minimal Source RCON (TCP) client.

Used by the test harness to drive the reference server (give items, change
game mode, teleport) and by ``mcagent.cli`` for admin helpers.
"""

from __future__ import annotations

import socket
import struct

SERVERDATA_AUTH = 3
SERVERDATA_AUTH_RESPONSE = 2
SERVERDATA_EXECCOMMAND = 2
SERVERDATA_RESPONSE_VALUE = 0


class RconError(RuntimeError):
    pass


class Rcon:
    def __init__(self, host: str = "127.0.0.1", port: int = 25575, password: str = "mcagent",
                 timeout: float = 5.0):
        self.host, self.port, self.password, self.timeout = host, port, password, timeout
        self.sock: socket.socket | None = None
        self._id = 0

    def connect(self) -> "Rcon":
        self.sock = socket.create_connection((self.host, self.port), self.timeout)
        self.sock.settimeout(self.timeout)
        self._send(1, SERVERDATA_AUTH, self.password)
        while True:
            pid, typ, _ = self._recv()
            if typ == SERVERDATA_AUTH_RESPONSE:
                if pid == -1:
                    raise RconError("rcon authentication failed")
                return self

    def command(self, cmd: str) -> str:
        if self.sock is None:
            self.connect()
        self._id += 1
        self._send(self._id, SERVERDATA_EXECCOMMAND, cmd)
        out = []
        while True:
            try:
                pid, typ, body = self._recv()
            except (TimeoutError, socket.timeout):
                break
            if typ == SERVERDATA_RESPONSE_VALUE and pid == self._id:
                out.append(body)
                break
            if typ == SERVERDATA_AUTH_RESPONSE:  # keep-alive artefact
                continue
        return "\n".join(out)

    def _send(self, pid: int, typ: int, payload: str) -> None:
        body = payload.encode("utf-8") + b"\x00\x00"
        self.sock.sendall(struct.pack("<iii", 8 + len(body), pid, typ) + body)

    def _recv(self):
        hdr = self._read_exact(4)
        (ln,) = struct.unpack("<i", hdr)
        rest = self._read_exact(ln)
        pid, typ = struct.unpack("<ii", rest[:8])
        return pid, typ, rest[8:-2].decode("utf-8", "replace")

    def _read_exact(self, n: int) -> bytes:
        buf = bytearray()
        while len(buf) < n:
            chunk = self.sock.recv(n - len(buf))
            if not chunk:
                raise RconError("rcon connection closed")
            buf += chunk
        return bytes(buf)

    def close(self) -> None:
        if self.sock:
            try:
                self.sock.close()
            except OSError:
                pass
            self.sock = None

    def __enter__(self) -> "Rcon":
        return self.connect()

    def __exit__(self, *exc) -> None:
        self.close()
