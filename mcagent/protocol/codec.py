"""Schema-driven value codec for the Minecraft Java protocol.

The Minecraft protocol is described by a small type DSL (the same one used by
``minecraft-data``'s ``protocol.json``): a type is either a name referring to a
definition, or a ``[kind, args]`` pair.  Instead of generating per-version
parsers, this module *interprets* that description directly, which makes a new
game version -- or a mod-added packet -- a data problem rather than a code
problem.

Values map onto plain Python types:

  primitives          int / float / bool
  string, pstring     str
  buffer, ByteArray   bytes
  container           dict (field name -> value)
  array               list
  option              value or None
  mapper              str (the mapped name)
  bitflags            dict (flag name -> bool)
  bitfield            dict (field name -> int)
  anonymousNbt        dict / list / scalar
  position            dict {"x", "y", "z"}
"""

from __future__ import annotations

import uuid as _uuid

from . import nbt
from .buffer import ProtocolError, Reader, Writer

PRIMITIVES = {
    "i8": (">b", 1),
    "u8": (">B", 1),
    "i16": (">h", 2),
    "u16": (">H", 2),
    "i32": (">i", 4),
    "u32": (">I", 4),
    "i64": (">q", 8),
    "u64": (">Q", 8),
    "f32": (">f", 4),
    "f64": (">d", 8),
}

# Kinds that are structural: they are interpreted even if a definition exists.
STRUCTURAL = {
    "varint",
    "varlong",
    "bool",
    "string",
    "pstring",
    "buffer",
    "restBuffer",
    "ByteArray",
    "UUID",
    "void",
    "array",
    "container",
    "switch",
    "mapper",
    "option",
    "bitflags",
    "bitfield",
    "entityMetadataLoop",
    "topBitSetTerminatedArray",
    "anonymousNbt",
    "anonOptionalNbt",
    "registryEntryHolder",
    "registryEntryHolderSet",
    "native",
}


def switch_key(value) -> str:
    """Normalise a runtime value into a ``switch`` mapping key.

    The reference JS implementation compares ``String(value)``, so booleans
    become ``"true"``/``"false"`` rather than Python's ``"True"``.
    """
    if isinstance(value, bool):
        return "true" if value else "false"
    if value is None:
        return "null"
    return str(value)


def normalise_mappings(mappings: dict) -> dict:
    """``{"0x00": "name"}`` -> ``{0: "name"}`` keeping insertion order."""
    out = {}
    for k, v in mappings.items():
        try:
            out[int(k, 0)] = v
        except ValueError:
            out[k] = v
    return out


def _fixed_count(args) -> int | None:
    """Byte length a ``buffer``/``ByteArray`` must occupy, if the schema fixes it.

    ``{"count": 256}`` means "exactly 256 bytes, no length prefix" -- the shape
    used by chat signatures and the 3-byte acknowledged counter. A string count
    is a scope path and therefore only known while decoding.
    """
    if isinstance(args, dict):
        c = args.get("count")
        if isinstance(c, int) and not isinstance(c, bool):
            return c
    return None


class Scope:
    """Field-name lookup stack used by ``compareTo`` / ``count`` paths."""

    __slots__ = ("frames",)

    def __init__(self):
        self.frames: list[dict] = [{}]

    def push(self, frame: dict) -> None:
        self.frames.append(frame)

    def pop(self) -> None:
        if len(self.frames) > 1:
            self.frames.pop()

    def resolve(self, path: str):
        tokens = path.split("/")
        i = 0
        depth = len(self.frames) - 1
        while i < len(tokens) and tokens[i] == "..":
            depth -= 1
            i += 1
        if i < len(tokens) and tokens[i] == "":  # absolute path
            depth = 0
            i += 1
        if depth < 0 or i >= len(tokens):
            return None
        frame = self.frames[depth]
        value = frame.get(tokens[i]) if isinstance(frame, dict) else None
        i += 1
        while i < len(tokens):
            if isinstance(value, dict) and tokens[i] in value:
                value = value[tokens[i]]
            elif isinstance(value, list) and tokens[i].isdigit():
                idx = int(tokens[i])
                value = value[idx] if idx < len(value) else None
            else:
                return None
            i += 1
        return value


