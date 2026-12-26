"""Draws the README's architecture diagrams as SVG, in the dashboard's dark style.
    python3 tools/diagrams.py   (writes diagrams/*.svg)"""
import os
from html import escape

OUT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "diagrams")
BG, PANEL, LINE, FG, MUTED = "#0f1420", "#171e2e", "#263049", "#e8ecf4", "#8a94ab"
TEAL, VIOLET, BLUE, AMBER, ROSE, GREEN = "#4fd1c5", "#a78bfa", "#63b3ed", "#f6ad55", "#f687b3", "#68d391"
FONT = "Segoe UI, Helvetica, Arial, sans-serif"


class Svg:
    def __init__(self, w: int, h: int, label: str):
        self.parts: list[str] = []
        self.add(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
                 f'font-family="{FONT}" role="img" aria-label="{escape(label)}">')
        self.add('<defs>'
                 '<marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">'
                 f'<path d="M0,0 L10,5 L0,10 z" fill="{MUTED}"/></marker>'
                 '<filter id="glow" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="6"/></filter>'
                 '</defs>')
        self.add(f'<rect width="{w}" height="{h}" rx="16" fill="{BG}"/>')

    def add(self, s: str) -> None:
        self.parts.append(s)

    def text(self, x, y, s, size=13, color=FG, weight=400, anchor="start") -> None:
        self.add(f'<text x="{x:.0f}" y="{y:.0f}" font-size="{size}" fill="{color}" font-weight="{weight}" '
                 f'text-anchor="{anchor}">{escape(s)}</text>')

    def title(self, s: str, sub: str) -> None:
        self.text(32, 46, s, 22, FG, 600)
        self.text(32, 70, sub, 13, MUTED)

    def panel(self, x, y, w, h, color=None, label=None) -> None:
        self.add(f'<rect x="{x:.0f}" y="{y:.0f}" width="{w:.0f}" height="{h:.0f}" rx="12" fill="{PANEL}" '
                 f'stroke="{color or LINE}" stroke-opacity="{0.55 if color else 1}"/>')
        if label:
            self.text(x + 16, y + 24, label, 12, color or MUTED, 600)

    def chip(self, x, y, w, h, name, sub, color, glow=False) -> None:
        if glow:
            self.add(f'<rect x="{x:.0f}" y="{y:.0f}" width="{w:.0f}" height="{h:.0f}" rx="10" fill="{color}" '
                     'opacity="0.35" filter="url(#glow)"/>')
        self.add(f'<rect x="{x:.0f}" y="{y:.0f}" width="{w:.0f}" height="{h:.0f}" rx="10" fill="{PANEL}"/>')
        self.add(f'<rect x="{x:.0f}" y="{y:.0f}" width="{w:.0f}" height="{h:.0f}" rx="10" fill="{color}" '
                 f'fill-opacity="0.12" stroke="{color}" stroke-opacity="0.8"/>')
        self.add(f'<rect x="{x:.0f}" y="{y + 8:.0f}" width="4" height="{h - 16:.0f}" rx="2" fill="{color}"/>')
        if sub:
            self.text(x + 14, y + h / 2 - 3, name, 13, FG, 600)
            self.text(x + 14, y + h / 2 + 14, sub, 11, MUTED)
        else:
            self.text(x + 14, y + h / 2 + 5, name, 13, FG, 600)

    def arrow(self, x1, y1, x2, y2, label=None, label_at=None) -> None:
        self.add(f'<path d="M{x1:.0f},{y1:.0f} L{x2:.0f},{y2:.0f}" stroke="{MUTED}" stroke-width="1.6" '
                 'fill="none" marker-end="url(#arrow)"/>')
        if label:
            lx, ly = label_at or ((x1 + x2) / 2, (y1 + y2) / 2 - 10)
            self.text(lx, ly, label, 11, MUTED, 400, "middle")

    def curve(self, d: str, color: str) -> None:
        self.add(f'<path d="{d}" stroke="{color}" stroke-width="1.6" fill="none" stroke-dasharray="5 5" '
                 'marker-end="url(#arrow)"/>')

    def save(self, name: str) -> None:
        self.add("</svg>")
        os.makedirs(OUT, exist_ok=True)
        with open(os.path.join(OUT, name), "w", encoding="utf-8", newline="\n") as f:
            f.write("\n".join(self.parts))


