#!/usr/bin/env python3
"""Makes signed packages and lists of packages for `iron add`. Needs OpenSSL 3.

    iron-pack.py key <file>                    make an author's key, keep it secret
    iron-pack.py pack <folder> <key> <out>     a package from a folder with app.toml
    iron-pack.py index <folder> <key>          <folder>/index, of the *.iron in it
"""
import gzip, hashlib, io, os, subprocess, sys, tarfile, tempfile, time, tomllib

APP, INDEX = b"IronMind app  1\n", b"IronMind index1\n"


def openssl(*args, data=None):
    return subprocess.run(["openssl", *args], input=data, check=True, capture_output=True).stdout


def signed(kind, content, key):
    with tempfile.NamedTemporaryFile(delete=False) as f:
        f.write(kind + content)
    try:
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", f.name)
    finally:
        os.unlink(f.name)
    return kind + public(key) + signature + content


def public(key):
    return openssl("pkey", "-in", key, "-pubout", "-outform", "DER")[-32:]


def pack(folder, key):
    def plain(entry):  # the same folder gives the same bytes, wherever it is packed
        entry.uid = entry.gid = entry.mtime = 0
        entry.uname = entry.gname = ""
        return entry

    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for name in sorted(os.listdir(folder)):
            tar.add(os.path.join(folder, name), name, filter=plain)
    return signed(APP, gzip.compress(out.getvalue(), mtime=0), key)


def index(folder, key, now=None):
    lines = [f"date {int(now or time.time())}"]
    for name in sorted(n for n in os.listdir(folder) if n.endswith(".iron")):
        with open(os.path.join(folder, name), "rb") as f:
            data = f.read()
        if data[:16] != APP:
            sys.exit(f"{name} is not a package")
        with tarfile.open(fileobj=io.BytesIO(gzip.decompress(data[112:]))) as tar:
            app = tomllib.loads(tar.extractfile("app.toml").read().decode())
        lines.append(f"{app['name']} {app['version']} {hashlib.sha256(data).hexdigest()} {name}")
    return signed(INDEX, "".join(l + "\n" for l in lines).encode(), key)


def main(args):
    if len(args) == 2 and args[0] == "key":
        if os.path.exists(args[1]):
            sys.exit(f"{args[1]} is there already")
        openssl("genpkey", "-algorithm", "ed25519", "-out", args[1])
        os.chmod(args[1], 0o600)
        return print("public key:", public(args[1]).hex())
    if len(args) == 4 and args[0] == "pack":
        out, data = args[3], pack(args[1], args[2])
    elif len(args) == 3 and args[0] == "index":
        out, data = os.path.join(args[1], "index"), index(args[1], args[2])
    else:
        sys.exit(__doc__)
    with open(out, "wb") as f:
        f.write(data)
    print(f"{out}: {len(data)} bytes, key {public(args[2]).hex()}")


if __name__ == "__main__":
    main(sys.argv[1:])
