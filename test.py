#!/usr/bin/env python3
"""Boot IronMind in QEMU and test it: the shell over the serial port, the desktop
with simulated mouse and keyboard input, and the disk across restarts and power
cuts. Uses its own temporary disks. Saves screenshots in screenshots/.

Set MODEL to a chat model (Qwen2.5 in GGUF format) to also test chatting. This is
slow without KVM. "test.py chat" tests only that, "test.py music"
only the sound."""
import codecs
import functools, glob, hashlib, http.server, importlib, os, random, re, selectors, shutil, signal, socket, subprocess, sys, tempfile, threading, time, zlib
from concurrent.futures import ThreadPoolExecutor
from struct import pack, unpack

HERE = os.path.dirname(os.path.abspath(__file__))


class Viewer:
    """A minimal VNC client that only moves the mouse, like the browser demo."""
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(path)
        self.s.sendall(self.get(12))           # the same protocol version
        assert 1 in self.get(self.get(1)[0])   # access without a password
        self.s.sendall(b"\1")
        assert self.get(4) == bytes(4)
        self.s.sendall(b"\1")
        self.get(20)
        self.get(unpack(">I", self.get(4))[0])  # the machine's name
        # Positions only count once the screen is being shown, so ask for pictures.
        self.s.sendall(pack(">BBHi", 2, 0, 1, 0))  # uncompressed
        threading.Thread(target=self.watch, daemon=True).start()
        self.s.sendall(pack(">BBHHHH", 3, 0, 0, 0, 1280, 800))
        time.sleep(1)

    def watch(self):
        """Throw away the pictures."""
        try:
            while self.s.recv(1 << 20):
                pass
        except OSError:
            pass

    def get(self, n):
        data = b""
        while len(data) < n:
            part = self.s.recv(n - len(data))
            assert part, "VNC connection lost"
            data += part
        return data

    def mouse(self, x, y, down):
        self.s.sendall(pack(">BBHH", 5, int(down), x, y))


class Machine:
    def __init__(self, disk, *extra):
        """With "-machine vmport=off" the mouse reports movements, not positions."""
        self.exact = not extra
        self.viewer, self.down = None, False
        self.monitor_path = os.path.join(tempfile.mkdtemp(), "monitor")
        # The clicks below aim at a screen of 1280 x 800.
        env = dict(os.environ, DISK=disk, SCREEN="1280x800", MONITOR=f"unix:{self.monitor_path},server,nowait")
        self.p = subprocess.Popen(["bash", "run.sh", "-display", "none", "-vnc", f"unix:{self.monitor_path}.vnc", *extra], cwd=HERE, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.p.stdout, selectors.EVENT_READ)
        self.log, self.mark = "", 0

    def expect(self, pattern, timeout=60):
        """Wait for new output matching pattern, and consume up to its end."""
        end = time.time() + timeout
        while True:
            m = re.search(pattern, self.log[self.mark:])
            if m:
                self.mark += m.end()
                return m
            assert "[memory] BUG" not in self.log[-20000:], self.log[-1500:]
            if "KERNEL HALTED" in self.log:
                raise AssertionError(f"no match for {pattern!r}, the kernel halted:\n{self.log[-2500:]}")
            if time.time() > end:
                before = self.log[self.mark:][-1500:]
                raise AssertionError(f"no match for {pattern!r} in\n{before}\n{self.diagnose()}")
            if self.sel.select(0.2):
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    raise AssertionError(f"QEMU exited before {pattern!r}")
                self.log += self.utf8.decode(data).replace("\r", "")

    # Arabic and other text can be cut between two reads.
    utf8 = codecs.getincrementaldecoder("utf-8")("replace")

    def diagnose(self):
        """What the machine does, for a step that timed out."""
        notes = []
        try:
            self.monitor("cpu 0")
            for _ in range(3):
                regs = self.monitor("info registers")
                notes += [l.strip() for l in regs.splitlines() if "RIP=" in l or l.startswith("RSP=")]
                time.sleep(0.5)
        except Exception as e:
            notes.append(f"monitor: {e}")
        # Interrupts are on when RFL has bit 9 (0x200) set.
        before = len(self.log)
        for command in ("ps", "mem"):
            self.send(command)
        stop = time.time() + 8
        while time.time() < stop:
            if self.sel.select(0.2):
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    break
                self.log += self.utf8.decode(data).replace("\r", "")
        notes.append("--- ps and mem ---")
        notes.append(self.log[before:] or "(no answer)")
        return "\n".join(notes)

    def send(self, line):
        self.p.stdin.write(line.encode() + b"\n")

    def stop(self):
        """Cut the power: end QEMU without any warning."""
        subprocess.run(["pkill", "-KILL", "-P", str(self.p.pid), "qemu-system"])
        self.p.wait(30)

    def monitor(self, command):
        """Run a QEMU monitor command and wait until it is done."""
        if not hasattr(self, "sock"):
            self.sock = socket.socket(socket.AF_UNIX)
            self.sock.connect(self.monitor_path)
            self._prompt()
        self.sock.sendall(command.encode() + b"\n")
        return self._prompt()

    def _prompt(self):
        data = b""
        while not data.endswith(b"(qemu) "):
            data += self.sock.recv(4096)
        return data.decode("ascii", "replace")

    def type(self, text):
        names = {" ": "spc", "\n": "ret", "-": "minus", ".": "dot", "/": "slash", "?": "shift-slash",
                 "*": "shift-8", "(": "shift-9", ")": "shift-0", "+": "shift-equal"}
        for c in text:
            self.monitor("sendkey " + names.get(c, c) + " 20")
            time.sleep(0.06)

    def move(self, x, y):
        """Move the pointer to (x, y). It starts in the middle of the screen."""
        if self.exact:
            self.viewer = self.viewer or Viewer(self.monitor_path + ".vnc")
            self.viewer.mouse(x, y, self.down)
            self.pointer = (x, y)
            return time.sleep(0.2)
        while (x, y) != self.pointer:
            px, py = self.pointer
            dx, dy = (max(-100, min(100, d)) for d in (x - px, y - py))
            self.monitor(f"mouse_move {dx} {dy}")
            self.pointer = (px + dx, py + dy)
            time.sleep(0.05)

    def button(self, down):
        self.down = down
        if self.exact:
            self.viewer.mouse(*self.pointer, down)
        else:
            self.monitor(f"mouse_button {int(down)}")
        time.sleep(0.3)

    def click(self, x, y):
        self.move(x, y)
        time.sleep(0.2)
        self.button(True)
        self.button(False)

    def screen(self, name):
        """Take a screenshot. Returns a function giving the color at (x, y)."""
        time.sleep(0.6)
        path = self.monitor_path + ".ppm"
        self.monitor(f"screendump {path}")
        with open(path, "rb") as f:
            assert f.readline() == b"P6\n"
            w, h = map(int, f.readline().split())
            f.readline()
            data = f.read()
        self.size = (w, h)
        rows = b"".join(b"\0" + data[y * w * 3:(y + 1) * w * 3] for y in range(h))
        chunk = lambda t, b: pack(">I", len(b)) + t + b + pack(">I", zlib.crc32(t + b))
        os.makedirs(os.path.join(HERE, "screenshots"), exist_ok=True)
        with open(os.path.join(HERE, "screenshots", name + ".png"), "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                    + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
        return lambda x, y: data[(y * w + x) * 3:][:3].hex()


ACCENT = "f47b3c"
TEAL = "3cc8b4"
# Icons in the dock, at 1280 x 800. Windows also open at known places.
ICONS = {name: (200 + 64 * i, 755) for i, name in enumerate(
    "Terminal Chat Agents Files Editor Review Builds Monitor Lab Bench Music Calculator Clock Team Apps System".split())}


def in_front(at, app):
    """Whether the dock shows the app in front: an orange line under its icon."""
    return at(ICONS[app][0], 788) == ACCENT


def shows(m, name, what, there, timeout=30):
    """Take the screenshot `name` until `there` finds what it looks for."""
    end = time.time() + timeout
    while not there(m.screen(name)):
        assert time.time() < end, what + " was not drawn"
    assert m.size == (1280, 800), m.size


def desktop(m, ok):
    start = time.time()
    shows(m, "1-start", "desktop", lambda at: in_front(at, "Terminal"))
    m.pointer = (640, 400)
    ok(f"desktop appears, {time.time() - start:.0f} s after the prompt")

    m.type("run bench 64\n")
    ok("typing in the terminal window runs a job, "
       + m.expect(r"\[job 1\] done .*: ([\d.]+ GFLOPS)")[1])
    m.send("lsusb")  # qemu.sh plugs in a USB keyboard, and QEMU sends keys to it
    ok("the keys came through the USB keyboard, "
       + m.expect(r"keyboard +([1-9]\d* reports)")[1])

    m.click(*ICONS["Monitor"])
    m.click(258, 392)  # Train
    m.expect(r"\[app 2\] step 250")
    m.monitor("sendkey meta_l 20")  # the launcher: n for Neural Lab
    time.sleep(0.5)
    m.type("n")
    m.screen("2-menu")
    m.type("\n")
    m.expect(r"\[job 2\] done", 120)
    at = m.screen("3-trained")
    red = lambda c: int(c[:2], 16)
    # The middle of the map is inside the circle, the corner outside.
    assert red(at(369, 398)) > red(at(209, 238)) + 40, (at(369, 398), at(209, 238))
    ok("clicking Train trains a network, and Neural Lab draws what it learned")

    m.monitor("sendkey alt-f4 20")
    time.sleep(0.5)
    m.click(600, 392)  # Busy loop
    time.sleep(1)
    m.click(655, 465)  # Stop, on the first row
    m.expect(r"\[job 3\] stopped")
    ok("clicking Stop ends a busy job")

    m.click(*ICONS["Files"])
    m.click(220, 167)  # New file
    m.type("todo.txt\n")
    m.type("buy more ram\nthen rest")
    m.screen("4-editor")
    m.send("cat /todo.txt")
    m.expect(r"cat /todo.txt\n+ironmind> ")  # still empty: not saved yet
    m.monitor("sendkey ctrl-s 20")
    # The desktop saves on its next frame, which can take a moment.
    for _ in range(20):
        m.send("cat /todo.txt")
        if m.expect(r"cat /todo.txt\n+(buy more ram\nthen rest\n)?\n*ironmind> ").group(1):
            break
        time.sleep(0.5)
    else:
        raise AssertionError("the file was not saved")
    ok("a file made in Files and typed in Editor is saved")

    m.move(600, 145)
    m.button(True)
    m.move(700, 245)
    m.button(False)
    at = m.screen("5-windows")
    # The window in front has orange marks at its corners.
    assert at(229, 235) == ACCENT and at(129, 135) != ACCENT, (at(229, 235), at(129, 135))
    m.click(*ICONS["System"])
    ok("windows can be dragged")

    for app, keys in [("Calculator", "12*(3+4)/5"), ("Clock", "")]:
        m.click(*ICONS[app])
        m.type(keys)
        m.screen("6-" + app.lower())
    ok("calculator and clock open, see screenshots/")
    return 3


def notes(path):
    """The melody in a recording: the strongest tone of each piece of time."""
    import array, math
    with open(path, "rb") as f:
        sound = array.array("h", f.read()[44:])[::2]  # one side of stereo
    rate, size, names = 44100, 8820, "C C# D D# E F F# G G# A A# B".split()
    result = []
    for start in range(0, len(sound) - size, size):
        part = sound[start:start + size:4]
        def strength(note):
            turn = 2 * math.pi * 440 * 2 ** ((note - 69) / 12) * 4 / rate
            return math.hypot(sum(v * math.cos(turn * i) for i, v in enumerate(part)),
                              sum(v * math.sin(turn * i) for i, v in enumerate(part)))
        if max(map(abs, part)) < 500:
            continue
        best = max(range(57, 90), key=strength)
        name = names[best % 12] + str(best // 12 - 1)
        if not result or result[-1] != name:
            result.append(name)
    return result


def music(ok, disk):
    """Play a song into a file, then listen to it."""
    path = os.path.join(tempfile.mkdtemp(), "sound.wav")
    os.environ["AUDIO"] = "wav,path=" + path
    m = Machine(disk)
    del os.environ["AUDIO"]
    try:
        m.expect("ironmind> ", 180)
        time.sleep(3)
        m.pointer = (640, 400)
        m.click(*ICONS["Music"])
        m.click(720, 298)  # Minuet in G, in the playlist
        time.sleep(6)
        m.screen("7-music")
        m.click(291, 513)  # pause
        time.sleep(1)
    finally:
        m.stop()
    heard = notes(path)
    assert "D5 G4 A4 B4 C5 D5 G4" in " ".join(heard), heard
    ok(f"the sound card plays the right notes: {' '.join(heard[:12])}")


def apps(ok, disk):
    """WebAssembly apps run as jobs, inside their budget, and can be stopped."""
    for name in ("spin", "bomb", "deep"):
        host(disk, "put", os.path.join(HERE, "wasm", "apps", name + ".wasm"), f"/apps/{name}.wasm")
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("app hello")
        n = int(m.expect(r"job (\d+) runs hello")[1])
        m.expect(rf"\[app {n}\] Hello from a WebAssembly app on IronMind!")
        m.expect(rf"\[job {n}\] done hello exited with 0")
        ok("a WebAssembly app prints and exits")
        m.send("app spin.wasm --mem 8M")
        m.expect(rf"job {n + 1} runs spin.wasm")
        time.sleep(2)
        m.send("ps")
        m.expect(rf" {n + 1}  app +running +normal +\d+K/ +8192K")
        m.send("uptime")
        m.expect(r"\d+\.\d{3} s")
        m.send(f"kill {n + 1}")
        m.expect(rf"\[job {n + 1}\] stopped")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("an endless app stays within 8 MB, is stopped, and returns its memory")
        m.send("app nothere.wasm")
        m.expect(rf"\[job {n + 2}\] \w+ /apps/nothere.wasm: no such file")
        ok("a missing app fails cleanly")
        # Attacks on the sandbox: each fails only its own job.
        m.send("app bomb.wasm --mem 8M")
        m.expect(rf"\[job {n + 3}\] \w+ bomb.wasm: .*table")
        m.send("app deep.wasm --mem 8M")
        m.expect(rf"\[job {n + 4}\] \w+ deep.wasm: .*stack")
        m.send("app hello")
        m.expect(rf"\[job {n + 5}\] done hello exited with 0")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("a 160 MB table and endless recursion fail only their own job")
    finally:
        m.stop()


PROBE = """name = "probe"
version = "%s"
run = "probe.wasm"
memory = "4M"
[can]
window = true
files = ["/docs"]
network = ["10.0.2.2:%d"]
[why]
files = "to keep your notes"
"""


def web(folder):
    """A web server on this computer for `folder`: (server, port)."""
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=folder))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, server.server_address[1]