def row(s: Svg, x, y, w, h, items, color, glow=False, gap=12) -> None:
    cw = (w - gap * (len(items) - 1)) / len(items)
    for i, (name, sub) in enumerate(items):
        s.chip(x + i * (cw + gap), y, cw, h, name, sub, color, glow)


def architecture() -> None:
    s = Svg(980, 690, "IronMind architecture: apps, crates, kernel, drivers, hardware")
    s.title("IronMind architecture", "Everything above the kernel is a plain Rust crate, tested on Linux with cargo test.")
    layers = [
        ("WHAT YOU RUN", TEAL, [("Desktop", "16 apps"), ("Shell", "140 commands"), ("WebAssembly", "sandboxed"),
                                ("Windows .exe", "ring 3"), ("AI jobs", "chat · agents · train")]),
        ("CRATES WITHOUT HARDWARE ACCESS", VIOLET, [("ui", "drawing"), ("sh", "shell"), ("llm", "transformer"),
                                                    ("ai", "admission"), ("fs", "crash-safe"), ("team", "agents"), ("pe", "Windows"), ("wasm", "sandbox"),
                                                    ("seal", "crypto"), ("pack", "packages")]),
        ("KERNEL · RUST · NO_STD", BLUE, [("Scheduler", "tasks, jobs, budgets"), ("Memory", "an arena per job"),
                                          ("User mode", "GDT, TSS, rights"), ("Helper cores", "shared AVX2 math"),
                                          ("Team", "work for others"), ("Users", "and rights")]),
        ("DRIVERS", AMBER, [("NVMe", "8 reads a doorbell"), ("Network", "virtio, TCP/IP"),
                            ("USB", "keyboard, mouse"), ("AC97 sound", None),
                            ("Framebuffer", "4 buffers"), ("APIC timer", "100 to 1000 Hz")]),
    ]
    y = 96
    for label, color, items in layers:
        if y > 96:
            s.arrow(490, y - 20, 490, y - 2)
        s.panel(32, y, 916, 112, color, label)
        row(s, 48, y + 38, 884, 58, items, color, glow=(color == TEAL))
        y += 134
    s.arrow(490, y - 20, 490, y - 2)
    s.add(f'<rect x="32" y="{y}" width="916" height="52" rx="12" fill="#1b2233" stroke="{LINE}"/>')
    s.text(490, y + 32, "x86-64 PC or virtual machine · UEFI", 14, FG, 600, "middle")
    s.save("architecture.svg")


def boot() -> None:
    s = Svg(980, 330, "IronMind boot, from UEFI to the desktop in about one second")
    s.title("From power on to the desktop", "About one second, on 8 cores in KVM.")
    steps = [("UEFI firmware", None), ("Find the screen", "exit boot services"), ("Take memory", "largest free block"),
             ("SSE and AVX", "save areas"), ("Interrupts", "APIC timer, 100 Hz"), ("Helper cores", "start them all"),
             ("User mode", "GDT, TSS, gate 36"), ("Scheduler", "shell, team, desktop"), ("NVMe", "and file system"),
             ("Desktop", "ready in ~1 s")]
    colors = [MUTED, BLUE, BLUE, BLUE, BLUE, BLUE, VIOLET, VIOLET, AMBER, TEAL]
    w, h, gap = 168, 62, 20
    for i, ((name, sub), c) in enumerate(zip(steps, colors)):
        r, k = divmod(i, 5)
        x = 32 + (k if r == 0 else 4 - k) * (w + gap)
        y = 100 + r * 110
        s.chip(x, y, w, h, name, sub, c, glow=(i == 9))
        s.add(f'<circle cx="{x + w - 16:.0f}" cy="{y + 16:.0f}" r="9" fill="{BG}" stroke="{c}"/>')
        s.text(x + w - 16, y + 20, str(i + 1), 10, c, 600, "middle")
        if i == 9:
            break
        if k == 4:
            s.arrow(x + w / 2, y + h + 2, x + w / 2, y + 110 - 2)
        elif r == 0:
            s.arrow(x + w + 2, y + h / 2, x + w + gap - 2, y + h / 2)
        else:
            s.arrow(x - 2, y + h / 2, x - gap + 2, y + h / 2)
    s.save("boot.svg")