class Codec:
    """Encode/decode values according to a merged type-definition table."""

    def __init__(self, defs: dict, registry_names: dict | None = None):
        self.defs = defs
        # registry name -> list of ids, used to turn holder ints into names
        self.registries = registry_names or {}

    # -- type resolution ---------------------------------------------------
    def resolve(self, t):
        steps = 0
        while isinstance(t, str):
            steps += 1
            if steps > 64:
                raise ProtocolError(f"recursive type alias: {t}")
            if t in STRUCTURAL:
                return t, None
            d = self.defs.get(t)
            if d is None or d == "native":
                return t, None
            t = d
        if isinstance(t, (list, tuple)) and len(t) in (1, 2):
            kind = t[0]
            args = t[1] if len(t) == 2 else None
            if isinstance(kind, str) and kind not in STRUCTURAL:
                d = self.defs.get(kind)
                if d is not None and d != "native":
                    return self.resolve([kind, args] if args is not None else kind)
            return kind, args
        if isinstance(t, dict):
            raise ProtocolError(f"unsupported type shape {t!r}")
        raise ProtocolError(f"unsupported type {t!r}")

    # -- decode ------------------------------------------------------------
    def decode(self, r: Reader, t, scope: Scope):
        kind, args = self.resolve(t)
        m = getattr(self, "_dec_" + kind, None)
        if m is None:
            raise ProtocolError(f"no decoder for type {kind!r}")
        return m(r, args, scope)

    def _dec_void(self, r, args, scope):
        return None

    def _dec_varint(self, r, args, scope):
        return r.varint()

    def _dec_varlong(self, r, args, scope):
        return r.varlong()

    def _dec_optvarint(self, r, args, scope):
        return r.varint()

    def _dec_bool(self, r, args, scope):
        return r.read(1)[0] != 0

    def _dec_i8(self, r, args, scope):
        return r.i8()

    def _dec_u8(self, r, args, scope):
        return r.u8()

    def _dec_i16(self, r, args, scope):
        return r.i16()

    def _dec_u16(self, r, args, scope):
        return r.u16()

    def _dec_i32(self, r, args, scope):
        return r.i32()

    def _dec_u32(self, r, args, scope):
        return r.u32()

    def _dec_i64(self, r, args, scope):
        return r.i64()

    def _dec_u64(self, r, args, scope):
        return r.u64()

    def _dec_f32(self, r, args, scope):
        return r.f32()

    def _dec_f64(self, r, args, scope):
        return r.f64()

    def _dec_string(self, r, args, scope):
        return self._dec_pstring(r, args or {"countType": "varint"}, scope)

    def _dec_pstring(self, r, args, scope):
        n = self._count(r, args, scope, default_count_type="varint")
        return r.read(n).decode("utf-8", "replace")

    def _dec_UUID(self, r, args, scope):
        raw = r.read(16)
        return str(_uuid.UUID(bytes=raw))

    def _dec_buffer(self, r, args, scope):
        n = self._count(r, args, scope, default_count_type=None)
        return r.rest() if n is None else r.read(n)

    def _dec_ByteArray(self, r, args, scope):
        n = self._count(r, args, scope, default_count_type="varint")
        return r.read(n)

    def _dec_restBuffer(self, r, args, scope):
        return r.rest()

    def _dec_array(self, r, args, scope):
        count = self._count(r, args, scope, default_count_type="varint")
        inner = args.get("type", "u8") if isinstance(args, dict) else "u8"
        out = []
        for _ in range(count):
            out.append(self.decode(r, inner, scope))
        return out

    def _dec_container(self, r, args, scope):
        fields = args if isinstance(args, list) else []
        frame: dict = {}
        scope.push(frame)
        for f in fields:
            name = f.get("name")
            value = self.decode(r, f["type"], scope)
            if name:
                frame[name] = value
            elif isinstance(value, dict):
                # ``{"anon": true}`` sub-containers inline their fields here.
                frame.update(value)
        scope.pop()
        return frame

    def _dec_switch(self, r, args, scope):
        compareTo = args.get("compareTo")
        value = scope.resolve(compareTo) if isinstance(compareTo, str) else compareTo
        case = args.get("fields", {}).get(switch_key(value))
        if case is None:
            case = args.get("default", "void")
        return self.decode(r, case, scope)

    def _dec_mapper(self, r, args, scope):
        raw = self.decode(r, args.get("type", "varint"), scope)
        mappings = normalise_mappings(args.get("mappings", {}))
        if isinstance(raw, int) or isinstance(raw, bool):
            return mappings.get(int(raw), raw)
        return mappings.get(raw, raw)

    def _dec_option(self, r, args, scope):
        if r.read(1)[0] == 0:
            return None
        return self.decode(r, args, scope)

    def _dec_bitflags(self, r, args, scope):
        value = self.decode(r, args.get("type", "u8"), scope)
        flags = args.get("flags", [])
        out = {}
        for i, name in enumerate(flags):
            key = name["name"] if isinstance(name, dict) else name
            out[key] = bool(value & (1 << i))
        return out

    def _dec_bitfield(self, r, args, scope):
        fields = args if isinstance(args, list) else []
        total = sum(int(f.get("size", 0)) for f in fields)
        nbytes = max(1, (total + 7) // 8)
        raw = int.from_bytes(r.read(nbytes), "big")
        out = {}
        offset = total
        for f in fields:
            size = int(f["size"])
            offset -= size
            v = (raw >> offset) & ((1 << size) - 1)
            if f.get("signed", True) and v & (1 << (size - 1)):
                v -= 1 << size
            out[f["name"]] = v
        return out

    def _dec_anonymousNbt(self, r, args, scope):
        return nbt.read_anonymous_from(r)

    def _dec_anonOptionalNbt(self, r, args, scope):
        return nbt.read_optional_from(r)

    def _dec_registryEntryHolder(self, r, args, scope):
        v = r.varint()
        if v == 0:
            return None
        if v & 1:
            return {"tag": v >> 1}
        return (v - 2) >> 1

    def _dec_registryEntryHolderSet(self, r, args, scope):
        first = r.varint()
        if first != 0:
            return {"single": first - 2}
        n = r.varint()
        if n == 1:
            return {"single": r.varint()}
        values = [r.varint() for _ in range(n)]
        empty = r.varint()
        return {"values": values, "empty": empty}

    def _dec_entityMetadataLoop(self, r, args, scope):
        end_val = int(args.get("endVal", 255))
        inner = args.get("type")
        out = []
        while True:
            key = r.u8()
            if key == end_val:
                break
            frame = self._decode_seeded(r, inner, scope, {"key": key})
            out.append(frame)
        return out

    def _dec_topBitSetTerminatedArray(self, r, args, scope):
        inner = args.get("type")
        out = []
        while True:
            b = r.u8()
            if b == 0 or b == 0xFF:
                break
            slot = (b & 0x7F) - 1
            frame = self._decode_seeded(r, inner, scope, {"slot": slot})
            out.append(frame)
            if b & 0x80:
                break
        return out

    def _decode_seeded(self, r, type_ref, scope, seeds: dict):
        """Decode a container whose leading fields were consumed by a header byte."""
        kind, args = self.resolve(type_ref)
        if kind != "container":
            raise ProtocolError(f"expected container, got {kind}")
        frame = dict(seeds)
        scope.push(frame)
        try:
            for f in args or []:
                name = f.get("name")
                if name in seeds:
                    continue
                value = self.decode(r, f["type"], scope)
                if name:
                    frame[name] = value
        finally:
            scope.pop()
        return frame

    # -- encode ------------------------------------------------------------
    def encode(self, w: Writer, t, value, scope: Scope | None = None) -> None:
        scope = scope or Scope()
        kind, args = self.resolve(t)
        m = getattr(self, "_enc_" + kind, None)
        if m is None:
            raise ProtocolError(f"no encoder for type {kind!r}")
        m(w, args, value, scope)

    def encode_packet(self, w: Writer, fields: list, payload: dict) -> None:
        scope = Scope()
        scope.push(payload)
        for f in fields:
            self.encode(w, f["type"], payload.get(f.get("name")), scope)

    def _enc_void(self, w, args, value, scope):
        return

    def _enc_varint(self, w, args, value, scope):
        w.varint(int(value or 0))

    def _enc_varlong(self, w, args, value, scope):
        w.varlong(int(value or 0))

    def _enc_optvarint(self, w, args, value, scope):
        w.varint(int(value or 0))

    def _enc_bool(self, w, args, value, scope):
        w.write(b"\x01" if value else b"\x00")

    def _enc_i8(self, w, args, value, scope):
        w.i8(int(value or 0))

    def _enc_u8(self, w, args, value, scope):
        w.u8(int(value or 0))

    def _enc_i16(self, w, args, value, scope):
        w.i16(int(value or 0))

    def _enc_u16(self, w, args, value, scope):
        w.u16(int(value or 0))

    def _enc_i32(self, w, args, value, scope):
        w.i32(int(value or 0))

    def _enc_u32(self, w, args, value, scope):
        w.u32(int(value or 0))

    def _enc_i64(self, w, args, value, scope):
        w.i64(int(value or 0))

    def _enc_u64(self, w, args, value, scope):
        w.u64(int(value or 0))

    def _enc_f32(self, w, args, value, scope):
        w.f32(float(value or 0.0))

    def _enc_f64(self, w, args, value, scope):
        w.f64(float(value or 0.0))

    def _enc_string(self, w, args, value, scope):
        self._enc_pstring(w, args or {"countType": "varint"}, value, scope)

    def _enc_pstring(self, w, args, value, scope):
        b = (value or "").encode("utf-8")
        self._write_count(w, args, len(b), scope)
        w.write(b)

    def _enc_UUID(self, w, args, value, scope):
        if isinstance(value, str):
            value = _uuid.UUID(value)
        if isinstance(value, _uuid.UUID):
            w.write(value.bytes)
        else:
            w.write(bytes(value)[:16].ljust(16, b"\x00"))

    def _enc_buffer(self, w, args, value, scope):
        b = bytes(value or b"")
        fixed = _fixed_count(args)
        if fixed is None:
            self._write_count(w, args, len(b), scope)
        else:  # the schema says exactly this many bytes: pad or truncate
            b = b[:fixed].ljust(fixed, b"\x00")
        w.write(b)

    def _enc_ByteArray(self, w, args, value, scope):
        b = bytes(value or b"")
        fixed = _fixed_count(args)
        if fixed is None:
            self._write_count(w, args, len(b), scope)
        else:
            b = b[:fixed].ljust(fixed, b"\x00")
        w.write(b)

    def _enc_restBuffer(self, w, args, value, scope):
        w.write(bytes(value or b""))

    def _enc_array(self, w, args, value, scope):
        items = list(value or [])
        inner = args.get("type", "u8") if isinstance(args, dict) else "u8"
        fixed = isinstance(args, dict) and "count" in args
        if not fixed:
            self._write_count(w, args, len(items), scope)
        for v in items:
            self.encode(w, inner, v, scope)

    def _enc_container(self, w, args, value, scope):
        frame = value or {}
        if not isinstance(frame, dict):
            raise ProtocolError(f"container expects dict, got {type(frame)}")
        scope.push(frame)
        try:
            for f in args or []:
                name = f.get("name")
                # Anonymous fields read/write straight through the parent frame.
                self.encode(w, f["type"], frame if name is None else frame.get(name), scope)
        finally:
            scope.pop()

    def _enc_switch(self, w, args, value, scope):
        compareTo = args.get("compareTo")
        resolved = scope.resolve(compareTo) if isinstance(compareTo, str) else compareTo
        key = switch_key(resolved)
        case = args.get("fields", {}).get(key)
        if case is None:
            case = args.get("default", "void")
        self.encode(w, case, value, scope)

    def _enc_mapper(self, w, args, value, scope):
        mappings = normalise_mappings(args.get("mappings", {}))
        base = args.get("type", "varint")
        if isinstance(value, str):
            reverse = {v: k for k, v in mappings.items()}
            if value in reverse:
                value = reverse[value]
            elif base in PRIMITIVES or base in ("varint", "varlong"):
                raise ProtocolError(f"unknown mapper value {value!r}")
        self.encode(w, base, value, scope)

    def _enc_option(self, w, args, value, scope):
        if value is None:
            w.write(b"\x00")
            return
        w.write(b"\x01")
        self.encode(w, args, value, scope)

    def _enc_bitflags(self, w, args, value, scope):
        flags = args.get("flags", [])
        bits = 0
        if isinstance(value, dict):
            for i, name in enumerate(flags):
                key = name["name"] if isinstance(name, dict) else name
                if value.get(key):
                    bits |= 1 << i
        elif isinstance(value, int):
            bits = value
        elif isinstance(value, (list, tuple, set)):
            names = {name["name"] if isinstance(name, dict) else name for name in flags}
            for v in value:
                if v in names:
                    idx = [n["name"] if isinstance(n, dict) else n for n in flags].index(v)
                    bits |= 1 << idx
        self.encode(w, args.get("type", "u8"), bits, scope)

    def _enc_bitfield(self, w, args, value, scope):
        fields = args or []
        total = sum(int(f.get("size", 0)) for f in fields)
        nbytes = max(1, (total + 7) // 8)
        raw = 0
        offset = total
        frame = value or {}
        if isinstance(frame, (list, tuple)):
            frame = {f["name"]: v for f, v in zip(fields, frame)}
        for f in fields:
            size = int(f["size"])
            offset -= size
            v = int(frame.get(f["name"], 0))
            if v < 0:
                v += 1 << size
            raw |= (v & ((1 << size) - 1)) << offset
        w.write(raw.to_bytes(nbytes, "big"))

    def _enc_anonymousNbt(self, w, args, value, scope):
        nbt.write_anonymous_to(w, value)

    def _enc_anonOptionalNbt(self, w, args, value, scope):
        nbt.write_optional_to(w, value)

    def _enc_registryEntryHolder(self, w, args, value, scope):
        if value is None:
            w.varint(0)
        elif isinstance(value, dict) and "tag" in value:
            w.varint((int(value["tag"]) << 1) | 1)
        else:
            w.varint((int(value) << 1) + 2)

    def _enc_registryEntryHolderSet(self, w, args, value, scope):
        if isinstance(value, dict) and "values" in value:
            w.varint(0)
            w.varint(len(value["values"]))
            for v in value["values"]:
                w.varint(int(v))
            w.varint(int(value.get("empty", 0)))
        elif isinstance(value, dict) and "single" in value:
            w.varint(int(value["single"]) + 2)
        elif isinstance(value, int):
            w.varint(value + 2)
        else:
            w.varint(0)
            w.varint(1)
            w.varint(0)

    def _enc_entityMetadataLoop(self, w, args, value, scope):
        inner = args.get("type")
        kind, fields = self.resolve(inner)
        for entry in value or []:
            key = int(entry.get("key", 0))
            w.u8(key)
            self._encode_skipped(w, fields, entry, scope, {"key"})
        w.u8(int(args.get("endVal", 255)))

    def _enc_topBitSetTerminatedArray(self, w, args, value, scope):
        inner = args.get("type")
        kind, fields = self.resolve(inner)
        entries = list(value or [])
        for idx, entry in enumerate(entries):
            slot = int(entry.get("slot", 0))
            b = (slot + 1) & 0x7F
            if idx == len(entries) - 1:
                b |= 0x80
            w.u8(b)
            self._encode_skipped(w, fields, entry, scope, {"slot"})

    def _encode_skipped(self, w, fields, frame, scope, skip: set):
        scope.push(frame)
        try:
            for f in fields or []:
                if f.get("name") in skip:
                    continue
                self.encode(w, f["type"], (frame or {}).get(f.get("name")), scope)
        finally:
            scope.pop()

    # -- shared helpers ----------------------------------------------------
    def _count(self, r: Reader, args, scope, default_count_type):
        if isinstance(args, dict):
            if "count" in args:
                c = args["count"]
                if isinstance(c, str):
                    return int(scope.resolve(c) or 0)
                return int(c)
            if "countType" in args:
                return int(self.decode(r, args["countType"], scope))
        if default_count_type is None:
            return None
        return int(r.varint())

    def _write_count(self, w: Writer, args, n: int, scope) -> None:
        if isinstance(args, dict) and "count" in args:
            return  # length is implied by the schema
        ct = args.get("countType", "varint") if isinstance(args, dict) else "varint"
        self.encode(w, ct, n, scope)