def rights(ok, disk):
    """Packages, what their apps have to ask for, and what they then can do."""
    sys.path.insert(0, os.path.join(HERE, "tools"))
    import guest
    packs = importlib.import_module("iron-pack")
    folder = tempfile.mkdtemp()
    at = lambda *n: os.path.join(folder, *n)
    server, port = web(folder)
    for key in ("author", "stranger"):
        subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", at(key)], check=True, capture_output=True)
    with open(at("text"), "w") as f:
        f.write("hello world!")
    steps = [
        ("own-open", "open", 3, "kept.txt", 1), ("own-write", "write", "mine"), ("own-close", "close"),
        ("escape", "open", 3, "../../../secret", 0),
        ("docs-open", "open", 4, "new.txt", 1), ("docs-write", "write", "from the app"), ("docs-close", "close"),
        ("up", "open", 4, "../secret", 0),
        ("get", "get", f"http://10.0.2.2:{port}/text"), ("elsewhere", "get", "http://10.0.2.2:1/text"),
        ("model", "ask", "hello"),
        ("show", "show", guest.window("Probe", ("card", "A window of an app"), ("text", "It says hello."), ("button", "Press me"), "end")),
        ("wait", "wait", 60000),
    ]

    def package(version, key, out):
        os.makedirs(at("app"), exist_ok=True)
        with open(at("app", "probe.wasm"), "wb") as f:
            f.write(guest.app(steps))
        with open(at("app", "app.toml"), "w") as f:
            f.write(PROBE % (version, port))
        with open(at(out), "wb") as f:
            f.write(packs.pack(at("app"), at(key)))
        return at(out)

    first = package("1.0", "author", "probe-1.iron")
    host(disk, "put", first, "/probe.iron")
    with open(first, "rb") as f:
        bad = bytearray(f.read())
    bad[-9] ^= 1
    with open(at("bad"), "wb") as f:
        f.write(bad)
    host(disk, "put", at("bad"), "/bad.iron")
    host(disk, "put", package("2.0", "stranger", "x"), "/other.iron")
    package("2.0", "author", "probe-2.iron")
    os.remove(first)
    with open(at("index"), "wb") as f:
        f.write(packs.index(folder, at("author")))
    m = Machine(disk)
    prompt = lambda line: (m.send(line), m.expect("ironmind> "))
    try:
        m.expect("ironmind> ", 180)
        m.send("iron add /bad.iron")
        m.expect("the signature is wrong")
        m.send("iron add /probe.iron")
        m.expect(r"it may ask to .*/docs")
        m.expect("its author says: to keep your notes")
        change = m.expect(r"accept (\d+) installs it")[1]
        m.send("app probe")
        m.expect("no such file")
        m.send(f"accept {change}")
        m.expect("accepted")
        m.send("iron list")
        m.expect(r"probe  1\.0")
        ok("a signed package is held until a yes, a changed one is refused")

        prompt("mkdir /docs")
        prompt("echo hidden > /secret")
        m.send("app probe")
        job = m.expect(r"job (\d+) runs probe")[1]
        ask = m.expect(rf"\[app {job}\] probe asks to .*/docs.*iron allow (\d+) once")[1]
        m.screen("25-question")
        m.send(f"iron allow {ask} always")
        said = lambda what, code: m.expect(rf"\[app {job}\] {what}={code}")
        for step in ("own-open", "own-write", "own-close"):
            said(step, r"\+000")
        said("escape", r"\+076")
        for step in ("docs-open", "docs-write", "docs-close"):
            said(step, r"\+000")
        said("up", r"\+076")
        ask = m.expect(rf"\[app {job}\] probe asks to talk to 10.0.2.2:{port}.*iron allow (\d+) once")[1]
        m.send(f"iron allow {ask} no")
        said("get", "-002")
        said("elsewhere", "-002")
        said("model", "-002")
        said("show", r"\+000")
        time.sleep(1)
        m.screen("26-guest")
        m.send(f"iron inspect {job}")
        m.expect(r"may .*/docs")
        m.expect(r"may not .*10.0.2.2")
        m.expect(r"get \d+, 2 refused")
        ok("an app reaches its own folder and what it was allowed, nothing else, see screenshots/")
        m.monitor("sendkey alt-f4")
        said("wait", r"\+\d+")
        m.expect(rf"\[job {job}\] done")
        m.send("cat /docs/new.txt")
        m.expect("no such file")
        m.send("cat /apps/data/0-probe/kept.txt")
        m.expect("mine")
        m.send("review")
        m.expect("/docs/new.txt")
        m.send("accept")
        m.expect("accepted")
        m.send("cat /docs/new.txt")
        m.expect("from the app")
        ok("closing its window ends it, and what it wrote into the user's folder waited for a yes")

        m.send("app probe")
        job = m.expect(r"job (\d+) runs probe")[1]
        ask = m.expect(rf"\[app {job}\] probe asks to talk to .*iron allow (\d+) once")[1]
        m.send(f"iron allow {ask} once")
        said("get", r"\+012")
        m.send(f"kill {job}")
        m.expect(rf"\[job {job}\] stopped")
        ok("what was allowed for good is not asked again, and an allowed address works")

        m.send("iron add /other.iron --yes")
        m.expect("signed with key .* until now")
        m.send(f"iron source add http://10.0.2.2:{port}/index {packs.public(at('author')).hex()}")
        m.expect("ironmind> ")
        m.send("iron update --yes")
        m.expect(r"probe 2\.0, signed")
        m.send("iron lock")
        m.expect(r"probe 2\.0 [0-9a-f]{64}")
        m.send("iron back probe")
        m.expect(r"probe is 1\.0 again")
        server.shutdown()
        server.server_close()
        m.send("iron fetch")
        m.expect("probe 2.0 is installed already|probe 2.0, signed")
        m.send("iron remove probe")
        m.expect("removed")
        m.send("iron fetch")
        m.expect(r"installed, start it with: app probe")
        m.send("su guest")
        m.send("iron remove probe")
        m.expect("only root")
        ok("packages update from a signed list, go back, and come from the cache without a network")
    finally:
        m.stop()