def model() -> None:
    s = Svg(980, 470, "How IronMind loads a language model and writes each token")
    s.title("A language model answering", "Qwen2.5-Coder 0.5B: loaded in 0.33 s, then about 26 ms a token.")
    s.panel(32, 92, 420, 340, BLUE, "LOADING · 0.33 s")
    load = [("NVMe reads", "8 × 512 KB per doorbell"), ("CRC-32 on every core", "PCLMULQDQ, 64 bytes a step"),
            ("Convert weights", "packed as in the file, all cores"), ("Model in 1 GB pages", "few TLB misses")]
    for i, (n, sub) in enumerate(load):
        s.chip(52, 128 + i * 74, 380, 56, n, sub, BLUE)
        if i < 3:
            s.arrow(242, 186 + i * 74, 242, 200 + i * 74)
    s.panel(500, 92, 448, 340, TEAL, "EACH TOKEN · ~26 ms · up to 8 agents a pass")
    tok = [("24 layers", "attention and MLP, AVX2 on every core"), ("Vocabulary guess", "top 2 bits, a quarter of the bytes"),
           ("2,048 best rows", "scored exactly"), ("Sample", "from the 20 most likely")]
    for i, (n, sub) in enumerate(tok):
        s.chip(520, 128 + i * 74, 330, 56, n, sub, TEAL, glow=(i == 0))
        if i < 3:
            s.arrow(685, 186 + i * 74, 685, 200 + i * 74)
    s.curve("M852,378 C892,378 892,156 852,156", ROSE)
    s.text(900, 258, "drafts", 11, ROSE, 600)
    s.text(900, 273, "up to 4", 11, ROSE)
    s.arrow(454, 262, 498, 262)
    s.text(490, 456, "Text appears as it is written; agents' answers are checked byte for byte against Linux.", 12, MUTED, 400, "middle")
    s.save("model.svg")


def jobs() -> None:
    s = Svg(980, 400, "Life of an AI job in IronMind")
    s.title("Tasks and jobs", "A job starts only when its whole memory budget fits, so a running job never waits for memory.")
    s.chip(40, 196, 150, 62, "Queued", "run · app · chat", MUTED)
    s.chip(300, 196, 170, 62, "Running", "budget fits in memory", TEAL, glow=True)
    for name, sub, c, y in [("Done", "finished", GREEN, 110), ("Failed", "over budget, fault", ROSE, 196),
                            ("Stopped", "kill, Stop button", AMBER, 282)]:
        s.chip(580, y, 170, 62, name, sub, c)
        s.arrow(472, 227, 578, y + 31)
        s.arrow(752, y + 31, 818, 227)
    s.arrow(192, 227, 298, 227, label="budget fits")
    s.curve("M115,260 C115,360 560,372 610,346", AMBER)
    s.text(330, 376, "kill while queued", 11, AMBER, 400, "middle")
    s.chip(820, 196, 128, 62, "Memory back", "in one step", BLUE)
    s.save("jobs.svg")


def gpu() -> None:
    s = Svg(980, 370, "Plan for GPUs: IronMind schedules, a small Linux VM drives the card")
    s.title("GPUs: the plan", "A Linux driver in a small Linux of its own, behind a wall. Planned, not built.")
    s.panel(32, 92, 420, 236, TEAL, "IRONMIND")
    s.chip(52, 128, 180, 62, "Chat job", "GPU budget 4 GB", TEAL)
    s.chip(52, 226, 180, 62, "Training job", "GPU budget 8 GB", TEAL)
    s.chip(282, 176, 150, 62, "GPU queue", "budgets, order", TEAL, glow=True)
    s.arrow(234, 159, 280, 196, label="whole steps", label_at=(318, 160))
    s.arrow(234, 257, 280, 220)
    s.panel(512, 92, 230, 236, VIOLET, "SMALL LINUX VM")
    s.chip(532, 176, 190, 62, "nvdriver", "and CUDA", VIOLET)
    s.arrow(434, 207, 530, 207, label="shared memory", label_at=(482, 192))
    s.chip(800, 176, 148, 62, "GPU", "IOMMU passthrough", AMBER)
    s.arrow(724, 207, 798, 207)
    s.text(490, 354, "A crash in the driver takes down only its virtual machine.", 12, MUTED, 400, "middle")
    s.save("gpu.svg")


