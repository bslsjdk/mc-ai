"""Length-prefixed framing, optional zlib compression and AES/CFB8 encryption."""

from __future__ import annotations

import asyncio
import zlib

from ..protocol.buffer import ProtocolError


class PacketDecoder:
    """Turns a byte stream into whole packet payloads (id varint included)."""

    def __init__(self):
        self.compression_threshold: int | None = None
        self.decrypt = None  # callable(bytes) -> bytes
        self._buf = bytearray()

    def feed(self, data: bytes) -> None:
        self._buf += data

    def packets(self):
        while True:
            length, consumed = _peek_varint(self._buf)
            if length is None:
                return
            if len(self._buf) < consumed + length:
                return
            raw = bytes(self._buf[consumed : consumed + length])
            del self._buf[: consumed + length]
            if self.decrypt is not None:
                raw = self.decrypt(raw)
            yield self._unwrap(raw)

    def _unwrap(self, raw: bytes) -> bytes:
        threshold = self.compression_threshold
        if threshold is None:
            return raw
        size, consumed = _peek_varint(raw)
        if size is None:
            raise ProtocolError("truncated compression header")
        body = raw[consumed:]
        return body if size == 0 else zlib.decompress(body)


def _peek_varint(buf: bytearray):
    """Return (value, bytes_consumed) or (None, 0) if more bytes are needed."""
    value = 0
    for i in range(5):
        if i >= len(buf):
            return None, 0
        b = buf[i]
        value |= (b & 0x7F) << (i * 7)
        if not b & 0x80:
            if value >= 1 << 31:
                value -= 1 << 32
            return value, i + 1
    raise ProtocolError("malformed varint length prefix")


def encode_frame(payload: bytes, threshold: int | None, encrypt=None) -> bytes:
    """payload = packet id varint + body; returns bytes ready for the socket."""
    data = payload
    if threshold is not None:
        if len(data) < threshold:
            data = b"\x00" + data
        else:
            z = bytearray()
            c = zlib.compressobj(5, zlib.DEFLATED, 15)
            z += c.compress(data)
            z += c.flush(zlib.Z_FINISH)
            data = _varint_bytes(len(data)) + bytes(z)
    out = _varint_bytes(len(data)) + data
    return encrypt(out) if encrypt is not None else out


def _varint_bytes(v: int) -> bytes:
    if v < 0:
        v &= 0xFFFFFFFF
    out = bytearray()
    while True:
        part = v & 0x7F
        v >>= 7
        if v:
            out.append(part | 0x80)
        else:
            out.append(part)
            return bytes(out)


class Transport:
    """asyncio stream wrapper with frame-level encode/decode state."""

    def __init__(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter):
        self.reader = reader
        self.writer = writer
        self.decoder = PacketDecoder()
        self.threshold: int | None = None
        self.encrypt = None
        self._write_lock = asyncio.Lock()
        self.closed = False

    def set_compression(self, threshold: int | None) -> None:
        self.threshold = threshold
        self.decoder.compression_threshold = threshold

    def set_encryption(self, encrypt, decrypt) -> None:
        self.encrypt = encrypt
        self.decoder.decrypt = decrypt

    async def send(self, payload: bytes) -> None:
        frame = encode_frame(payload, self.threshold, self.encrypt)
        async with self._write_lock:
            self.writer.write(frame)
            try:
                await self.writer.drain()
            except (ConnectionResetError, BrokenPipeError):
                self.closed = True

    async def read_packets(self):
        """Async generator yielding payloads as they arrive."""
        while not self.closed:
            try:
                chunk = await self.reader.read(65536)
            except (ConnectionResetError, asyncio.IncompleteReadError):
                break
            if not chunk:
                break
            self.decoder.feed(chunk)
            for payload in self.decoder.packets():
                yield payload

    async def close(self) -> None:
        self.closed = True
        try:
            self.writer.close()
            await asyncio.wait_for(self.writer.wait_closed(), timeout=1.0)
        except Exception:
            pass


async def open_transport(host: str, port: int, timeout: float = 10.0) -> Transport:
    reader, writer = await asyncio.wait_for(
        asyncio.open_connection(host, port), timeout=timeout
    )
    return Transport(reader, writer)
