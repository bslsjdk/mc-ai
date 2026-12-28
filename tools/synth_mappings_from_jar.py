#!/usr/bin/env python3
"""Synthesizes a ProGuard-style identity mappings file from an *unobfuscated* Minecraft client jar.

26.x client jars (verified with 26.3) no longer ship Mojang `client_mappings`, but their class
files already use official names (net/minecraft/...). This script extracts class/field/method
names and descriptors so the existing `gen_agent_mapping.py` can generate the agent mapping
properties without fabricating an obfuscation mapping.

Usage: synth_mappings_from_jar.py <client.jar> <out-mappings.txt>
"""
import struct
import sys
import zipfile


def parse_class(data):
    pos = 8  # magic + minor + major
    cp_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    cp = [None] * cp_count
    i = 1
    while i < cp_count:
        tag = data[pos]
        pos += 1
        if tag == 1:
            length = struct.unpack_from(">H", data, pos)[0]
            pos += 2
            cp[i] = ("Utf8", data[pos:pos + length].decode("utf-8", "replace"))
            pos += length
        elif tag in (3, 4):
            pos += 4
        elif tag in (5, 6):
            pos += 8
            i += 1
        elif tag in (7, 8, 16, 19, 20):
            cp[i] = (tag, struct.unpack_from(">H", data, pos)[0])
            pos += 2
        elif tag in (9, 10, 11, 12, 17, 18):
            pos += 4
        elif tag == 15:
            pos += 3
        else:
            raise ValueError(f"unknown constant tag {tag}")
        i += 1
    access, this_class, super_class, interfaces = struct.unpack_from(">HHHH", data, pos)
    pos += 8 + 2 * interfaces
    fields = []
    fields_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    for _ in range(fields_count):
        f_access, name_idx, desc_idx, attr_count = struct.unpack_from(">HHHH", data, pos)
        pos += 8
        for _ in range(attr_count):
            pos += 2
            length = struct.unpack_from(">I", data, pos)[0]
            pos += 4 + length
        fields.append((cp[name_idx][1], cp[desc_idx][1]))
    methods = []
    methods_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    for _ in range(methods_count):
        m_access, name_idx, desc_idx, attr_count = struct.unpack_from(">HHHH", data, pos)
        pos += 8
        for _ in range(attr_count):
            pos += 2
            length = struct.unpack_from(">I", data, pos)[0]
            pos += 4 + length
        methods.append((cp[name_idx][1], cp[desc_idx][1]))
    this_desc = cp[cp[this_class][1]][1].replace("/", ".")
    return this_desc, fields, methods


PRIMITIVES = {"B": "byte", "C": "char", "D": "double", "F": "float", "I": "int",
              "J": "long", "S": "short", "Z": "boolean", "V": "void"}


def type_name(desc):
    i = 0

    def read_one(idx):
        c = desc[idx]
        if c in PRIMITIVES:
            return PRIMITIVES[c], idx + 1
        if c == "[":
            name, nxt = read_one(idx + 1)
            return name + "[]", nxt
        if c == "L":
            end = desc.index(";", idx)
            return desc[idx + 1:end].replace("/", "."), end + 1
        raise ValueError("bad descriptor: " + desc)

    name, _ = read_one(i)
    return name


def method_types(desc):
    end = desc.index(")")
    args_desc = desc[1:end]
    args = []
    idx = 0
    while idx < len(args_desc):
        name, nxt = type_name_from(args_desc, idx)
        args.append(name)
        idx = nxt
    ret, _ = type_name_from(desc, end + 1)
    return ret, args


def type_name_from(desc, idx):
    c = desc[idx]
    if c in PRIMITIVES:
        return PRIMITIVES[c], idx + 1
    if c == "[":
        name, nxt = type_name_from(desc, idx + 1)
        return name + "[]", nxt
    if c == "L":
        end = desc.index(";", idx)
        return desc[idx + 1:end].replace("/", "."), end + 1
    raise ValueError("bad descriptor: " + desc)


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: synth_mappings_from_jar.py <client.jar> <out-mappings.txt>")
    jar_path, out_path = sys.argv[1], sys.argv[2]
    lines = []
    with zipfile.ZipFile(jar_path) as jar:
        for entry in sorted(jar.namelist()):
            if not entry.endswith(".class") or entry.endswith("module-info.class"):
                continue
            try:
                cls, fields, methods = parse_class(jar.read(entry))
            except Exception as failure:
                print(f"skip {entry}: {failure}", file=sys.stderr)
                continue
            lines.append(f"{cls} -> {cls}:")
            for name, desc in fields:
                lines.append(f"    {type_name(desc)} {name} -> {name}")
            for name, desc in methods:
                if name == "<clinit>":
                    continue
                if name == "<init>":
                    _, args = method_types(desc)
                    lines.append(f"    void <init>({','.join(args)}) -> <init>")
                else:
                    ret, args = method_types(desc)
                    lines.append(f"    {ret} {name}({','.join(args)}) -> {name}")
    with open(out_path, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    print(f"wrote {len(lines)} mapping lines from {jar_path} to {out_path}")


if __name__ == "__main__":
    main()
