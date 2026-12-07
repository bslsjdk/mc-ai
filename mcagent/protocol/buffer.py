"""Byte primitives for the Minecraft Java wire format.

All multi-byte numbers are big-endian except NBT (see nbt.py) and the
chunk data arrays, which are handled by their own codecs.
"""

from __future__ import annotations

import struct


class ProtocolError(Exception):
    """Raised when a packet cannot be decoded from the wire."""


class Reader:
    __slots__ = ("data", "pos")

    def __init__(self, data: bytes, pos: int = 0):
        self.data = data
        self.pos = pos

    # -- raw ---------------------------------------------------------------
    def remaining(self) -> int:
        return len(self.data) - self.pos

    def read(self, n: int) -> bytes:
        if n < 0 or self.pos + n > len(self.data):
            raise ProtocolError(
                f"read out of bounds: want {n} at {self.pos}, have {len(self.data)}"
            )
        out = self.data[self.pos : self.pos + n]
        self.pos += n
        return out

    def rest(self) -> bytes:
        out = self.data[self.pos :]
        self.pos = len(self.data)
        return out

    # -- fixed width -------------------------------------------------------
    def u8(self) -> int:
        return self.read(1)[0]

    def i8(self) -> int:
        return struct.unpack(">b", self.read(1))[0]

    def u16(self) -> int:
        return struct.unpack(">H", self.read(2))[0]

    def i16(self) -> int:
        return struct.unpack(">h", self.read(2))[0]

    def u32(self) -> int:
        return struct.unpack(">I", self.read(4))[0]

    def i32(self) -> int:
        return struct.unpack(">i", self.read(4))[0]

    def u64(self) -> int:
        return struct.unpack(">Q", self.read(8))[0]

    def i64(self) -> int:
        return struct.unpack(">q", self.read(8))[0]

    def f32(self) -> float:
        return struct.unpack(">f", self.read(4))[0]

    def f64(self) -> float:
        return struct.unpack(">d", self.read(8))[0]

    def varlong(self) -> int:
        value = 0
        for i in range(10):
            b = self.u8()
            value |= (b & 0x7F) << (i * 7)
            if not b & 0x80:
                if value >= 1 << 63:
                    value -= 1 << 64
                return value
        raise ProtocolError("varlong too long")

    def varint(self) -> int:
        value = 0
        for i in range(5):
            b = self.u8()
            value |= (b & 0x7F) << (i * 7)
            if not b & 0x80:
                if value >= 1 << 31:
                    value -= 1 << 32
                return value
        raise ProtocolError("varint too long")


class Writer:
    __slots__ = ("buf",)

    def __init__(self) -> None:
        self.buf = bytearray()

    def getvalue(self) -> bytes:
        return bytes(self.buf)

    def write(self, data: bytes) -> None:
        self.buf += data

    def u8(self, v: int) -> None:
        self.buf.append(v & 0xFF)

    def i8(self, v: int) -> None:
        self.buf += struct.pack(">b", v)

    def u16(self, v: int) -> None:
        self.buf += struct.pack(">H", v)

    def i16(self, v: int) -> None:
        self.buf += struct.pack(">h", v)

    def u32(self, v: int) -> None:
        self.buf += struct.pack(">I", v)

    def i32(self, v: int) -> None:
        self.buf += struct.pack(">i", v)

    def u64(self, v: int) -> None:
        self.buf += struct.pack(">Q", v)

    def i64(self, v: int) -> None:
        self.buf += struct.pack(">q", v)

    def f32(self, v: float) -> None:
        self.buf += struct.pack(">f", v)

    def f64(self, v: float) -> None:
        self.buf += struct.pack(">d", v)

    def varint(self, v: int) -> None:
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
                break
        self.buf += out

    def varlong(self, v: int) -> None:
        if v < 0:
            v &= 0xFFFFFFFFFFFFFFFF
        out = bytearray()
        while True:
            part = v & 0x7F
            v >>= 7
            if v:
                out.append(part | 0x80)
            else:
                out.append(part)
                break
        self.buf += out


def encode_varint(v: int) -> bytes:
    w = Writer()
    w.varint(v)
    return w.getvalue()
