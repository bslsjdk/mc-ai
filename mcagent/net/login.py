"""Login and configuration handshake (offline and online-mode paths)."""

from __future__ import annotations

import base64
import logging
import time
import uuid as _uuid
from dataclasses import dataclass, field

from .connection import Connection, Packet
from .crypto import AesCFB8, generate_shared_secret, rsa_encrypt

log = logging.getLogger("mcagent.login")

STATUS_HANDSHAKE = 1
LOGIN_HANDSHAKE = 2


@dataclass
class ServerProfile:
    uuid: str
    name: str
    properties: list = field(default_factory=list)


@dataclass
class LoginResult:
    profile: ServerProfile
    registries: list = field(default_factory=list)
    server_brand: str | None = None
    play_packet: Packet | None = None


def _coerce_uuid(value) -> str:
    if isinstance(value, _uuid.UUID):
        return str(value)
    if isinstance(value, str) and "-" in value:
        return value
    if isinstance(value, str):
        return str(_uuid.UUID(hex=value))
    return str(_uuid.uuid4())


async def authenticate(
    conn: Connection,
    username: str,
    player_uuid: str | None = None,
    *,
    timeout: float = 20.0,
) -> ServerProfile:
    """handshake -> login_start -> (encryption) -> success -> acknowledged."""
    await conn.send(
        "set_protocol",
        {
            "protocolVersion": conn.protocol_version,
            "serverHost": conn.host,
            "serverPort": conn.port,
            "nextState": LOGIN_HANDSHAKE,
        },
        state="handshaking",
    )
    conn.set_state("login")
    uuid = _coerce_uuid(player_uuid) if player_uuid else str(_uuid.uuid5(_uuid.NAMESPACE_DNS, username))
    await conn.send("login_start", {"username": username, "playerUUID": uuid})

    deadline = time.time() + timeout
    while True:
        remaining = max(0.1, deadline - time.time())
        pkt = await conn.expect("compress", "success", "encryption_begin",
                                "login_plugin_request", "disconnect", "cookie_request",
                                timeout=remaining)
        if pkt.name == "compress":
            conn.set_compression(int(pkt.data["threshold"]))
            continue
        if pkt.name == "disconnect":
            raise ConnectionError(f"login rejected: {pkt.data.get('reason')}")
        if pkt.name == "cookie_request":
            await conn.send("cookie_response", {"key": pkt.data["key"], "value": None}, state="login")
            continue
        if pkt.name == "login_plugin_request":
            await conn.send(
                "login_plugin_response",
                {"messageId": pkt.data["messageId"], "data": None},
            )
            continue
        if pkt.name == "encryption_begin":
            await _answer_encryption(conn, pkt)
            continue
        break

    data = pkt.data
    profile = ServerProfile(
        uuid=data["uuid"], name=data["username"], properties=data.get("properties", [])
    )
    await conn.send("login_acknowledged", {})
    conn.set_state("configuration")
    return profile


async def _answer_encryption(conn: Connection, pkt: Packet) -> None:
    """RSA key exchange.  Full Microsoft auth is delegated to the caller."""
    if pkt.data.get("shouldAuthenticate", True):
        raise ConnectionError(
            "server requires authenticated (online-mode) encryption; "
            "point the client at an offline-mode server or supply a Mojang session"
        )
    pem = _to_pem(pkt.data["publicKey"])
    secret = generate_shared_secret()
    cipher = AesCFB8(secret)
    await conn.send(
        "encryption_begin",
        {
            "sharedSecret": rsa_encrypt(pem, secret),
            "verifyToken": rsa_encrypt(pem, bytes(pkt.data.get("verifyToken") or b"")),
        },
    )
    conn.set_encryption(cipher)


def _to_pem(der_or_pem: bytes) -> bytes:
    if b"BEGIN" in der_or_pem[:32]:
        return der_or_pem
    b64 = base64.encodebytes(der_or_pem).strip()
    return b"-----BEGIN PUBLIC KEY-----\n" + b64 + b"\n-----END PUBLIC KEY-----\n"


async def complete_configuration(
    conn: Connection,
    *,
    locale: str = "en_us",
    view_distance: int = 12,
    render_distance: int = 12,
    brand: str = "mcagent",
    timeout: float = 20.0,
) -> LoginResult:
    """Configuration state: registries, packs, settings, then the finish handshake."""
    await conn.send(
        "settings",
        {
            "locale": locale,
            "viewDistance": view_distance,
            "chatFlags": 0,
            "chatColors": True,
            "skinParts": 0x7F,
            "mainHand": 1,
            "enableTextFiltering": False,
            "enableServerListing": True,
        },
        state="configuration",
    )
    brand_payload = _brand_payload(brand)
    await conn.send("custom_payload", {"channel": "minecraft:brand", "data": brand_payload},
                    state="configuration")
    result = LoginResult(ServerProfile("", ""))
    deadline = time.time() + timeout
    while True:
        remaining = max(0.1, deadline - time.time())
        try:
            pkt = await conn.expect(
                "registry_data", "tags", "finish_configuration", "ping", "custom_payload",
                "add_resource_pack", "remove_resource_pack", "cookie_request", "reset_chat",
                "feature_flags", "server_links", "disconnect", "keep_alive",
                "select_known_packs", "store_cookie", "transfer",
                timeout=remaining,
            )
        except TimeoutError as exc:
            raise ConnectionError(f"configuration timed out: {exc}") from exc
        if pkt.name == "disconnect":
            reason = pkt.data.get("reason")
            raise ConnectionError(f"configuration rejected: {reason}")
        if pkt.name == "select_known_packs":
            # Report no known packs so the server ships us every registry.
            await conn.send("select_known_packs", {"packs": []}, state="configuration")
        elif pkt.name == "transfer":
            log.info("server offered a transfer to %s", pkt.data.get("host"))
        elif pkt.name == "registry_data":
            result.registries.append(pkt.data.get("id"))
            conn.on_registry(pkt.data)
        elif pkt.name == "ping":
            await conn.send("pong", {"id": int(pkt.data["id"])}, state="configuration")
        elif pkt.name == "keep_alive":
            await conn.send("keep_alive", {"keepAliveId": int(pkt.data["keepAliveId"])},
                           state="configuration")
        elif pkt.name == "custom_payload":
            conn.on_custom_payload(pkt, "configuration")
        elif pkt.name == "cookie_request":
            await conn.send("cookie_response", {"key": pkt.data["key"], "value": None},
                            state="configuration")
        elif pkt.name == "add_resource_pack":
            await conn.send("resource_pack_receive",
                            {"uuid": pkt.data.get("uuid", "0" * 32), "result": 0},
                            state="configuration")
        elif pkt.name == "finish_configuration":
            break
    await conn.send("finish_configuration", {}, state="configuration")
    conn.set_state("play")
    return result


def _brand_payload(brand: str) -> bytes:
    body = brand.encode("utf-8")
    from ..protocol.buffer import Writer

    w = Writer()
    w.varint(len(body))
    w.write(body)
    return w.getvalue()


async def enter_play(conn: Connection, timeout: float = 20.0) -> Packet:
    pkt = await conn.expect("login", "disconnect", "kick_disconnect", timeout=timeout)
    if pkt.name in ("disconnect", "kick_disconnect"):
        raise ConnectionError(f"play rejected: {pkt.data}")
    return pkt
