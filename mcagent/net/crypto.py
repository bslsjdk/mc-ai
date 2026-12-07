"""Login crypto: RSA shared-secret exchange and AES/CFB8 stream wrapping.

Only needed for ``online-mode=true`` servers.  Offline-mode servers go straight
from ``login_start`` to ``success`` and never use this module.
"""

from __future__ import annotations

import hashlib
import os
import secrets

from ..protocol.buffer import ProtocolError

try:  # pragma: no cover - environment dependent
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import padding
    from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

    HAVE_CRYPTO = True
except Exception:  # pragma: no cover
    HAVE_CRYPTO = False


def require_crypto() -> None:
    if not HAVE_CRYPTO:
        raise ProtocolError(
            "encryption requested but the 'cryptography' package is unavailable; "
            "install it with `pip install cryptography` or use an offline-mode server"
        )


def generate_shared_secret() -> bytes:
    return secrets.token_bytes(16)


def digest_response(server_id: str, secret: bytes, pem: bytes) -> bytes:
    """Minecraft's ``verify(MC|serverId|shared_secret)`` digest, hex-signed."""
    require_crypto()
    key = serialization.load_pem_public_key(pem)
    payload = f"{server_id}\0".encode() + secret
    md5 = hashlib.md5(payload).digest()
    # Minecraft hashes the server public key into the digest as well.
    der = key.public_bytes(
        serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo
    )
    digest = hashlib.sha1(der + md5).digest()
    return digest


def digest_hex(digest: bytes) -> str:
    """The weird Java BigInteger two's-complement hex Minecraft expects."""
    value = int.from_bytes(digest, "big", signed=True)
    negative = value < 0
    value = abs(value)
    hexed = format(value, "x")
    if len(hexed) % 2 == 1:
        hexed = "0" + hexed
    return ("-" if negative else "") + hexed


def rsa_encrypt(pem: bytes, data: bytes) -> bytes:
    require_crypto()
    key = serialization.load_pem_public_key(pem)
    return key.encrypt(data, padding.PKCS1v15())


def rsa_sign(digest: bytes) -> bytes:
    """Sign the digest with the *session* RSA key.

    Offline-mode servers never ask for this.  Real servers need the Mojang
    account's RSA key, which the launcher holds; ``mcagent`` supports the
    offline path and delegates online auth to the caller.
    """
    require_crypto()
    key_path = os.environ.get("MCAGENT_RSA_KEY")
    if not key_path:
        raise ProtocolError("no session RSA key configured (set MCAGENT_RSA_KEY)")
    with open(key_path, "rb") as fh:
        key = serialization.load_pem_private_key(fh.read(), password=None)
    return key.sign(digest, padding.PKCS1v15(), hashes.SHA1())


class AesCFB8:
    """Incremental AES-128-CFB8 cipher pair for the socket stream."""

    def __init__(self, key: bytes):
        require_crypto()
        self.enc = Cipher(algorithms.AES(key), modes.CFB8(key)).encryptor()
        self.dec = Cipher(algorithms.AES(key), modes.CFB8(key)).decryptor()

    def encrypt(self, data: bytes) -> bytes:
        return self.enc.update(data)

    def decrypt(self, data: bytes) -> bytes:
        return self.dec.update(data)