def team() -> None:
    s = Svg(980, 590, "A team of IronMind machines: greetings between all, commands from one to the others, answers back")
    s.title("Many machines, one team", "No server: each machine finds the others by itself, gives them work and takes work from them.")
    s.panel(32, 92, 316, 300, TEAL, "DESKTOP · 5.4 MB · iron-4d01")
    for i, (name, sub) in enumerate([("tell all run train", "every other machine at once"),
                                     ("tell any run bench", "the one with the most time"),
                                     ("ask What is a mutex?", "the one with a language model")]):
        s.chip(52, 130 + i * 84, 276, 62, name, sub, TEAL, glow=(i == 0))
    for i, (name, a, b) in enumerate([("iron-4d02", ("Trains", "as guest"), ("Its shell", "clean each time")),
                                      ("iron-4d03", ("Trains", "as guest"), ("Its shell", "clean each time")),
                                      ("iron-4d04", ("Trains", "as guest"), ("Language model", "answers for all"))]):
        y = 92 + i * 104
        color = VIOLET if i == 2 else BLUE
        s.panel(600, y, 348, 92, color, f"NODE · 3.8 MB · {name}")
        s.chip(616, y + 34, 152, 46, *a, color)
        s.chip(780, y + 34, 152, 46, *b, color)
        s.arrow(352, 148 + i * 88, 596, y + 40)
        s.curve(f"M596,{y + 62} L354,{170 + i * 88}", GREEN)
    s.text(474, 197, "commands, encrypted", 11, FG, 600, "middle")
    s.text(474, 212, "TCP, only when needed", 11, MUTED, 400, "middle")
    s.text(474, 294, "signed greetings", 11, GREEN, 600, "middle")
    s.text(474, 309, "UDP, every second, between all", 11, MUTED, 400, "middle")
    s.panel(32, 412, 916, 126, AMBER, "ONE REQUEST, STEP BY STEP")
    steps = [("Two random numbers", "new keys each time"), ("The command", "encrypted, signed"),
             ("Runs as guest", "in a shell of its own"), ("The output", "back as it comes"),
             ("Clean shell", "for the next caller")]
    for i, (name, sub) in enumerate(steps):
        x = 48 + i * 180
        s.chip(x, 452, 164, 62, name, sub, AMBER)
        if i < 4:
            s.arrow(x + 165, 483, x + 179, 483)
    s.text(490, 568, "Whoever has the team's key can run commands on every machine, as guest. The encryption is tested, not audited.",
           12, MUTED, 400, "middle")
    s.save("team.svg")



GROUND, PLATE, EDGE, IRON, MIND, INK = "#0b0d12", "#12151c", "#2a303d", "#f47b3c", "#3fe0f0", "#e9ecf2"


def hexagon(cx, cy, r) -> str:
    """Corners of a hexagon that stands on a tip, like the logo."""
    return " ".join(f"{cx + r * x:.1f},{cy + r * y:.1f}" for x, y in
                    ((0, -1), (.866, -.5), (.866, .5), (0, 1), (-.866, .5), (-.866, -.5)))


def cell(s: Svg, cx, cy, r, color, strength=0.14) -> None:
    s.add(f'<polygon points="{hexagon(cx, cy, r)}" fill="{PLATE}"/>')
    s.add(f'<polygon points="{hexagon(cx, cy, r)}" fill="{color}" fill-opacity="{strength}" stroke="{color}" '
          'stroke-width="2" stroke-linejoin="round"/>')


