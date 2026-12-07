"""Loads a ``protocol.json`` version description into packet registries.

Layout of the source file (minecraft-data)::

    {
      "types": { "<shared type name>": <definition> },
      "play": {
        "toClient": {"types": {..., "packet": ["container", [name, params]]}},
        "toServer": {...}
      }, ...
    }

The ``packet`` container carries both the packet-id -> name mapper and the
name -> payload-type switch, so a registry is derived entirely from it.

``overrides`` (see ``mcagent/data/overrides/*.json``) are layered on top.  They
are also the extension point used by the mod adapter: a mod's extra packets can
be injected without touching the vendored vanilla description.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass, field

from .buffer import ProtocolError, Reader, Writer
from .codec import Codec, Scope, normalise_mappings

DATA_ROOT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "data")
STATES = ("handshaking", "status", "login", "configuration", "play")
DIRECTIONS = ("toClient", "toServer")


@dataclass
class PacketDef:
    name: str
    packet_id: int
    type_name: str
    fields: list = field(default_factory=list)
    state: str = ""
    direction: str = ""


class StateSchema:
    def __init__(self, state: str, direction: str, types: dict):
        self.state = state
        self.direction = direction
        self.types = types
        self.codec = Codec(types)
        self.by_id: dict[int, PacketDef] = {}
        self.by_name: dict[str, PacketDef] = {}
        self._build()

    def _build(self) -> None:
        packet = self.types.get("packet")
        if not packet:
            return
        fields = packet[1]
        name_field = next((f for f in fields if f.get("name") == "name"), None)
        params_field = next((f for f in fields if f.get("name") == "params"), None)
        if not name_field or not params_field:
            return
        mappings = normalise_mappings(name_field["type"][1]["mappings"])
        switch = params_field["type"][1]
        type_of = dict(switch.get("fields", {}))
        default_type = switch.get("default", "void")
        for pid, pname in mappings.items():
            tname = type_of.get(pname, default_type)
            self._register(pname, int(pid), tname)

    def _register(self, name: str, pid: int, type_name: str) -> None:
        defn = self.types.get(type_name)
        if type_name == "void" or defn is None:
            fields: list = []
        elif isinstance(defn, list) and defn and defn[0] == "container":
            fields = defn[1] or []
        elif isinstance(defn, str):
            fields = self._alias_fields(defn)
        else:
            fields = []
        pdef = PacketDef(name=name, packet_id=pid, type_name=type_name, fields=fields,
                         state=self.state, direction=self.direction)
        if pid in self.by_id:
            old = self.by_id.pop(pid)
            self.by_name.pop(old.name, None)
        self.by_id[pid] = pdef
        self.by_name[name] = pdef

    def _alias_fields(self, type_name: str) -> list:
        target = self.types.get(type_name)
        if isinstance(target, str) and target != type_name:
            return self._alias_fields(target)
        if isinstance(target, list) and target and target[0] == "container":
            # Re-register the alias type so nested switches resolve.
            self.types.setdefault("__pkt_" + type_name, target)
            return target[1] or []
        return []

    def add_packet(self, name: str, pid: int, type_name: str = None, fields: list = None) -> None:
        if fields is not None:
            self.types[type_name or name] = ["container", fields]
        self._register(name, pid, type_name or name)

    def remove_packet(self, name: str) -> None:
        pdef = self.by_name.pop(name, None)
        if pdef:
            self.by_id.pop(pdef.packet_id, None)

    def decode(self, pid: int, payload: bytes):
        pdef = self.by_id.get(pid)
        if pdef is None:
            raise ProtocolError(f"unknown packet id 0x{pid:x} in {self.state}/{self.direction}")
        if not pdef.fields:
            return pdef.name, {}
        value: dict = {}
        r = Reader(payload)
        scope = Scope()
        scope.push(value)
        for f in pdef.fields:
            value[f["name"]] = self.codec.decode(r, f["type"], scope)
        return pdef.name, value

    def encode(self, name: str, payload: dict) -> tuple[int, bytes]:
        pdef = self.by_name.get(name)
        if pdef is None:
            raise ProtocolError(f"unknown packet {name!r} in {self.state}/{self.direction}")
        w = Writer()
        if pdef.fields:
            self.codec.encode_packet(w, pdef.fields, payload or {})
        return pdef.packet_id, w.getvalue()


def _replace_type(node, find: str, replacement):
    """Recursively swap every bare type-name equal to ``find``."""
    if isinstance(node, str):
        return replacement if node == find else node
    if isinstance(node, list):
        return [_replace_type(x, find, replacement) for x in node]
    if isinstance(node, dict):
        return {k: _replace_type(v, find, replacement) for k, v in node.items()}
    return node


def _patch_mapper(node, drop: list, shift: dict | None):
    """Rewrite ``{"mappings": {...}}`` nodes found anywhere inside ``node``.

    ``drop`` removes entries by mapped name; ``shift`` = {"min": int, "by": int}
    re-keys entries at or above ``min``.  Used where a vendored id table is
    offset from what the server actually sends.
    """
    if isinstance(node, list):
        return [_patch_mapper(x, drop, shift) for x in node]
    if not isinstance(node, dict):
        return node
    out = {}
    for key, value in node.items():
        if key == "mappings" and isinstance(value, dict):
            fixed = {}
            for raw_id, mapped in value.items():
                if mapped in drop:
                    continue
                ident = int(raw_id, 0)
                if shift and ident >= int(shift["min"]):
                    ident += int(shift["by"])
                fixed[str(ident)] = mapped
            out[key] = fixed
        else:
            out[key] = _patch_mapper(value, drop, shift)
    return out


class ProtocolSchema:
    def __init__(self, version: str, raw: dict, overrides: dict | None = None,
                 version_number: int = 767):
        self.version = version
        self.version_number = int(version_number)
        self.raw = raw
        self.states: dict[str, dict[str, StateSchema]] = {}
        overrides = overrides or {}
        for state in STATES:
            block = raw.get(state)
            if not block:
                continue
            self.states[state] = {}
            for direction in DIRECTIONS:
                sub = block.get(direction)
                if not sub:
                    continue
                types = dict(raw.get("types", {}))
                types.update(sub.get("types", {}))
                schema = StateSchema(state, direction, types)
                # top-level keys apply to every state, nested ones are scoped
                merged = dict(overrides)
                merged.update(overrides.get(state, {}).get(direction, {}))
                self._apply_override(schema, merged)
                self.states[state][direction] = schema

    def _apply_override(self, schema: StateSchema, ov: dict) -> None:
        rewrote = False
        for name, definition in (ov.get("types") or {}).items():
            schema.types[name] = definition
        for spec in (ov.get("replace_types") or []):
            names = spec.get("in") or list(schema.types)
            for name in names:
                if name in schema.types:
                    schema.types[name] = _replace_type(
                        schema.types[name], spec["find"], spec["with"])
            rewrote = True
        for spec in (ov.get("patch_mappers") or []):
            for name in (spec.get("in") or list(schema.types)):
                if name in schema.types:
                    schema.types[name] = _patch_mapper(schema.types[name],
                                                       spec.get("drop") or [],
                                                       spec.get("shift"))
            rewrote = True
        if rewrote:
            # PacketDef.fields aliases the definition lists captured at build
            # time, so re-register packets after any type rewrite.
            schema._build()
        for name, fields in (ov.get("fields") or {}).items():
            schema.types[name] = ["container", fields]
            pdef = schema.by_name.get(name)
            if pdef:
                pdef.fields = fields
        for old, new in (ov.get("rename") or {}).items():
            pdef = schema.by_name.pop(old, None)
            if pdef:
                pdef.name = new
                schema.by_name[new] = pdef
        for name in ov.get("remove") or []:
            schema.remove_packet(name)
        for key, spec in (ov.get("packets") or {}).items():
            pid = int(key, 0)
            schema.add_packet(spec["name"], pid, spec.get("type", spec["name"]), spec.get("fields"))

    def state(self, name: str, direction: str) -> StateSchema:
        try:
            return self.states[name][direction]
        except KeyError:
            raise ProtocolError(f"no schema for {name}/{direction}") from None

    def packet_name(self, state: str, direction: str, pid: int) -> str:
        s = self.states.get(state, {}).get(direction)
        if not s:
            return f"unknown:0x{pid:x}"
        pdef = s.by_id.get(pid)
        return pdef.name if pdef else f"unknown:0x{pid:x}"


def load_schema(version: str = "1.21.1", overrides_path: str | None = None) -> ProtocolSchema:
    path = os.path.join(DATA_ROOT, "pc", version, "protocol.json")
    with open(path, "r", encoding="utf-8") as fh:
        raw = json.load(fh)
    version_meta = {}
    meta_path = os.path.join(os.path.dirname(path), "version.json")
    if os.path.exists(meta_path):
        with open(meta_path, "r", encoding="utf-8") as fh:
            version_meta = json.load(fh)
    if overrides_path is None:
        candidate = os.path.join(DATA_ROOT, "overrides", f"{version}.json")
        overrides_path = candidate if os.path.exists(candidate) else None
    overrides = {}
    if overrides_path:
        with open(overrides_path, "r", encoding="utf-8") as fh:
            overrides = json.load(fh)
    return ProtocolSchema(version, raw, overrides, version_meta.get("version", 767))
