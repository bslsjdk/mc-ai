"""Network NBT, as used by Minecraft Java >= 1.20.5.

Everything is big-endian (Java ``DataOutput``); the difference from file NBT is
that an *anonymous* root tag carries no name -- one type byte, then payload.
String lengths are the usual u16 big-endian modified UTF-8 framing.


Values are plain Python types:
  dict -> TAG_Compound, list -> TAG_List, (tag, list) -> typed array,
  bytes -> TAG_ByteArray, numpy-free scalars for the rest.

A decoded compound root is returned directly (the network root tag is an
unnamed TAG_Compound), matching the semantics of ``anonymousNbt``.
"""

from __future__ import annotations

import struct

from .buffer import ProtocolError, Reader, Writer

T_END, T_BYTE, T_SHORT, T_INT, T_LONG, T_FLOAT, T_DOUBLE, T_BYTE_ARRAY = 0, 1, 2, 3, 4, 5, 6, 7
T_STRING, T_LIST, T_COMPOUND, T_INT_ARRAY, T_LONG_ARRAY = 8, 9, 10, 11, 12


class Tag:
    """Wrapper so that round-tripping typed arrays keeps its element type."""

    def __init__(self, tag_type: int, value: list):
        self.tag_type = tag_type
        self.value = value

    def __repr__(self) -> str:  # pragma: no cover - debug aid
        return f"Tag({self.tag_type}, {self.value!r})"


def _read_string(r: Reader) -> str:
    """Tag names and TAG_String payloads use Java's big-endian modified UTF-8."""
    (n,) = struct.unpack(">H", r.read(2))
    return r.read(n).decode("utf-8", "replace")


def _write_string(w: Writer, s: str) -> None:
    b = s.encode("utf-8")
    w.write(struct.pack(">H", len(b)))
    w.write(b)


def _read_payload(r: Reader, tag_type: int):
    if tag_type == T_BYTE:
        return struct.unpack(">b", r.read(1))[0]
    if tag_type == T_SHORT:
        return struct.unpack(">h", r.read(2))[0]
    if tag_type == T_INT:
        return struct.unpack(">i", r.read(4))[0]
    if tag_type == T_LONG:
        return struct.unpack(">q", r.read(8))[0]
    if tag_type == T_FLOAT:
        return struct.unpack(">f", r.read(4))[0]
    if tag_type == T_DOUBLE:
        return struct.unpack(">d", r.read(8))[0]
    if tag_type == T_BYTE_ARRAY:
        (n,) = struct.unpack(">i", r.read(4))
        return r.read(n)
    if tag_type == T_STRING:
        return _read_string(r)
    if tag_type == T_LIST:
        inner = r.read(1)[0]
        (n,) = struct.unpack(">i", r.read(4))
        if n == 0:
            return []
        if inner == T_END:
            raise ProtocolError("list of TAG_End")
        return [_read_payload(r, inner) for _ in range(n)]
    if tag_type == T_COMPOUND:
        out = {}
        while True:
            t = r.read(1)[0]
            if t == T_END:
                return out
            name = _read_string(r)
            out[name] = _read_payload(r, t)
    if tag_type == T_INT_ARRAY:
        (n,) = struct.unpack(">i", r.read(4))
        return list(struct.unpack(f">{n}i", r.read(4 * n))) if n else []
    if tag_type == T_LONG_ARRAY:
        (n,) = struct.unpack(">i", r.read(4))
        return list(struct.unpack(f">{n}q", r.read(8 * n))) if n else []
    raise ProtocolError(f"unknown NBT tag type {tag_type}")


def _write_payload(w: Writer, value, tag_type: int | None = None) -> int:
    if isinstance(value, Tag):
        for v in value.value:
            _write_payload(w, v, value.tag_type)
        return value.tag_type
    if isinstance(value, bool):
        w.write(struct.pack(">b", 1 if value else 0))
        return T_BYTE
    if isinstance(value, int):
        w.write(struct.pack(">i", value))
        return T_INT
    if isinstance(value, float):
        w.write(struct.pack(">d", value))
        return T_DOUBLE
    if isinstance(value, str):
        _write_string(w, value)
        return T_STRING
    if isinstance(value, (bytes, bytearray)):
        w.write(struct.pack(">i", len(value)))
        w.write(bytes(value))
        return T_BYTE_ARRAY
    if isinstance(value, dict):
        for k, v in value.items():
            t = _write_tag(w, k, v)
            w.write(struct.pack(">b", t))
            _write_string(w, k)
            _write_payload(w, v, t)
        w.write(b"\x00")
        return T_COMPOUND
    if isinstance(value, (list, tuple)):
        if not value:
            w.write(struct.pack(">bi", T_END, 0))
            return T_LIST
        inner = _guess_type(value[0])
        w.write(struct.pack(">bi", inner, len(value)))
        for v in value:
            _write_payload(w, v, inner)
        return T_LIST
    raise ProtocolError(f"cannot encode NBT value {type(value)}")


def _write_tag(w: Writer, key: str, value) -> int:
    return _guess_type(value)


def _guess_type(value) -> int:
    if isinstance(value, Tag):
        return value.tag_type
    if isinstance(value, bool):
        return T_BYTE
    if isinstance(value, int):
        return T_INT
    if isinstance(value, float):
        return T_DOUBLE
    if isinstance(value, str):
        return T_STRING
    if isinstance(value, (bytes, bytearray)):
        return T_BYTE_ARRAY
    if isinstance(value, dict):
        return T_COMPOUND
    if isinstance(value, (list, tuple)):
        return T_LIST
    raise ProtocolError(f"unsupported NBT value {type(value)!r}")


def write_named(w: Writer, name: str, value, tag_type: int | None = None) -> None:
    t = tag_type or _guess_type(value)
    w.write(struct.pack(">b", t))
    _write_string(w, name)
    _write_payload(w, value, t)


def read_anonymous(data: bytes):
    """Read a root compound (network ``anonymousNbt``)."""
    return read_anonymous_from(Reader(data))


def read_anonymous_from(r: Reader):
    """1.20.2+ network NBT: an unnamed root is just a type byte and a payload."""
    t = r.read(1)[0]
    if t == T_END:
        return None
    return _read_payload(r, t)


def read_optional_from(r: Reader):
    """``anonOptionalNbt`` read straight from the stream."""
    if r.read(1)[0] == 0:
        return None
    return read_anonymous_from(r)


def write_anonymous_to(w: Writer, value) -> None:
    if value is None:
        w.write(b"\x00")
        return
    t = _guess_type(value)
    w.write(struct.pack(">b", t))
    _write_payload(w, value, t)


def write_optional_to(w: Writer, value) -> None:
    if value is None:
        w.write(b"\x00")
        return
    w.write(b"\x01")
    write_anonymous_to(w, value)


def write_anonymous(value) -> bytes:
    w = Writer()
    write_anonymous_to(w, value)
    return w.getvalue()


def read_optional_anonymous(data: bytes):
    """``anonOptionalNbt``: one presence byte followed by an unnamed root tag."""
    return read_optional_from(Reader(data))


def write_optional_anonymous(value) -> bytes:
    w = Writer()
    write_optional_to(w, value)
    return w.getvalue()


def read_full(data: bytes):
    """Read a named root tag (classic file NBT layout, little-endian here)."""
    r = Reader(data)
    t = r.read(1)[0]
    if t == T_END:
        return None, None
    name = _read_string(r)
    return name, _read_payload(r, t)