def builds(ok, disk):
    """Projects are built on another computer, here this one, with commands of their own."""
    program = os.environ.get("IRON_HOST", os.path.join(HERE, "tools", "iron-host"))
    folder = tempfile.mkdtemp()
    server = subprocess.Popen([program, folder], stdout=subprocess.PIPE, text=True)
    host(disk, "put", os.path.join(HERE, "wasm", "apps", "hello.wasm"), "/hello.wasm")
    m = Machine(disk)
    try:
        key = re.search(r"[0-9a-f]{64}", server.stdout.readline())[0]
        host_it = lambda: m.send(f"iron host add 10.0.2.2 {key}")
        m.expect("ironmind> ", 180)
        m.send("mkdir -p /p/src; cd /p")
        m.send("iron build")
        m.expect("no build machine is known")
        host_it()
        m.expect("projects are built on 10.0.2.2 from now on")
        m.send("cp /hello.wasm /p/src/hello.wasm")
        m.send("write iron.toml 'build = \"mkdir -p build && cp src/hello.wasm build/x.wasm && echo built $(cat src/a.rs)\"'")
        m.send("echo 'test = \"sh check.sh\"' >> iron.toml")
        m.send("write src/a.rs one")
        m.send("iron run")
        m.expect("built one")
        m.expect("Hello from a WebAssembly app on IronMind!")
        ok("a project is built on the build machine, and what comes back runs here in the sandbox")

        m.send("write check.sh 'grep -q two src/a.rs || { echo src/a.rs:1:1: error: not two; exit 1; }'")
        m.send("iron test")
        m.expect("/p/src/a.rs:1: not two")
        m.expect("failed")
        m.send("iron watch test")
        m.expect("waiting for the next save")
        # The desktop's session saves while this one watches.
        m.type("write /p/src/a.rs two\n")
        m.expect("ok, waiting for the next save", 20)
        m.p.stdin.write(b"\x03")
        m.p.stdin.flush()
        m.expect(r"ironmind\S*> ")
        ok("tests report file and line, and run again after a save")

        ms = []
        for i in range(5):
            m.send("time iron build")
            ms.append(float(m.expect(r"(\d+(?:\.\d+)?) ms")[1]))
        ok(f"a build with nothing to do takes {sorted(ms)[2]:.0f} ms, the shell's start included")
        server.kill()
        server.wait()
        m.send("iron build")
        m.expect("the build machine is not there|does not answer", 30)
        ok("without the build machine it says so")
    finally:
        server.kill()
        m.stop()


def fix(ok, model):
    """What the model does for a developer: it repairs a test on a build machine, explains
    a failed command, drafts a commit and finishes a line. Its words are its own, so this
    checks what must hold whatever it says."""
    disk = os.path.join(tempfile.mkdtemp(), "fix.img")
    host(disk, "create", os.path.getsize(model) * 3 // 2 >> 20)
    host(disk, "put", model, "/models/test.gguf")
    code = "pub fn add(a: i32, b: i32) -> i32 {\n    a - b\n}\n"
    # There is no compiler here, so this reads the one expression that matters.
    check = """import re
body = re.search(r"-> i32 \\{(.*?)\\}", open("src/lib.rs").read(), re.S)[1]
got = eval(body.replace("return", "").strip().rstrip(";"), {"a": 2, "b": 3})
if got != 5:
    print(f"error: 2 + 3 must be 5, not {got}\\n --> src/check.rs:3:5")
    raise SystemExit(1)
"""
    test = "#[test]\nfn adds() {\n    assert_eq!(add(2, 3), 5);\n}\n"
    folder = os.path.dirname(disk)
    for name, text in {"src/lib.rs": code, "src/check.rs": test, "check.py": check, "iron.toml": 'test = "python3 check.py #"\n'}.items():
        path = os.path.join(folder, name.replace("/", "_"))
        with open(path, "w") as f:
            f.write(text)
        host(disk, "put", path, "/p/" + name)
    program = os.environ.get("IRON_HOST", os.path.join(HERE, "tools", "iron-host"))
    server = subprocess.Popen([program, tempfile.mkdtemp()], stdout=subprocess.PIPE, text=True)
    m = Machine(disk)
    try:
        key = re.search(r"[0-9a-f]{64}", server.stdout.readline())[0]
        m.expect("ironmind> ", 180)
        m.send(f"iron host add 10.0.2.2 {key}")
        m.expect("from now on")
        m.send("cat /nothing")
        m.expect("/nothing: ")
        m.send("??")
        m.expect("cat - .*usage: cat")
        ok("?? without a model shows the command's help")
        m.send("chat")
        m.expect("is ready after", 120)
        m.send("cat /nothing")
        m.expect("/nothing: ")
        start = time.time()
        m.send("??")
        said = m.expect(r"\?\?\n(?:\[[^\n]*\n)*([\s\S]{20,}?)\nironmind> ", 60)[1]
        ok(f"?? explains the last command in {time.time() - start:.1f} s: {said[:90]!r}")

        m.send("cd /p; iron fix adds")
        how = m.expect(r"(adds passes, held as (\d+)|no fix found, nothing was changed)", 180)
        m.send("cat src/lib.rs")
        m.expect("a - b")
        if how[2]:
            m.send(f"accept {how[2]}")
            m.expect("accepted")
            m.send("iron test adds; echo end-$((1+1))")
            assert "failed" not in m.expect(r"([\s\S]*?)end-2", 60)[1]
        ok("the model repaired the test, and the files changed only after a yes" if how[2] else "the model found no repair, and nothing was changed")

        m.send("cd /p; git init; git add src; git commit")
        said = m.expect(r'nothing was committed; a suggestion:\n  git commit -m "([^\n]+)"\n', 60)[1]
        ok(f"git commit without a message drafts one: {said!r}")

        # In the editor: open by name, finish a line.
        press = lambda k: (m.monitor(f"sendkey {k} 20"), time.sleep(0.5))
        m.pointer = (640, 400)
        m.click(*ICONS["Editor"])
        press("ctrl-p")
        m.type("lib p/src")
        m.screen("25-open")
        m.type("\n")
        for k in ["ctrl-end", "ret"]:
            press(k)
        m.type("pub fn sub(a")
        press("ctrl-spc")
        time.sleep(1.5)
        m.screen("26-finish")
        press("tab")
        press("ctrl-s")
        time.sleep(1)
        m.send("tail -1 src/lib.rs")
        said = m.expect(r"src/lib.rs\n(pub fn sub[^\n]*?)(?:ironmind\S*> |\n)")[1]
        ok(f"the editor opens a file by a part of its name, and finishes a line when asked: {said!r}")
    finally:
        server.kill()
        m.stop()


def network(ok, disk):
    """DHCP, TCP and an HTTP download from a server on this computer, which the
    virtual machine reaches at 10.0.2.2."""
    folder = tempfile.mkdtemp()
    data = random.Random(2).randbytes(1_500_000)
    open(os.path.join(folder, "model.bin"), "wb").write(data)
    server, port = web(folder)
    m = Machine(disk)
    try:
        m.expect("network: virtio card", 180)
        m.expect("ironmind> ", 60)
        m.send("net")
        m.expect(r"address  10\.0\.2\.15/24", 60)
        ok("the network card gets an address by DHCP")
        m.send(f"get http://10.0.2.2:{port}/model.bin /model.bin")
        ms = int(m.expect(r"saved 1500000 bytes to /model.bin in (\d+) ms", 120)[1])
        m.send("sha256sum /model.bin")
        m.expect(hashlib.sha256(data).hexdigest(), 60)
        ok(f"downloads 1.5 MB over TCP in {ms} ms, the same bytes")
        m.send(f"get http://10.0.2.2:{port}/missing")
        m.expect("no such file", 60)
        ok("a missing file is an error")
    finally:
        m.stop()
        server.shutdown()


class Swarm(Machine):
    """Machines from swarm.sh. This talks to the first one."""
    def __init__(self, net, first, count, key, *desktop, **env):
        self.monitor_path = os.path.join(tempfile.mkdtemp(), "monitor")
        env = dict(os.environ, NO_BUILD="1", TEAM_NET=net, FIRST=str(first), KEY=key, SCREEN="1280x800",
                   MONITOR=f"unix:{self.monitor_path},server,nowait", **env)
        self.p = subprocess.Popen(["bash", "swarm.sh", str(count), *desktop], cwd=HERE, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0, start_new_session=True)
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.p.stdout, selectors.EVENT_READ)
        self.log, self.mark = "", 0

    def diagnose(self):
        return self.log[-3000:]

    def stop(self):
        # The script and all its machines.
        if self.p.poll() is None:
            os.killpg(self.p.pid, signal.SIGTERM)
        self.p.wait(30)

    def ask(self, command, pattern, timeout=30):
        """Run a command, and return its output once it matches and the prompt is back."""
        start = time.time()
        self.send(command)
        self.expect(re.escape(command.split()[-1]) + r"\n", timeout)  # the echo
        got = self.expect(rf"([\s\S]*?{pattern}[\s\S]*?)ironmind> ", timeout)
        self.took = time.time() - start
        return got[1]


