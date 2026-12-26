"""Writes small WebAssembly apps for tests, byte by byte, so that no compiler is
needed. An app is a list of calls; it prints what each of them returned:

    guest.app([("own", "open", 3, "a.txt", 1), ("own", "write", "hello"), ...])

    open fd name create   open a file in the folder number `fd` (3 is the app's own)
    write text, close     on the file that was opened last
    get url               download
    ask question          ask the model
    show list             show a window, `list` as bytes
    wait ms               until something happens in the window
"""
from struct import pack

CALLS = {  # module, parameters, results
    "path_open": ("wasi_snapshot_preview1", [0x7F] * 5 + [0x7E] * 2 + [0x7F] * 2, 1),
    "fd_write": ("wasi_snapshot_preview1", [0x7F] * 4, 1),
    "fd_close": ("wasi_snapshot_preview1", [0x7F], 1),
    "get": ("iron", [0x7F] * 4, 1),
    "ask": ("iron", [0x7F] * 4, 1),
    "show": ("ui", [0x7F] * 2, 1),
    "wait": ("ui", [0x7F] * 3, 1),
}
NAMES = list(CALLS)
FD, PIECE, SCRATCH, DATA = 8, 16, 4096, 1024


def leb(n):
    out = b""
    while True:
        out, n = out + bytes([n & 127 | (128 if n > 127 else 0)]), n >> 7
        if n == 0:
            return out


def signed(n):
    out = b""
    while True:
        b, n = n & 127, n >> 7
        end = n == 0 and not b & 64 or n == -1 and b & 64
        out += bytes([b if end else b | 128])
        if end:
            return out


def vec(items):
    return leb(len(items)) + b"".join(items)


def name(t):
    return leb(len(t)) + t.encode()


def app(steps, pages=2):
    data, code = bytearray(), b""
    const = lambda n: b"\x41" + signed(n)
    load = lambda at: const(at) + b"\x28\x02\x00"
    call = lambda f: b"\x10" + leb(NAMES.index(f))

    def keep(b):
        b = b.encode() if isinstance(b, str) else b
        data.extend(b)
        return DATA + len(data) - len(b), len(b)

    def write(fd, at, size):  # (pointer, length) at PIECE, then the call
        store = lambda to, v: const(to) + v + b"\x36\x02\x00"
        return store(PIECE, const(at)) + store(PIECE + 4, size) + fd + const(PIECE) + const(1) + const(PIECE + 8) + call("fd_write")

    for label, what, *args in steps:
        if what == "open":
            fd, path, create = args
            at, n = keep(path)
            code += b"".join(map(const, [fd, 0, at, n, 9 if create else 0])) + b"\x42\x7F" * 2 + const(0) + const(FD) + call("path_open")
        elif what == "write":
            code += write(load(FD), *(lambda at, n: (at, const(n)))(*keep(args[0])))
        elif what == "close":
            code += load(FD) + call("fd_close")
        elif what in ("get", "ask"):
            at, n = keep(args[0])
            code += b"".join(map(const, [at, n, SCRATCH, 60000])) + call(what)
        elif what == "show":
            code += b"".join(map(const, keep(args[0]))) + call("show")
        elif what == "wait":
            code += b"".join(map(const, [SCRATCH, 60000, args[0]])) + call("wait")
        # Keep the result, and print it as "label=+012".
        code += b"\x21\x00"
        at, n = keep(f"{label}=+000\n")
        sign = at + n - 5
        code += const(sign) + const(ord("-")) + const(ord("+")) + b"\x20\x00" + const(0) + b"\x48\x1B" + b"\x3A\x00\x00"
        code += const(0) + b"\x20\x00\x6B\x20\x00\x20\x00" + const(0) + b"\x48\x1B\x21\x00"  # its size
        for i, unit in enumerate([100, 10, 1]):
            code += const(sign + 1 + i) + b"\x20\x00" + const(unit) + b"\x6D" + const(10) + b"\x6F" + const(48) + b"\x6A\x3A\x00\x00"
        code += write(const(1), at, const(n)) + b"\x1A"

    types = [b"\x60" + vec([bytes([p]) for p in ps]) + vec([b"\x7F"] * r) for _, ps, r in CALLS.values()] + [b"\x60\x00\x00"]
    imports = [name(m) + name(n) + b"\x00" + leb(i) for i, (n, (m, _, _)) in enumerate(CALLS.items())]
    start = len(imports)
    body = b"\x01\x01\x7F" + code + b"\x0B"  # one local
    sections = [
        (1, vec(types)), (2, vec(imports)), (3, vec([leb(start)])), (5, vec([b"\x00" + leb(pages)])),
        (7, vec([name("memory") + b"\x02\x00", name("_start") + b"\x00" + leb(start)])),
        (10, vec([leb(len(body)) + body])), (11, vec([b"\x00" + const(DATA) + b"\x0B" + leb(len(data)) + bytes(data)])),
    ]
    assert DATA + len(data) < SCRATCH, "too much text"
    return b"\0asm\1\0\0\0" + b"".join(bytes([i]) + leb(len(b)) + b for i, b in sections)


def window(title, *items):
    """A list for `show`: ("card", t), "end", ("text", t), ("button", t)."""
    text = lambda t: pack("<H", len(t.encode())) + t.encode()
    kinds = {"card": 1, "text": 4, "button": 8}
    return b"IMP1" + text(title) + b"".join(b"\x03" if i == "end" else bytes([kinds[i[0]]]) + text(i[1]) for i in items)