def highlights() -> None:
    """The main numbers around the logo. They come from docs/benchmarks.md."""
    s = Svg(920, 452, "IronMind in numbers. A chat next to 4 busy programs keeps 98% of its speed, on Linux 51%. "
            "8 agents at once: 122 tokens per second, Linux 42 as programs of their own. A program cut off from the rest starts in 2.1 ms, with bubblewrap on Linux in 6.2 ms. "
            "A command to 11 machines: 32 ms. A node boots with 96 MB. One chat alone: 38.8 tokens per second, Linux 41.1.")
    s.add(f'<rect width="920" height="452" rx="16" fill="{GROUND}"/>')
    r, dx = 116, 212
    top = [("98%", "chat speed kept", "beside 4 busy programs", "Linux 51%", IRON),
           ("122", "tokens/s, 8 agents", "sharing one model", "Linux 42, unshared", IRON),
           ("2.1 ms", "a safe start", "of a cut-off program", "bubblewrap 6.2 ms", IRON),
           ("32 ms", "a command", "to 11 other machines", "Linux not measured", MIND)]
    low = [("96 MB", "of memory", "boots a node", "no disk needed", MIND), None,
           ("38.8", "tokens/s, one chat", "alone on the PC", "Linux 41.1 wins", MUTED)]
    cells = [(460 + (i - 1.5) * dx, 134, c) for i, c in enumerate(top)] + [(460 + (i - 1) * dx, 318, c) for i, c in enumerate(low)]
    for cx, cy, c in cells:
        if c is None:
            with open(os.path.join(os.path.dirname(OUT), "logo.svg"), encoding="utf-8") as f:
                logo = f.read().strip()
            size = 2 * r * 256 / 250.8
            s.add(logo.replace('width="256" height="256"', f'x="{cx - size / 2:.1f}" y="{cy - size / 2:.1f}" width="{size:.1f}" height="{size:.1f}"'))
            continue
        number, what, more, linux, color = c
        cell(s, cx, cy, r, color)
        s.text(cx, cy - 18, number, 38, INK, 700, "middle")
        s.text(cx, cy + 10, what, 16, INK, 600, "middle")
        s.text(cx, cy + 31, more, 15, "#a6adbd", 400, "middle")
        s.text(cx, cy + 60, linux, 15, "#a6adbd" if color == MUTED else color, 600, "middle")
    s.save("highlights.svg")


def roadmap() -> None:
    """The council's plan. It comes from docs/interface-and-speed-plan.md."""
    s = Svg(920, 300, "The plan in five steps. Built: 0 Measure, a command for every number. 1 Feel, keys show within a frame. "
            "2 Agents, 32 at once. 4 Mixed work, the screen is the scheduler. Next: 3 Swarm, agents on several PCs.")
    s.add(f'<rect width="920" height="300" rx="16" fill="{GROUND}"/>')
    s.text(32, 40, "The plan in five steps", 20, INK, 600)
    s.text(888, 40, "Four of five are built", 15, "#a6adbd", 400, "end")
    steps = [("0", "Measure", "a command for", "every number", IRON), ("1", "Feel", "keys show", "within a frame", IRON),
             ("2", "Agents", "32 at once,", "with shares", IRON), ("3", "Swarm", "next: agents", "over real PCs", MUTED),
             ("4", "Mixed work", "the screen is", "the scheduler", IRON)]
    for i, (n, name, a, b, color) in enumerate(steps):
        cx = 100 + 180 * i
        if i:
            s.add(f'<path d="M{cx - 126},122 L{cx - 54},122" stroke="{EDGE}" stroke-width="4" stroke-linecap="round"/>')
        cell(s, cx, 122, 52, color)
        s.text(cx, 133, n, 32, INK, 700, "middle")
        s.text(cx, 208, name, 18, INK, 600, "middle")
        s.text(cx, 234, a, 15, "#a6adbd", 400, "middle")
        s.text(cx, 255, b, 15, "#a6adbd", 400, "middle")
    s.save("roadmap.svg")


if __name__ == "__main__":
    for draw in (architecture, boot, model, jobs, gpu, team, highlights, roadmap):
        draw()
    print("wrote", sorted(os.listdir(OUT)))