def team(ok, model=None):
    """Several machines on one network, without DHCP, work together."""
    for kind in (["node"], []):
        subprocess.run(["bash", "build.sh", *kind], cwd=HERE, check=True, stdout=subprocess.DEVNULL)
    with ThreadPoolExecutor() as pool:
        for part in [pool.submit(team_of_nodes, ok), pool.submit(team_with_desktop, ok, model)]:
            part.result()


def team_of_nodes(ok):
    """Light machines find each other and share work. One with another key stays out."""
    net, key = f"230.0.0.1:{random.randrange(20000, 40000)}", os.urandom(16).hex()
    m = Swarm(net, 1, 3, key)
    stranger = Swarm(net, 40, 1, "f" * 32)
    try:
        for _ in range(2):
            m.expect(r"\[team\] iron-4d0[23] is here", 120)
        used = int(re.search(r"(\d+) KB used", m.ask("mem", "KB used"))[1])
        ok(f"three machines with 128 MB and no disk find each other without DHCP, their kernels use {used / 1024:.1f} MB")
        out = m.ask("tell iron-4d02 'whoami; pwd; hostname; echo $((6 * 7))'", "42")
        assert out.split() == ["guest", "/", "iron-4d02", "42"], out
        took = m.took
        out = m.ask("tell all uname -n | sort", "4d03: iron-4d03")
        assert out.split("\n")[:2] == ["iron-4d02: iron-4d02", "iron-4d03: iron-4d03"], out
        ok(f"a command on another machine answers in {took * 1000:.0f} ms, and on all in {m.took * 1000:.0f} ms, as guest")
        out = m.ask("tell all 'cd /tmp; x=1'; tell all 'pwd; echo x=$x'", "4d03: x=")
        assert out.count(": /\n") == 2 and out.count(": x=\n") == 2, out
        for command in ("reboot", "su", "team leave", "tell any ls", "format --erase"):
            m.ask(f"tell iron-4d02 {command}", "only at the machine itself")
        ok("a caller leaves nothing for the next, and cannot switch off or take over a machine")
        # One after the other, each to the machine that has the most time.
        out = m.ask("tell any hostname; tell any hostname", "iron-4d0[23]\niron-4d0[23]")
        assert len(set(out.split())) == 2, out
        out = m.ask("tell all run train --mem 8M --wait", r"4d03: done: [^\n]*", 120)
        assert len(re.findall(r"done: loss [\d.]+, 25\d/256 correct", out)) == 2, out
        ok(f"two machines train a network at the same time for a third, in {m.took:.1f} s")
        out = m.ask("tell iron-4d02 'seq 1 20000' | sha256sum", "[0-9a-f]{64}")
        assert hashlib.sha256("".join(f"{i}\n" for i in range(1, 20001)).encode()).hexdigest() in out, out
        ok(f"109 KB of output arrive complete, in {m.took:.1f} s")
        stranger.expect("this machine is iron-4d28", 60)
        out = m.ask("team", "iron-4d03")
        assert "4d28" not in out, out
        stranger.ask("tell any hostname", "no other machine of the team is here")
        ok("a machine with another key sees nobody, and nobody sees it")
    finally:
        m.stop()
        stranger.stop()


