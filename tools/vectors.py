"""Writes seal/src/vectors.txt: what OpenSSL (through Python's `cryptography`) makes of
random inputs, for the tests of the `seal` crate. The seed is fixed, so it is the same
file every time."""

import os
import random

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

r = random.Random(20261224)
raw = (Encoding.Raw, PublicFormat.Raw)
lines = []
for i in range(60):
    text = r.randbytes([0, 1, 15, 16, 17, 63, 64, 65, 111, 112, 127, 128, 129, 1000][i % 14] + i // 14)
    key = Ed25519PrivateKey.from_private_bytes(r.randbytes(32))
    lines.append(("sign", key.public_key().public_bytes(*raw), text, key.sign(text)))
    a, b = r.randbytes(32), r.randbytes(32)
    theirs = X25519PrivateKey.from_private_bytes(b).public_key().public_bytes(*raw)
    lines.append(("agree", a, theirs, X25519PrivateKey.from_private_bytes(a).exchange(X25519PublicKey.from_public_bytes(theirs))))
    key, nonce, more = r.randbytes(32), r.randbytes(12), r.randbytes(i % 20)
    lines.append(("seal", key, nonce, more, text, ChaCha20Poly1305(key).encrypt(nonce, text, more)))
path = os.path.join(os.path.dirname(__file__), "../seal/src/vectors.txt")
with open(path, "w", newline="\n") as out:
    out.writelines(" ".join([name, *(p.hex() or "-" for p in parts)]) + "\n" for name, *parts in lines)
