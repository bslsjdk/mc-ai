"""Packet pump: owns the transport, the protocol state and the inbound queue."""

from __future__ import annotations

import asyncio
import logging
import time
from collections import deque
from dataclasses import dataclass, field

from ..protocol.buffer import ProtocolError, Reader
from ..protocol.schema import ProtocolSchema
from .transport import Transport, open_transport

log = logging.getLogger("mcagent.net")


@dataclass
class Packet:
    state: str
    name: str
    packet_id: int
    data: dict = field(default_factory=dict)
    raw: bytes = b""
    at: float = field(default_factory=time.time)

    def __getitem__(self, key):
        return self.data[key]

    def get(self, key, default=None):
        return self.data.get(key, default)


class Connection:
    """One Minecraft Java protocol connection, driven by a JSON schema."""

    def __init__(
        self,
        schema: ProtocolSchema,
        host: str = "127.0.0.1",
        port: int = 25565,
        *,
        compression: bool = True,
        queue_size: int = 100_000,
    ):
        self.schema = schema
        self.protocol_version = schema.version_number
        self.host = host
        self.port = port
        self.allow_compression = compression
        self.state = "handshaking"
        self.transport: Transport | None = None
        self.incoming: asyncio.Queue[Packet] = asyncio.Queue(maxsize=queue_size)
        self.stashed: deque[Packet] = deque(maxlen=1000)
        self.stats = {"rx": 0, "tx": 0, "rx_bytes": 0, "tx_bytes": 0, "decode_errors": 0}
        self.decode_errors: list[str] = []
        self.closed = False
        self.close_reason: str | None = None
        self._reader_task: asyncio.Task | None = None
        # Hooks filled in by the Bot (registries and mod channels).
        self.on_registry = lambda data: None
        self.on_custom_payload = lambda pkt, state: None
        self._last_rx = time.time()

    # -- lifecycle ---------------------------------------------------------
    async def connect(self, timeout: float = 10.0) -> None:
        self.transport = await open_transport(self.host, self.port, timeout=timeout)
        self._reader_task = asyncio.create_task(self._read_loop(), name="mc-reader")

    async def close(self) -> None:
        self.closed = True
        if self.transport:
            await self.transport.close()
        if self._reader_task:
            self._reader_task.cancel()
            try:
                await self._reader_task
            except (asyncio.CancelledError, Exception):
                pass

    async def wait_closed(self) -> None:
        while not self.closed:
            await asyncio.sleep(0.2)

    # -- sending -----------------------------------------------------------
    def set_state(self, state: str) -> None:
        self.state = state
        log.debug("protocol state -> %s", state)

    async def send(self, name: str, payload: dict | None = None, state: str | None = None) -> None:
        if self.transport is None:
            raise ConnectionError("not connected")
        schema = self.schema.state(state or self.state, "toServer")
        pid, body = schema.encode(name, payload or {})
        w = _writer()
        w.varint(pid)
        w.write(body)
        frame = w.getvalue()
        self.stats["tx"] += 1
        self.stats["tx_bytes"] += len(frame)
        await self.transport.send(frame)

    async def send_raw(self, pid: int, body: bytes, state: str | None = None) -> None:
        """Escape hatch for packets the current schema does not describe (mods)."""
        if self.transport is None:
            raise ConnectionError("not connected")
        w = _writer()
        w.varint(pid)
        w.write(body)
        await self.transport.send(w.getvalue())

    def set_compression(self, threshold: int) -> None:
        if self.transport:
            self.transport.set_compression(threshold if self.allow_compression else None)

    def set_encryption(self, cipher) -> None:
        if self.transport:
            self.transport.set_encryption(cipher.encrypt, cipher.decrypt)

    # -- receiving ---------------------------------------------------------
    async def _read_loop(self) -> None:
        assert self.transport is not None
        try:
            async for payload in self.transport.read_packets():
                self._last_rx = time.time()
                self.stats["rx_bytes"] += len(payload)
                self._dispatch(payload)
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # pragma: no cover - network dependent
            self.close_reason = f"read loop error: {exc}"
            log.warning("read loop stopped: %s", exc)
        finally:
            self.closed = True
            self._put_raw("__connection_closed__", b"")

    def _dispatch(self, payload: bytes) -> None:
        r = Reader(payload)
        try:
            pid = r.varint()
        except ProtocolError as exc:
            self._record_error(f"bad packet header: {exc}", payload)
            return
        body = payload[r.pos :]
        schema = self.schema.state(self.state, "toClient")
        try:
            name, data = schema.decode(pid, body)
        except ProtocolError as exc:
            name = f"raw:0x{pid:x}"
            data = {}
            self._record_error(f"{self.state}/0x{pid:x}: {exc}", body)
        except Exception as exc:  # malformed input must not kill the loop
            name = f"raw:0x{pid:x}"
            data = {}
            self._record_error(f"{self.state}/0x{pid:x}: {type(exc).__name__}: {exc}", body)
        self.stats["rx"] += 1
        if name == "compress" and self.state == "login":
            # Switch framing *here*, not in the login coroutine: the server often
            # puts compression_begin and login_success in the same TCP segment, so
            # a queue-based handoff would decode the second frame uncompressed.
            try:
                self.set_compression(int(data["threshold"]))
            except (KeyError, TypeError, ValueError):
                self._record_error(f"bad compress payload {data!r}", body)
        self._put(Packet(self.state, name, pid, data, body))

    def _put(self, pkt: Packet) -> None:
        try:
            self.incoming.put_nowait(pkt)
        except asyncio.QueueFull:  # pragma: no cover - only under abuse
            log.warning("inbound queue full, dropping %s", pkt.name)

    def _put_raw(self, name: str, body: bytes) -> None:
        self._put(Packet(self.state, name, -1, {}, body))

    def _record_error(self, message: str, body: bytes) -> None:
        self.stats["decode_errors"] += 1
        entry = f"{message} ({len(body)} bytes)"
        if len(self.decode_errors) < 200:
            self.decode_errors.append(entry)
        log.debug("decode error: %s", entry)

    async def recv(self, timeout: float | None = None) -> Packet:
        if self.stashed:
            return self.stashed.popleft()
        if timeout is None:
            return await self.incoming.get()
        return await asyncio.wait_for(self.incoming.get(), timeout=timeout)

    async def expect(self, *names: str, timeout: float = 15.0) -> Packet:
        """Wait for one of ``names``, holding anything that arrives first aside.

        Non-matching packets are parked in a local list rather than pushed back
        through :meth:`recv` while we scan: doing that would make ``recv`` hand
        the same packet back forever and the inbound queue would never drain.
        """
        deadline = time.time() + timeout
        skipped: list[Packet] = []
        try:
            while True:
                remaining = deadline - time.time()
                if remaining <= 0:
                    raise TimeoutError(f"timed out waiting for {names}")
                if self.stashed:
                    pkt = self.stashed.popleft()
                else:
                    pkt = await asyncio.wait_for(self.incoming.get(), timeout=remaining)
                if pkt.name in names:
                    return pkt
                if pkt.name == "__connection_closed__":
                    raise ConnectionError(self.close_reason or "connection closed")
                skipped.append(pkt)
        finally:
            self.stashed.extendleft(reversed(skipped))

    def drain_stashed(self) -> list[Packet]:
        out = list(self.stashed)
        self.stashed.clear()
        return out


def _writer():
    from ..protocol.buffer import Writer

    return Writer()