def team_with_desktop(ok, model):
    """The full desktop joins two light machines, answers their questions, and dies."""
    net, key = f"230.0.0.1:{random.randrange(40000, 60000)}", os.urandom(16).hex()
    folder = tempfile.mkdtemp()
    disk = os.path.join(folder, "disk.img")
    host(disk, "create", os.path.getsize(model) * 3 // 2 >> 20 if model else 64)
    if model:
        host(disk, "put", model, "/models/test.gguf")
    m = Swarm(net, 1, 2, key)
    d = Swarm(net, 9, 1, key, "desktop", "-display", "none", DISK=disk)
    try:
        for _ in range(2):
            d.expect(r"\[team\] iron-4d0[12] is here", 120)
        d.ask("tell all run spin --mem 1M", "4d02: [^(]")  # so that there is something to see
        shows(d, "14-team", "desktop", lambda at: in_front(at, "Terminal"))
        d.monitor("sendkey alt-f4 20")  # the terminal hides the team
        # A light for each of the three machines, and none for a fourth.
        lights = lambda at: [at(62, 286 + 26 * i) in (ACCENT, TEAL) for i in range(4)]
        shows(d, "14-team", "team", lambda at: lights(at) == [True, True, True, False])
        ok("a desktop joins and shows the team, see screenshots/14-team.png")
        if model:
            m.ask("ask hello", "no model")
            d.send("chat /models/test.gguf")
            d.expect("is ready after", 400)
            time.sleep(2)  # until the others heard of it
            out = m.ask("ask What is the capital of France? One word.", r"tokens, [\d.]+ per second", 300)
            assert "(iron-4d09 answers)" in out and "Paris" in out, out
            ok("a machine without a model has its question answered by the one that has it")
        d.stop()
        m.expect(r"\[team\] iron-4d09 is gone", 30)
        m.ask("tell iron-4d09 hostname", "no such machine")
        ok("a machine that dies is forgotten")
    finally:
        d.stop()
        m.stop()
        shutil.rmtree(folder)


def windows(ok, disk):
    """Windows console programs run in user mode and cannot reach the kernel."""
    hello = open(os.path.join(HERE, "pe", "apps", "hello.exe"), "rb").read()
    folder = tempfile.mkdtemp()
    # The same program with its first instructions replaced: one reads kernel
    # memory (mov rax, [0x100000]), one tries to stop the processor (cli; hlt).
    for name, code in [("peek.exe", b"\x48\xA1" + pack("<Q", 0x100000)), ("halt.exe", b"\xFA\xF4")]:
        bad = bytearray(hello)
        bad[0x200:0x200 + len(code)] = code
        open(os.path.join(folder, name), "wb").write(bad)
    host(disk, "put", os.path.join(HERE, "pe", "apps", "hello.exe"), "/apps/hello.exe")
    host(disk, "put", os.path.join(folder, "peek.exe"), "/apps/peek.exe")
    host(disk, "put", os.path.join(folder, "halt.exe"), "/apps/halt.exe")
    host(disk, "put", os.path.join(HERE, "pe", "apps", "hello-rust.exe"), "/apps/hello-rust.exe")
    host(disk, "put", os.path.join(HERE, "pe", "apps", "winapi.exe"), "/apps/winapi.exe")
    for crt in ("crt-md.exe", "crt-mt.exe"):
        host(disk, "put", os.path.join(HERE, "pe", "apps", crt), "/apps/" + crt)
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("app hello.exe")
        n = int(m.expect(r"job (\d+) runs hello.exe")[1])
        m.expect(rf"\[app {n}\] Hello from a Windows program on IronMind!")
        m.expect(rf"\[job {n}\] done hello.exe exited with 0")
        ok("a Windows program prints and exits")
        m.send("app peek.exe")
        m.expect(rf"\[job {n + 1}\] failed page fault")
        m.send("app halt.exe")
        m.expect(rf"\[job {n + 2}\] failed protection fault")
        m.send("app hello.exe")
        m.expect(rf"\[job {n + 3}\] done hello.exe exited with 0")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("programs that touch the kernel are stopped, and the system goes on")
        m.send("app hello-rust.exe")
        m.expect(rf"\[app {n + 4}\] Hello from a Rust program on IronMind!")
        m.expect(rf"\[app {n + 4}\] saved and read back \d+ bytes")
        m.expect(rf"\[job {n + 4}\] done hello-rust.exe exited with 0")
        m.expect(rf"\[job {n + 4}\] 1 changes to files are held as (\d+)")
        m.send("cat /rust-hello.txt")
        m.expect("cat: /rust-hello.txt: no such file")
        m.send("accept")
        m.expect("accepted 1 change")
        m.send("cat /rust-hello.txt")
        m.expect("written by a program in user mode")
        ok("a Rust program prints, keeps time and saves a file through system calls")
        m.send("app winapi.exe")
        m.expect(rf"\[app {n + 5}\] TLS, heap, virtual memory and files work")
        m.expect(rf"\[job {n + 5}\] done winapi.exe exited with 0")
        m.expect(rf"\[job {n + 5}\] 1 changes to files are held as")
        m.send("accept; cat /winapi.txt")
        m.expect("files from a Windows program")
        ok("a Windows program uses thread-local storage, its heap, virtual memory and files")
        # A C program as MSVC builds it, with the C runtime in DLLs and inside it.
        for k, crt in enumerate(("crt-md.exe", "crt-mt.exe")):
            j = n + 6 + k
            m.send("rm -f /crt.txt")
            m.send("app " + crt)
            m.expect(rf"\[app {j}\] hello from C: 1 argument\(s\), first \S*crt-m")
            m.expect(rf"\[app {j}\] numbers -42 7 3000000000 ff FF 00042 7   \| -1 1099511627776 4 A text %")
            m.expect(rf"\[app {j}\] floats 3.14 +-2.500 1.234568e\+04 0.0001")
            m.expect(rf"\[app {j}\] memory grows, 12 bytes long, compares 0")
            m.expect(rf"\[app {j}\] calloc gives zeros: 0")
            m.expect(rf"\[app {j}\] sorted 1 3 5 7 9")
            m.expect(rf"\[app {j}\] read back: written by the C runtime 42")
            m.expect(rf"\[app {j}\] atexit ran 1 time")
            m.expect(rf"\[job {j}\] done {crt} exited with 7")
            ok(f"a C program built by MSVC ({'/MD' if k == 0 else '/MT'}) runs: printf, memory, strings, qsort, files, atexit")
    finally:
        m.stop()


def attacks(ok, disk):
    """Every attack of programs/src/attack.rs ends its own program and nothing else."""
    sys.path.insert(0, os.path.join(HERE, "tools"))
    from iron import RING3, WINDOWS
    for name in ["attack.exe", "winapi.exe"]:
        host(disk, "put", os.path.join(HERE, "pe", "apps", name), "/apps/" + name)
    for name in ["bomb.wasm", "deep.wasm"]:
        host(disk, "put", os.path.join(HERE, "wasm", "apps", name), "/apps/" + name)
    m = Machine(disk)
    try:
        # With KVM the machine has the real processor, and most of Intel's need this.
        how = m.expect(r"programs: (page tables of their own, with (\d+) KB|this processor keeps)", 180)
        assert how[2] is None or int(how[2]) < 64, how[0]
        m.expect("ironmind> ", 180)
        # What the first leaves in memory, the second must not find.
        for attack, why in [*RING3, RING3[-1], RING3[-1]]:
            m.send(f"app attack.exe {attack} --mem 16M --wait; echo over-$((40+2))")
            out = m.expect(r"([\s\S]*?)over-42\n", 60)[1]
            assert "REACHED" not in out and re.search(why, out), f"{attack}: {out}"
        time.sleep(1)  # by now it was cleared while idle, which is another way
        m.send("app attack.exe old-memory --mem 64M --wait; echo over-$((40+2))")
        assert "was zero" in m.expect(r"([\s\S]*?)over-42\n", 60)[1]
        # An honest program that prints an empty text among others is not one of them.
        m.send("app attack.exe print-nothing --wait; echo over-$((40+2))")
        assert "exited with 0" in m.expect(r"([\s\S]*?)over-42\n", 60)[1]
        # More of them than cores, so that every core has one, and the reader shares its core.
        jobs, places = [], []
        for _ in range(8):
            m.send("app attack.exe keep-touching --mem 16M")
            jobs.append(m.expect(r"job (\d+) runs")[1])
            places.append(m.expect(r"\bat (\d+)")[1])
        # Whether it does is chance, so often.
        m.send(f"for i in $(seq 8); do for at in {' '.join(places)}; do app attack.exe read-other $at --mem 16M --wait; done; done; echo over-$((40+2))")
        out = m.expect(r"([\s\S]*?)over-42\n", 60)[1]
        assert "REACHED" not in out and out.count("page fault") >= 64, out[-900:]
        for job in jobs:
            m.send(f"kill {job}")
            m.expect(rf"\[job {job}\] stopped")
        ok(f"{len(RING3)} attacks from user mode are all contained, and none reads a running neighbour")
        m.send("for i in $(seq 20); do app attack.exe wild-calls $i --wait; done; echo over-$((40+2))")
        out = m.expect(r"([\s\S]*?)over-42\n", 120)[1]
        assert len(re.findall(r"^(done|failed): ", out, re.M)) == 20, out
        ok("20 programs that make up kernel calls end alone")
        for attack, why in WINDOWS:
            m.send(f"app winapi.exe {attack} --mem 16M --wait; echo over-$((40+2))")
            out = m.expect(r"([\s\S]*?)over-42\n", 60)[1]
            assert re.search(why, out), f"{attack}: {out}"
        ok(f"{len(WINDOWS)} Windows programs that ask the kernel for too much end alone")
        m.send("for i in $(seq 100); do app winapi.exe wild $i --mem 16M --wait; done; echo over-$((40+2))")
        out = m.expect(r"([\s\S]*?)over-42\n", 200)[1]
        ends = re.findall(r"^(done|failed): ", out, re.M)
        assert len(ends) == 100, out[-3000:]
        ok(f"100 programs that make up calls to Windows functions end alone, {ends.count('done')} of them after all 4000 calls")
        m.send("app attack.exe many-files --mem 16M --wait; discard; echo over-$((40+2))")
        out = m.expect(r"([\s\S]*?)over-42\n", 120)[1]
        assert "refused: more files" in out and "discarded" in out, out[-600:]
        ok(f"a program that makes files without end is refused after {re.search(r'(\d+) files', out)[1]}, before the kernel's memory runs out")
        m.send("app winapi.exe flood --mem 32M")
        job = m.expect(r"job (\d+) runs")[1]
        m.expect(r"\?{40}") # Arabic letters, which system messages do not show
        m.send(f"kill {job}")
        m.expect(rf"\[job {job}\] stopped", 5)
        ok("a program is stopped in the middle of a call that prints for a long time")
        # Each app leaves something behind for a list in the kernel. None of it may lie
        # in the app's memory, which is another's a moment later.
        m.send("for i in $(seq 20); do app hello --mem 8M --wait; app deep.wasm --mem 8M --wait; app bomb.wasm --mem 8M --wait; done; echo over-$((40+2))")
        assert len(re.findall(r"^done: (?:hello|deep|bomb)", m.expect(r"([\s\S]*?)over-42\n", 120)[1], re.M)) == 60
        ok("60 sandboxed apps in a row leave the kernel's memory whole")
        for _ in range(5):
            m.send("app attack.exe wait-forever")
            job = m.expect(r"job (\d+) runs")[1]
            m.expect("waiting")
            m.send(f"kill {job}")
            m.expect(rf"\[job {job}\] stopped", 5)
            m.send("app attack.exe none --wait")
            m.expect(r"\[job \d+\] done .*exited with 0") # said once its memory is back
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("a program killed inside a kernel call leaves its memory closed and usable")
    finally:
        m.stop()


def host_seconds(m):
    """Processor time QEMU has used, seen from this computer: a core that spins
    without work counts as idle inside IronMind."""
    for stat in glob.glob("/proc/[0-9]*/stat"):
        try:
            with open(stat) as f:
                name, rest = f.read().split("(", 1)[1].rsplit(")", 1)
        except OSError:
            continue  # it ended meanwhile
        fields = rest.split()
        if name.startswith("qemu-system") and int(fields[1]) == m.p.pid:
            return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    raise AssertionError("QEMU is not running")


def budgets(ok, disk):
    """Processor budgets, an idle system, and agents whose shares change."""
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        # Freed memory is cleared first, which takes longer beside other tests.
        for _ in range(12):
            first, start = host_seconds(m), time.time()
            time.sleep(5)
            busy = (host_seconds(m) - first) / (time.time() - start)
            if busy < 0.5:
                break
        assert busy < 0.5, f"an idle system keeps {busy:.1f} cores of this computer busy"
        ok(f"an idle system uses {busy:.0%} of one core")
        m.send("run spin --cpu 25%")
        job = int(m.expect(r"job (\d+) queued")[1])

        def seconds():
            m.send("ps; echo at-$((1+1))")
            out = m.expect(r"([\s\S]*?)at-2\n")[1]
            return float(re.search(rf"^ +{job} +spin .*? (\d+\.\d+)s +25%", out, re.M)[1])
        first, start = seconds(), time.time()
        m.send("sleep 6; echo slept-$((1+1))")
        m.expect("slept-2\n", 30)
        share = (seconds() - first) / (time.time() - start)
        assert 0.20 <= share <= 0.30, f"a job with 25% of a core used {share:.0%}"
        ok(f"a job with a budget of 25% of a core uses {share:.1%}")
        m.send(f"kill {job}")
        m.expect(rf"\[job {job}\] stopped")
        m.send("run bench 384 --cpu 50% --wait")
        m.expect(r"done: ", 200)
        m.send("ps")
        m.expect(r"bench +done .*50%")
        ok("a parallel job with a budget finishes")
        for wrong in ("0", "x", "99999%"):
            m.send(f"run spin --cpu {wrong}")
            m.expect("--cpu needs a part of one core")
        ok("wrong budgets are refused")
    finally:
        m.stop()


def held(ok, disk):
    """Changes to files wait for a yes, and come all together or not at all."""
    host(disk, "put", os.path.join(HERE, "pe", "apps", "hello-rust.exe"), "/apps/hello-rust.exe")
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("write /note one")
        m.send("try 'write /note two; mkdir /d; write /d/x three'")
        n = int(m.expect(r"3 changes held as (\d+)")[1])
        m.send("cat /note; ls /")
        m.expect(r"\none\n")
        assert "d/" not in m.expect(r"apps/.*\n")[0].split()
        m.send(f"review {n}")
        m.expect(r"\+ /d  - -> folder\n\+ /d/x  - -> \d+\n~ /note")
        m.expect(r"< one\n---\n> two")
        ok("held changes can be read, and the live files stay as they are")
        m.send(f"try accept {n}")
        m.expect("accept: not from inside held changes")
        m.send("try useradd mallory")
        m.expect("useradd: this cannot be held")
        m.send("write /note four")
        m.send(f"accept {n}")
        m.expect("/note was changed by somebody else meanwhile; nothing was accepted")
        m.send("ls /d")
        m.expect("ls: /d: no such file")
        m.send(f"discard {n} /note; accept {n}; cat /d/x /note")
        m.expect(r"accepted 2 changes\nthree\nfour\n")
        ok("work cannot accept itself, and a file changed meanwhile stops all of it")
        m.send("app hello-rust.exe --direct")
        m.expect(r"done hello-rust.exe exited with 0")
        m.send("cat /rust-hello.txt; review")
        m.expect("written by a program in user mode")
        ok("an app changes files at once only if its user says so")
        # Cut the power around the moment of accepting.
        random.seed(7)
        seen = []
        for cut in range(5):
            m.send(f"try 'mkdir /many{cut}; for i in $(seq 200); do echo {cut} > /many{cut}/$i; done'")
            m.expect(r"201 changes held as \d+", 120)
            m.send("accept")
            time.sleep(random.random() * 0.08)
            m.stop()
            m = Machine(disk)
            m.expect(r"disk: \d+ MB used", 180)
            m.expect("ironmind> ", 180)
            m.send(f"ls /many{cut} | wc -l; cat /many{cut}/* | sort | uniq -c; echo end-{cut}-of")
            got = m.expect(rf"\n([\s\S]*?)\nend-{cut}-of")[1]
            assert re.search(rf"(^|\n)\s*200\n\s*200 {cut}$", got) or "no such file" in got and re.search(r"(^|\n)\s*0(\n|$)", got), got
            seen.append("200" in got)
        ok(f"a power cut while accepting 200 files leaves all or none (all {sum(seen)}, none {5 - sum(seen)} of 5 times)")
    finally:
        m.stop()


def desk(ok, disk):
    """The desktop by keyboard: held changes, windows that share the screen, workspaces, themes."""
    key = lambda k: (m.monitor(f"sendkey {k} 20"), time.sleep(0.5))
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        shows(m, "20-review", "desktop", lambda at: in_front(at, "Terminal"))
        m.send("write /note one; write /b.rs 'fn main() {}'")
        m.send("try 'write /note two; write /new three'")
        m.expect("2 changes held")
        key("meta_l-r")
        shows(m, "20-review", "Review", lambda at: in_front(at, "Review"))
        m.type("a")
        for _ in range(20):
            m.send("cat /note /new")
            if m.expect(r"cat /note /new\n+(?:cat: [^\n]*\n)?(two\nthree|one)")[1] == "two\nthree":
                break
            time.sleep(0.5)
        else:
            raise AssertionError("not accepted")
        ok("held changes are read and accepted in the Review window, by keyboard")

        key("meta_l-spc")
        key("meta_l-ret")
        key("meta_l-m")
        for k in ["meta_l-ret", "meta_l-d", "meta_l-a"]:
            key(k)
        at = m.screen("21-shared")
        # No dock: the windows have its place, side by side with a gap.
        row = {at(x, 790) for x in range(8, 1272, 4)}
        assert not in_front(at, "Agents") and len(row) > 1, row
        key("meta_l-equal")
        key("meta_l-left")
        m.screen("21-shared-wider")
        key("caps_lock-2")  # held down, it works as the Windows key
        at = m.screen("22-second")
        assert in_front(at, "Terminal") is False and at(ICONS["Files"][0], 788) != ACCENT
        key("caps_lock-t")
        key("meta_l-e")
        m.screen("22-second")
        key("meta_l-1")
        ok("windows share the screen, and a second workspace has its own, see screenshots/")
        m.send("frames")
        half, most = m.expect(r"frames after input: median ([\d.]+) ms, 99% within ([\d.]+) ms").groups()
        ok(f"half of all keys show within {half} ms, 99% within {most} ms")

        before = m.screen("21-shared-wider")
        for name in ["light", "contrast"]:
            key("meta_l-l")
            at = m.screen("23-" + name)
        assert at(1000, 500) == "000000" != before(1000, 500), (at(1000, 500), before(1000, 500))
        time.sleep(6)  # it is saved every five seconds
        m.stop()
        m = Machine(disk)
        m.expect("ironmind> ", 180)
        places = [(x, y) for x in range(20, 1280, 60) for y in (45, 420, 780)]
        same = lambda now: sum(now(*p) == at(*p) for p in places) > len(places) * 0.9
        shows(m, "24-again", "the same arrangement", same)
        ok("after a power cut the windows, the workspace and the theme are as before")
    finally:
        m.stop()


def arabic(ok, disk):
    """An Arabic name typed on the Arabic keyboard in the desktop terminal."""
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        start = time.time()
        while not in_front(m.screen("13-arabic"), "Terminal"):
            assert time.time() < start + 30, "desktop was not drawn"
        m.type("mkdir /")
        m.monitor("sendkey alt-shift 20")  # to Arabic
        m.type("lvpfh")  # the keys of مرحبا
        m.monitor("sendkey alt-shift 20")  # back to English
        m.type(" /a\n")
        time.sleep(1)
        m.screen("13-arabic")
        m.send("ls /")
        m.expect("a/  .*مرحبا/")
        ok("Alt+Shift switches to Arabic, and an Arabic folder name typed in the terminal is made")
        m.send("echo بالعربي | wc -c")
        m.expect(r"\n15\n")
        ok("Arabic text goes through the shell as UTF-8")
    finally:
        m.stop()


def users(ok, disk):
    """Users, passwords, private homes, and rights checked by the kernel."""
    m = Machine(disk)
    try:
        m.expect("ironmind> ", 180)
        m.send("ls -l /")
        m.expect(r"drwxr-xr-x  root +-  etc")
        m.expect(r"drwxrwxrwx  root +-  tmp")
        m.send("useradd bob")
        m.expect("added bob, home folder /home/bob")
        m.send("passwd bob")
        m.expect("New password for bob: ")
        m.send("bobs-secret")
        m.expect("Again: ")
        m.send("bobs-secret")
        m.expect("password set for bob")
        assert "bobs-secret" not in m.log, "the password was shown"
        ok("root adds a user and sets a password that is never shown")

        m.send("su bob")
        m.expect("now bob, exit to go back")
        m.expect("bob@ironmind> ")
        m.send("whoami; echo $HOME; echo hi > /home/bob/note.txt; ls -l /home/bob")
        m.expect(r"bob\n/home/bob")
        m.expect(r"-rw-r--r--  bob  3  note.txt")
        m.send("cat /etc/users")
        m.expect("cat: /etc/users: permission denied")
        m.send("echo x > /etc/x")
        m.expect("permission denied")
        m.send("chmod 600 /home/bob/note.txt; ls -l /home/bob")
        m.expect(r"-rw-------  bob  3  note.txt")
        ok("bob writes in his home only, cannot read the password list")

        m.send("exit")
        m.expect("back to root")
        m.send("passwd")
        m.expect("New password for root: ")
        m.send("root-secret")
        m.send("root-secret")
        m.expect("new shells now start as guest")
        m.send("su guest")
        m.expect("guest@ironmind> ")
        m.send("cat /home/bob/note.txt")
        m.expect("permission denied")
        m.send("find / -name note.txt; echo found-end")
        m.expect("found-end")
        assert "/home/bob/note.txt" not in m.log[m.log.rfind("find / -name"):], "find shows a private file"
        m.send("su bob")
        m.expect("Password: ")
        m.send("wrong-guess")
        m.expect("su: wrong password", 20)
        m.send("su bob")
        m.expect("Password: ")
        m.send("bobs-secret")
        m.expect("bob@ironmind> ")
        m.send("cat /home/bob/note.txt")
        m.expect("hi")
        m.send("tree /home")
        m.expect(r"note.txt")
        ok("guest is kept out of bob's home, su needs bob's password")
        m.send("exit")
        m.send("exit")
        m.send("shutdown")
        m.p.wait(60)

        m = Machine(disk)
        m.expect("shells start as guest", 180)
        m.expect("guest@ironmind> ")
        m.send("touch /new.txt")
        m.expect("permission denied")
        m.send("su")
        m.expect("Password: ")
        m.send("root-secret")
        m.expect("now root")
        m.send("touch /new.txt; ls /new.txt")
        m.expect("/new.txt")
        ok("after a restart shells start as guest, and root needs its password")
    finally:
        m.stop()


def host(*args):
    """Use the disk tool on this computer, while IronMind is off."""
    return subprocess.run(["./disk.sh", *map(str, args)], cwd=HERE, check=True, capture_output=True, text=True).stdout


def after_restart(m, ok):
    m.expect(r"disk: \d+ MB used of 6\d MB", 180)
    m.send("cat /todo.txt")
    m.expect(r"buy more ram\nthen rest\n")
    m.send("run infer")
    correct = int(m.expect(r"\[job 1\] done loaded network: .* (\d+)/256 new points", 60)[1])
    assert correct >= 235, correct
    ok(f"after a restart the files are there, and the saved network gets {correct}/256 new points right")
    m.screen("8-restarted")
    m.send("mkdir /a")
    m.send("mv /todo.txt /a/list.txt")
    m.send("cat /a/list.txt")
    m.expect(r"buy more ram\nthen rest\n")
    m.send("rm /a")
    m.expect("rm: .*the folder is not empty")
    m.send("rm /a/list.txt")
    m.send("rm /a")
    m.send("ls")
    m.expect(r"apps/  big\.bin  etc/  home/  models/  tmp/\nironmind> ")
    ok("files can be moved and deleted")


def blank_disk(m, ok, path):
    m.expect("disk: the disk has no IronMind file system", 180)
    m.expect("ironmind> ")
    m.send("write /x hello")
    m.expect("write: .*the disk has no IronMind file system")
    m.send("format")
    m.expect("format: this erases everything")
    with open(path, "rb") as f:
        assert not f.read().strip(b"\0"), "an unknown disk was written to"
    m.send("format --erase")
    m.expect("the disk is now empty")
    m.send("write /x hello")
    m.send("cat /x")
    m.expect(r"\nhello\n")
    ok("an unknown disk is left alone until the user formats it")


def chat(m, ok):
    """Talk to a real model, from the shell and in the Chat window."""
    m.expect("ironmind> ", 180)
    m.send("write /note.txt hello")
    m.send("chat /note.txt")
    m.expect("chat: that is not a GGUF model file")
    m.send("ask hello")
    m.expect("ask: no model is loaded")
    m.send("chat")
    budget = int(m.expect(r"job 1 loads /models/test.gguf, using up to (\d+) MB", 60)[1])
    seconds = m.expect(r"\[job 1\] /models/test.gguf is ready after ([\d.]+) s", 900)[1]
    m.send("chat")
    m.expect("chat: a model is already loaded")
    m.send("ps")
    peak = int(m.expect(r" 1  chat +running +high +(\d+)K")[1]) >> 10
    assert peak <= budget, (peak, budget)
    ok(f"loads a model in {seconds} s, with {peak} of {budget} MB used")

    m.send("ask What is the capital of France?")
    m.expect(r"Paris", 900)
    speed = m.expect(r"\(\d+ tokens, ([\d.]+) per second, first after \d+ ms\)", 900)[1]
    ok(f"answers a question correctly, {speed} tokens per second")

    m.pointer = (640, 400)
    m.click(*ICONS["Chat"])
    m.type("which country is that city in?\n")  # needs the earlier messages
    time.sleep(1)
    m.send("run train")
    m.expect(r"\[job 2\] done", 900)
    ok("trains a network while the model answers")
    start = time.time()
    while True:
        at = m.screen("9-chat")
        if at(754, 656) == ACCENT:  # the Send button is active again
            break
        assert time.time() < start + 900, "no end to the answer"
        time.sleep(3)
    ok("answers in the Chat window, see screenshots/9-chat.png")

    m.type("count to one hundred\n")
    time.sleep(3)
    m.click(787, 663)  # Stop
    start = time.time()
    while m.screen("10-stopped")(754, 656)[0] != "f":  # lighter under the pointer
        assert time.time() < start + 120, "the answer was not stopped"
    m.click(697, 143)  # New chat
    ok("an answer can be stopped")
    m.send("agents 8")
    m.expect(r"\n\(8 agents: \d+ tokens in", 900)
    ok("eight agents share the chat's model and memory")
    # Agents that join while others work, with shares of their own.
    m.send("for i in $(seq 12); do agent Count from 1 to 200, one number per line.; done")
    m.expect(r"agent 19 is at work") # 0 to 7 are the ones before
    m.send("agent share 9 4; agent pause 11; echo set-$((1+1))")
    m.expect(r"set-2\n")

    def table():
        m.send("agents; echo listed-$((1+1))")
        out = m.expect(r"([\s\S]*?)listed-2\n", 60)[1]
        return {int(n): (state, int(share), int(tokens)) for n, state, share, tokens in
                re.findall(r"^ *(\d+) (\w+) +(\d) +(\d+) ", out, re.M)}
    before = table()
    time.sleep(6)
    after = table()
    got = {n: after[n][2] - before[n][2] for n in after}
    others = [got[n] for n in got if n > 7 and n not in (9, 11)]
    assert after[11][0] == "paused" and got[11] <= 1, (before, after)
    assert after[9][1] == 4 and got[9] > 1.2 * max(others) and min(others) > 0, got
    ok(f"with 12 agents, one with four shares wrote {got[9]} tokens, the others {min(others)} to {max(others)}, a paused one {got[11]}")
    m.send("agent resume 11; for i in $(seq 8 19); do agent stop $i; done")
    m.expect(r"\[agents\] \d+ agents: ", 120)
    m.send("agent show 9")
    m.expect(r"\(stopped, \d+ tokens\)")
    m.send("ask Say hi.")
    m.expect(r"tokens, [\d.]+ per second", 300)
    ok("agents stop, and the chat answers again")
    m.send("agent show 1")
    answer = m.expect(r"agent show 1\n([\s\S]*?\(done, \d+ tokens\))")[1]
    m.send("kill 1")
    m.expect(r"\[job 1\] stopped")
    m.send("mem")
    m.expect(r"AI job pool +0 MB used")
    m.screen("11-models")
    ok("unloading the model returns all memory")
    m.send("app winapi.exe /models/test.gguf --mem 600M --wait")
    m.expect("read the file")
    ok("a Windows program opens a file that is larger than the kernel's own memory")
    m.send("agent show 1")
    again = m.expect(r"agent show 1\n([\s\S]*?\(done, \d+ tokens\))")[1]
    assert again == answer, (answer, again)
    ok("an agent's answer is still the same after another program had the model's memory")

    m.send("write /models/test.gguf.sha256 " + "0" * 64)
    m.send("chat")
    m.expect(r"\[job \d+\] done could not load /models/test\.gguf: the file is not the one its \.sha256 file pins", 900)
    m.send("mem")
    m.expect(r"AI job pool +0 MB used")
    ok("a model that does not match its pinned SHA-256 is refused")


def chat_test(ok, model):
    disk = os.path.join(tempfile.mkdtemp(), "chat.img")
    host(disk, "create", os.path.getsize(model) * 3 // 2 >> 20)
    host(disk, "put", model, "/models/test.gguf")
    host(disk, "put", os.path.join(HERE, "pe", "apps", "winapi.exe"), "/apps/winapi.exe")
    # Pinned to its SHA-256, which IronMind checks while loading.
    pin = os.path.join(os.path.dirname(disk), "pin")
    with open(model, "rb") as f, open(pin, "w") as out:
        out.write(hashlib.file_digest(f, "sha256").hexdigest() + "  test.gguf\n")
    host(disk, "put", pin, "/models/test.gguf.sha256")
    m = Machine(disk)
    try:
        chat(m, ok)
    except AssertionError as e:
        m.screen("failed")
        print(f"FAILED: {e}\n--- last output ---\n{m.log[-3000:]}")
        sys.exit(1)
    finally:
        m.stop()
        os.remove(disk)


def spin_shares(m, ids, seconds=6):
    """Start an endless job for each of ids, and return how much of a core each
    got: CPU time in ps against IronMind's own clock, over a few seconds."""
    for i in ids:
        m.send("run spin")
        m.expect(f"job {i} queued")
    time.sleep(2)

    def sample():
        m.send("uptime")
        now = float(m.expect(r"up (\d+\.\d{3}) s")[1])
        m.send("ps")
        used = [float(m.expect(rf" {i}  spin +running .*? (\d+\.\d\d)s")[1]) for i in ids]
        return now, used

    start, before = sample()
    time.sleep(seconds)
    end, after = sample()
    for i in ids:
        m.send(f"kill {i}")
        m.expect(rf"\[job {i}\] stopped")
    return [(b - a) / (end - start) for a, b in zip(before, after)]


def main():
    ok = lambda s: print("ok  ", s, flush=True)
    model = os.environ.get("MODEL")
    if "chat" in sys.argv:
        return chat_test(ok, model)
    if "fix" in sys.argv:
        return fix(ok, model)
    if "team" in sys.argv:
        return team(ok, model)
    for name, test in {"users": users, "arabic": arabic, "apps": apps, "windows": windows, "held": held, "desk": desk, "rights": rights, "builds": builds, "attacks": attacks, "budgets": budgets, "net": network, "music": music}.items():
        if name in sys.argv:
            with tempfile.TemporaryDirectory() as folder:
                host(os.path.join(folder, "disk.img"), "create", 32)
                return test(ok, os.path.join(folder, "disk.img"))
    folder = tempfile.mkdtemp()
    disk, blob = os.path.join(folder, "disk.img"), os.path.join(folder, "big.bin")
    with open(blob, "wb") as f:
        f.write(random.Random(1).randbytes(3_000_001))
    host(disk, "create", 64)
    host(disk, "put", blob, "/big.bin")
    m = Machine(disk)
    try:
        pool, cores = map(int, m.expect(r"(\d+) MB for AI jobs, (\d+) processor cores", 180).groups())
        # As many as qemu.sh gives the machine.
        given = int(os.environ.get("CORES") or min(8, os.cpu_count()))
        assert cores == given, f"{cores} of {given} cores started"
        m.expect("ironmind> ")
        ok(f"boots on {cores} cores, {pool} MB for AI jobs")

        n = desktop(m, ok)
        m.send("run train")
        correct = int(m.expect(rf"\[job {n + 1}\] done loss [\d.]+, (\d+)/256 correct", 120)[1])
        assert correct >= 243, correct
        ok(f"trains a network, {correct}/256 correct")

        m.send("run bench 128")
        ok("vector benchmark, " + m.expect(rf"\[job {n + 2}\] done .*: ([\d.]+ GFLOPS)")[1])

        m.send("run hog --mem 12M")
        m.expect(rf"\[job {n + 3}\] failed memory allocation of \d+ bytes failed")
        ok("budget stops a job that asks for too much")

        m.send("run spin")
        m.expect(f"job {n + 4} queued")
        m.send("run spin --prio high")
        m.expect(f"job {n + 5} queued")
        m.send("run train")
        m.expect(rf"\[job {n + 6}\] done", 240)
        m.send("uptime")
        m.expect(r"\d+\.\d{3} s")
        ok("shell and training keep running next to two endless jobs")

        # Vector registers must survive switching between jobs that use them.
        m.send("run train")
        m.send("run train")
        a = m.expect(rf"\[job ({n + 7}|{n + 8})\] done (loss [\d.]+, \d+/256)", 400)[2]
        b = m.expect(rf"\[job ({n + 7}|{n + 8})\] done (loss [\d.]+, \d+/256)", 400)[2]
        assert a == b and f", {correct}/256" in a, (a, b)
        ok("two networks train at once with identical results")

        m.send(f"kill {n + 4}")
        m.expect(rf"\[job {n + 4}\] stopped")
        m.send(f"kill {n + 5}")
        m.expect(rf"\[job {n + 5}\] stopped")
        m.send("mem")
        m.expect(r"AI job pool +0 MB used")
        ok("killed jobs return all memory")

        shares = spin_shares(m, (n + 9, n + 10))
        if cores >= 3:
            # Each has a core of its own, next to the shell and desktop.
            assert min(shares) >= 0.85, (shares, cores)
        else:
            # They share with each other and the desktop: evenly, and most of it.
            assert sum(shares) >= 0.5 * cores and min(shares) >= 0.8 * max(shares), (shares, cores)
        ok(f"two endless jobs on {cores} cores each get {' and '.join(f'{s:.2f}' for s in shares)} of a core")

        big = pool * 6 // 10
        for i in (n + 11, n + 12):
            m.send(f"run spin --mem {big}M")
            m.expect(f"job {i} queued")
        m.send("ps")
        m.expect(rf" {n + 11}  spin +running")
        m.expect(rf" {n + 12}  spin +queued")
        m.send(f"kill {n + 11}")
        m.expect(rf"\[job {n + 11}\] stopped")
        # The report comes just before the kernel starts who waits: `ps` can be faster.
        for _ in range(10):
            m.send("ps")
            if m.expect(rf" {n + 12}  spin +(running|queued)")[1] == "running":
                break
            time.sleep(0.5)
        else:
            raise AssertionError("the waiting job did not start within 5 s")
        ok("a job that does not fit waits, then starts")

        m.send("run spin --mem 900G")
        m.expect("run: budget is larger")
        m.send("nonsense")
        m.expect("nonsense: command not found")
        ok("bad input is rejected")

        m.send("shutdown")
        m.p.wait(30)
        ok("shuts down")

        m = Machine(disk)
        after_restart(m, ok)
        m.send("cp /big.bin /copy.bin")
        m.send("shutdown")
        m.p.wait(60)
        host(disk, "get", "/copy.bin", blob + ".back")
        assert open(blob, "rb").read() == open(blob + ".back", "rb").read()
        ok("a 3 MB file copied in IronMind is identical on this computer")

        for delay in (0.1, 0.4, 0.9, 1.7):
            m = Machine(disk)
            m.expect("ironmind> ", 180)
            for i in range(60):
                m.send(f"cp /big.bin /copy{i % 4}.bin")
            time.sleep(delay)
            m.stop()
            # big, copy, up to four numbered copies, the model, /etc/users and the desktop. More
            # would mean that fast input was garbled on the way to the shell.
            count = int(host(disk, "check").split()[0])
            assert 4 <= count <= 9, host(disk, "ls")
        ok(f"power cuts while writing damage nothing: {count} files are intact")

        blank = os.path.join(folder, "blank.img")
        with open(blank, "wb") as f:
            f.truncate(32 << 20)
        m = Machine(blank)
        blank_disk(m, ok, blank)
        m.stop()

        # QEMU sends movements to the newest mouse, here the USB one.
        m = Machine(blank, "-machine", "vmport=off", "-device", "usb-mouse,bus=usb.0")
        m.expect("ironmind> ", 180)
        time.sleep(3)
        m.pointer = (640, 400)
        m.click(*ICONS["Chat"])
        at = m.screen("12-plain-mouse")
        assert in_front(at, "Chat"), at(ICONS["Chat"][0], 788)
        m.send("lsusb")
        ok("a USB mouse, which only reports movements, works too, "
           + m.expect(r"mouse +([1-9]\d* reports)")[1])
        m.stop()

        music(ok, blank)
    except (AssertionError, subprocess.TimeoutExpired, subprocess.CalledProcessError) as e:
        print(f"FAILED: {e} {getattr(e, 'stderr', '')}\n--- last output ---\n{m.log[-3000:]}")
        sys.exit(1)
    finally:
        m.p.stdin.close()
        subprocess.run(["pkill", "-P", str(m.p.pid)])
        m.p.kill()
    if model:
        chat_test(ok, model)
    else:
        print("skipped: chatting with a model, because MODEL is not set")
    print("ALL PASSED")


if __name__ == "__main__":
    main()
