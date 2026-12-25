#!/usr/bin/python3
"""End-to-end tests: real apps, real drags, in throwaway compositors (tests/nest) that never touch the desktop.

  tests/e2e.py [GROUP...] [--keep]     groups run in parallel; screenshots of failures go to target/e2e/
"""
import concurrent.futures as cf
import http.server
import json
import os
import re
import shutil
import signal
import struct
import subprocess as sp
import sys
import threading
import time
import traceback
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NEST = ROOT / "tests/nest/nest"
OUT = ROOT / "target/e2e"
BIN = Path(os.environ.get("ANYDROP", ROOT / "target/debug/anydrop"))
A, B, SRC, SINK, SHELF = (320, 200), (920, 200), (1550, 260), (1550, 760), (1915, 540)
PASTE_A = (320, 60 + 500 - 62)
NAME_A = (320, PASTE_A[1] - 56)


def png(w=160, h=100, seed=1):
    rows = b"".join(b"\0" + bytes((x * seed + y * 3) % 256 for x in range(w * 3)) for y in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


class Env:
    def __init__(self, group, scale="1", config="e2e", screen="1920x1080"):
        self.group, self.name, self.procs = group, f"{os.environ.get('NEST', 'e')}{list(GROUPS).index(group)}", []
        self.src_proc = None
        self.dir = OUT / group
        shutil.rmtree(self.dir, ignore_errors=True)
        for d in "a", "b", "src":
            (self.dir / d).mkdir(parents=True)
        self.a, self.b, self.src = self.dir / "a", self.dir / "b", self.dir / "src"
        (self.dir / "foot.ini").write_text("[main]\nfont=monospace:size=9\npad=14x14\n")
        sp.run([NEST, "down", self.name], capture_output=True)
        r = sp.run([NEST, "up", self.name, ROOT / f"tests/nest/{config}.lua"], capture_output=True, text=True, env={**os.environ, "NEST_SCALE": scale, "NEST_PTR": screen})
        assert r.returncode == 0, r.stderr
        self.home = Path(r.stdout.strip()) / "home"
        (self.home / ".config/foot").mkdir(parents=True)
        shutil.copy(self.dir / "foot.ini", self.home / ".config/foot/foot.ini")
        (self.home / "Downloads").mkdir()
        self.start("wtype", "-s", "600000", "-k", "F13", log="keyboard")  # foot sets no selection without a keyboard

    def start(self, *cmd, log="proc", **kw):
        f = open(self.dir / f"{log}.log", "ab")
        p = sp.Popen([NEST, "run", self.name, *map(str, cmd)], stdout=f, stderr=f, stdin=sp.DEVNULL, start_new_session=True, **kw)
        self.procs.append(p)
        return p

    def run(self, *cmd, **kw):
        return sp.run([NEST, "run", self.name, *map(str, cmd)], capture_output=True, text=True, timeout=20, **kw)

    def daemon(self):
        self.start(BIN, "daemon", log="daemon")
        self.until(lambda: self.run(BIN, "status").returncode == 0, "daemon did not start")

    def kill_daemon(self):
        """Only the one of this compositor: found by its runtime directory."""
        mine = f"XDG_RUNTIME_DIR={self.home.parent}".encode()
        for p in Path("/proc").glob("[0-9]*"):
            try:
                if (p / "cmdline").read_bytes() == f"{BIN}\0daemon\0".encode() and mine in (p / "environ").read_bytes().split(b"\0"):
                    os.kill(int(p.name), signal.SIGKILL)
                    return
            except OSError:
                pass
        raise AssertionError("daemon not running")

    def x11(self):
        """Display of the Xwayland that belongs to this compositor."""
        for p in Path("/proc").glob("[0-9]*"):
            try:
                if (p / "comm").read_text().strip() == "Xwayland" and f"nest-{self.name}\0".encode() in (p / "environ").read_bytes():
                    return re.search(rb"\0(:\d+)\0", (p / "cmdline").read_bytes()).group(1).decode()
            except OSError:
                pass

    def foot(self, which, *cmd, cwd=None):
        self.start("foot", "-c", self.dir / "foot.ini", f"--app-id=term-{which}", f"--working-directory={cwd or self.dir / which}", *cmd, log=f"foot-{which}")
        self.window(f"term-{which}")

    def source(self, *types):
        if self.src_proc:
            os.killpg(self.src_proc.pid, signal.SIGTERM)
            self.gone("test.src")
        self.src_proc = self.start("/usr/bin/python3", ROOT / "tests/nest/dnd.py", "source", *types, log="source")
        self.window("test.src")

    def sink(self):
        self.start("/usr/bin/python3", ROOT / "tests/nest/dnd.py", "sink", log="sink")
        self.window("test.sink")

    def clients(self):
        return json.loads(self.run("hyprctl", "clients", "-j").stdout or "[]")

    def window(self, cls):
        self.until(lambda: any(c["class"] == cls for c in self.clients()), f"window {cls} did not open", 15)
        time.sleep(0.35)

    def gone(self, cls):
        self.until(lambda: not any(c["class"] == cls for c in self.clients()), f"window {cls} still there")

    def ptr(self, *cmd):
        sp.run([NEST, "ptr", self.name, " ".join(map(str, cmd))], check=True, timeout=30)

    def drag(self, start, end, ms=250, rest=120):
        self.ptr("move", *start, "sleep 60 down sleep 50 glide", *end, ms, "sleep", rest, "up sleep 60")

    def shot(self, name):
        sp.run([NEST, "shot", self.name, self.dir / f"{name}.png"], capture_output=True)

    def layers(self):
        return self.run("hyprctl", "layers").stdout.count("namespace: anydrop")

    def log(self, name):
        p = self.dir / f"{name}.log"
        return p.read_text(errors="replace") if p.exists() else ""

    def until(self, f, msg, seconds=6):
        end = time.time() + seconds
        while time.time() < end:
            if v := f():
                return v
            time.sleep(0.05)
        self.shot("FAILED")
        raise AssertionError(msg)

    def file(self, path, data=None):
        self.until(lambda: path.exists(), f"{path.name} did not arrive in {path.parent.name}/: {names(path.parent)}")
        if data is not None:
            assert path.read_bytes() == data, f"{path.name} has the wrong contents ({path.stat().st_size} bytes)"

    def quiet(self):
        """Nothing of ours may be left on screen, and clicks must reach the apps again."""
        self.until(lambda: self.layers() == 0, "surfaces left behind", 8)

    def close(self, keep):
        if not keep:
            sp.run(["systemctl", "--user", "stop", f"anydrop-nest-{self.name}.service"], capture_output=True)
            sp.run([NEST, "down", self.name], capture_output=True)


def names(d):
    return sorted(p.name for p in d.iterdir())


def uri(p):
    from urllib.parse import quote
    return f"text/uri-list=file://{quote(str(p))}\\r\\n"


def basic(e):
    (e.src / "my file ü.txt").write_text("hello")
    e.foot("a"), e.foot("b", "sh", "-c", f"stty raw -echo; exec cat > {e.dir}/typed"), e.sink(), e.daemon()
    e.source(uri(e.src / "my file ü.txt"))
    e.drag(SRC, A)
    e.file(e.a / "my file ü.txt", b"hello")
    yield "file from an app into a terminal's folder"
    e.drag(SRC, A, 150, 0)
    time.sleep(0.4)
    assert names(e.a) == ["my file ü.txt"], names(e.a)
    yield "same file again, fast: recognised, no duplicate"
    (e.a / "my file ü.txt").write_text("changed")
    e.drag(SRC, A)
    e.file(e.a / "my file ü (1).txt", b"hello")
    assert (e.a / "my file ü.txt").read_text() == "changed"
    yield "name taken: both files kept"
    e.quiet()
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", 920, 200, "200 sleep 100 glide", 920, PASTE_A[1], "150 sleep 120")
    e.shot("paste")
    e.ptr("up sleep 200")
    typed = e.until(lambda: (e.dir / "typed").read_text(), "nothing was pasted")
    assert typed.strip().strip("'") == str(e.src / "my file ü.txt"), typed
    assert names(e.b) == []
    yield "paste button: the terminal gets the path, as without anydrop"
    e.drag(SRC, SINK)
    e.until(lambda: "files " in e.log("sink"), "app to app drag is broken")
    yield "drags between other apps work as before"
    e.quiet()
    (e.dir / "typed").write_text("")
    e.source("text/plain;charset=utf-8=git status")
    e.drag(SRC, B)
    e.until(lambda: "git status" in (e.dir / "typed").read_text(), "dragged text did not reach the terminal")
    assert names(e.b) == []
    yield "dragged text still goes into the terminal"
    e.source('application/octet-stream;name="../../evil .png"=PNGDATA')
    e.drag(SRC, B)
    e.file(e.b / "evil .png", b"PNGDATA")
    yield "file contents with a hostile name stay in the folder"
    e.source(uri("/nonexistent/x"))
    e.drag(SRC, A)
    time.sleep(0.3)
    e.shot("error")
    e.until(lambda: "/nonexistent" in e.log("daemon") or "No such file" in e.log("daemon"), "failure was not reported")
    yield "a failed drop is reported"
    n = e.log("sink").count("click")
    e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 60")
    e.until(lambda: e.log("sink").count("click") > n, "clicks no longer reach the apps")
    e.quiet()
    yield "clicks reach the apps, nothing left on screen"


def cards(e):
    for n in "one.txt", "two.txt", "with space.txt":
        (e.a / n).write_text(n)
    e.foot("a", "sh", "-c", "ls -1 -N; exec sleep 1000"), e.foot("b"), e.sink(), e.daemon()
    e.ptr("move", *A, "sleep 100")
    assert e.run(BIN, "drag", e.a / "one.txt", e.a / "two.txt").returncode == 0
    e.until(lambda: e.layers() == 1, "no card")
    time.sleep(0.2)
    e.shot("card")
    e.drag((A[0] + 100, A[1] + 18 + 44 + 15), B)
    e.file(e.b / "one.txt", b"one.txt"), e.file(e.b / "two.txt", b"two.txt")
    e.quiet()
    yield "`drag FILES`: terminal to terminal, several files at once"
    # 14 px padding, cells of 7x17: "one.txt" is the first line
    x, y = 40 + 14 + 20, 60 + 14 + 8
    e.ptr("move", x, y, "sleep 80 down sleep 20 up sleep 60 down sleep 20 up sleep 350")
    e.until(lambda: e.layers() == 1, "no handle for the selected file name")
    e.shot("chip")
    e.drag((x + 14 + 20, y + 18 + 15), SINK)
    e.until(lambda: f"files {e.a}/one.txt" in e.log("sink"), "the app did not get the file")
    e.quiet()
    yield "double click on a file name: handle, dragged into an app"
    e.ptr("move", x + 100, 60 + 14 + 200, "sleep 500 down sleep 20 up sleep 60 down sleep 20 up sleep 350")
    assert e.layers() == 0
    yield "selecting anything else shows nothing"
    e.source('application/octet-stream;name="web.png"=PNG')
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *SHELF, "300 sleep 200")
    e.shot("shelf-open")
    e.ptr("up sleep 400")
    e.file(e.home / "Downloads/web.png", b"PNG")
    e.shot("shelf")
    c = e.run("hyprctl", "layers", "-j").stdout
    boxes = [l for m in json.loads(c).values() for lv in m["levels"].values() for l in lv if l["namespace"] == "anydrop" and l["w"] == 400]
    assert boxes, "no shelf card"
    e.drag((boxes[0]["x"] + 100, boxes[0]["y"] + 44 + 15), SINK)
    e.until(lambda: "Downloads/web.png" in e.log("sink"), "the app did not get the file from the shelf")
    yield "shelf: web content becomes a file that any app takes"
    e.ptr("move", boxes[0]["x"] + 380, boxes[0]["y"] + 20, "sleep 80 down sleep 30 up sleep 100")
    e.quiet()
    yield "shelf closes"
    (e.home / "Downloads/web.png").unlink()
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *SHELF, "300 sleep 100 glide", SHELF[0] - 100, SHELF[1] + 60, "150 sleep 150 up sleep 300")
    e.file(e.home / "Downloads/web.png", b"PNG")
    e.ptr("move", *A, "sleep 60")
    e.until(lambda: e.layers() == 1, "no shelf card")
    c = next(l for m in json.loads(e.run("hyprctl", "layers", "-j").stdout).values() for lv in m["levels"].values() for l in lv if l["namespace"] == "anydrop")
    e.ptr("move", c["x"] + 380, c["y"] + 20, "sleep 80 down sleep 30 up sleep 100")
    e.quiet()
    yield "the whole box of the shelf takes the drop, not only its edge"
    e.ptr("move", *A, "sleep 100")
    e.run(BIN, "pick")
    e.until(lambda: e.layers() == 1, "no file list")
    time.sleep(0.2)
    e.run("wtype", "with")
    time.sleep(0.2)
    e.shot("pick")
    e.drag((A[0] + 100, A[1] + 18 + 44 + 15), B)
    e.file(e.b / "with space.txt", b"with space.txt")
    e.quiet()
    yield "file list of the terminal under the pointer, filtered by typing"


class Web(http.server.BaseHTTPRequestHandler):
    PNG, SECRET, PDF = png(), png(seed=7), b"%PDF-1.4 test"
    local = ""  # address of a file that the page tries to slip into a drag

    def do_GET(self):
        cookie = "secret=1" in self.headers.get("Cookie", "")
        full = "position:absolute;left:0;width:1000px;height:120px"
        page = (f'<title>t</title><body style="margin:0"><img src="/pics/hübsch 1.png" style="{full};top:0">'
                f'<img src="/secret.png" style="{full};top:150px"><a href="/doc.pdf" style="{full};top:300px;font-size:90px">PDFPDFPDF</a>'
                f'<div draggable="true" style="{full};top:450px;background:#abc" ondragstart="'
                f"event.dataTransfer.setData('text/uri-list','{self.local}');event.dataTransfer.setData('text/x-moz-url','{self.local}\\nx')"
                '">').encode()
        kind, body, code = {
            "/": ("text/html; charset=utf-8", page, 200),
            "/pics/h%C3%BCbsch%201.png": ("image/png", self.PNG, 200),
            "/secret.png": ("image/png", self.SECRET, 200) if cookie else ("text/html", b"log in", 200),
            "/doc.pdf": ("application/pdf", self.PDF, 200),
        }.get(self.path, ("text/plain", b"", 404))
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        if self.path == "/":
            self.send_header("Set-Cookie", "secret=1")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


def browser(e, cmd, cls):
    (e.src / "private.txt").write_text("private")
    Web.local = f"file://{e.src}/private.txt"
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Web)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    e.foot("a"), e.daemon()
    e.start(*cmd, f"http://127.0.0.1:{srv.server_port}/", log="browser")
    e.until(lambda: any(re.search(cls, c["class"]) for c in e.clients()), "browser did not open", 25)
    e.run("hyprctl", "eval", f'hl.dispatch(hl.dsp.window.float({{ window = "class:{cls}" }}))')
    time.sleep(0.5)
    w = next(c for c in e.clients() if re.search(cls, c["class"]))
    # Find the page inside the window: the pictures are the only things as wide as this.
    e.until(lambda: srv.server_port and e_loaded(e, w), "page did not load", 15)
    return w


def e_loaded(e, w):
    e.shot("browser")
    return e.dir.joinpath("browser.png").exists()


def page_top(e, w):
    """y of the page's first picture, found by its colours in a screenshot."""
    import cairo
    for _ in range(60):
        e.shot("browser")
        s = cairo.ImageSurface.create_from_png(str(e.dir / "browser.png"))
        d, st = s.get_data(), s.get_stride()
        x = w["at"][0] + 300
        col = [tuple(d[y * st + x * 4 + i] for i in range(3)) for y in range(max(w["at"][1], 0), min(w["at"][1] + w["size"][1], 1080))]
        # the picture changes colour from row to row, browser chrome does not
        for i in range(len(col) - 100):
            if len(set(col[i:i + 100])) > 60:
                return max(w["at"][1], 0) + i
        time.sleep(0.25)
    raise AssertionError("page not visible")


def web_drops(e, w, secret_is_original):
    top, x = page_top(e, w), max(w["at"][0], 640) + 250
    left = (150, 300)  # the part of the terminal that the browser window does not cover
    e.drag((x, top + 60), left, 400, 250)
    e.file(e.a / "hübsch 1.png", Web.PNG)
    yield "picture: original bytes, original name"
    e.drag((x, top + 210), left, 400, 250)
    e.file(e.a / "secret.png", Web.SECRET if secret_is_original else None)
    assert (e.a / "secret.png").read_bytes().startswith(b"\x89PNG")
    yield "picture behind a login"
    e.drag((x, top + 360), left, 400, 250)
    e.file(e.a / "doc.pdf", Web.PDF)
    yield "link to a PDF gets downloaded"
    e.drag((x, top + 510), left, 400, 250)
    time.sleep(1)
    e.shot("private")
    assert names(e.a) == ["doc.pdf", "hübsch 1.png", "secret.png"], names(e.a)
    yield "a page cannot have a file of this computer copied"
    e.quiet()
    yield "nothing left behind"


def chrome(e):
    prof = e.dir / "profile"
    w = browser(e, ["google-chrome-stable", "--ozone-platform=wayland", f"--user-data-dir={prof}", "--no-first-run", "--no-default-browser-check",
                    "--password-store=basic", "--disable-gpu", "--window-size=1200,900"], "google-chrome")
    yield from web_drops(e, w, True)


def firefox(e):
    prof = e.dir / "profile"
    prof.mkdir()
    (prof / "user.js").write_text('user_pref("browser.aboutwelcome.enabled", false);user_pref("datareporting.policy.dataSubmissionEnabled", false);'
                                  'user_pref("browser.shell.checkDefaultBrowser", false);user_pref("termsofuse.bypassNotification", true);\n')
    w = browser(e, ["env", "MOZ_ENABLE_WAYLAND=1", "firefox", "--no-remote", "--profile", prof], "firefox")
    yield from web_drops(e, w, False)


def tmux(e):
    (e.src / "f.txt").write_text("x")
    left, right = e.a, e.b
    e.foot("a", "tmux", "-S", e.dir / "sock", "-f", "/dev/null", "new-session", "-c", left, ";", "split-window", "-h", "-c", right, ";",
           "split-window", "-v", "-c", e.src, cwd="/")
    e.daemon()
    e.source(uri(e.src / "f.txt"))
    time.sleep(0.4)
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide 450 150 250 sleep 200")
    e.shot("panes")
    e.ptr("up sleep 60")
    e.file(right / "f.txt")
    assert names(left) == []
    e.drag(SRC, (150, 300))
    e.file(left / "f.txt")
    yield "each tmux pane is its own target"
    sp.run(["tmux", "-S", e.dir / "sock", "resize-pane", "-Z", "-t", ":.0"], check=True)
    (left / "f.txt").unlink(), (right / "f.txt").unlink()
    e.drag(SRC, (450, 150))
    e.file(left / "f.txt")
    assert names(right) == []
    yield "a zoomed pane takes the whole window"
    sp.run(["tmux", "-S", e.dir / "sock", "send-keys", "-t", ":.0", f"cd {e.dir} && mkdir sub && cd sub", "Enter"], check=True)
    time.sleep(0.3)
    e.drag(SRC, A)
    e.file(e.dir / "sub/f.txt")
    yield "follows cd"
    sp.run(["tmux", "-S", e.dir / "sock", "kill-server"])


def tmux_launched(e):
    """The way Omarchy's hotkey opens it: bash stays in front of the client."""
    (e.src / "f.txt").write_text("x")
    conf = ["-L", f"anydrop-{e.name}", "-f", "/dev/null"]  # a named server in tmux's own folder
    t = lambda *a: sp.run(["tmux", *map(str, conf[:2]), *map(str, a)], check=True, capture_output=True, text=True).stdout
    e.run("tmux", *conf, "new-session", "-d", "-s", "Work", "-c", e.a)
    t("split-window", "-h", "-t", "Work", "-c", e.b)
    e.foot("a", "bash", "-c", f"tmux -L {conf[1]} attach || tmux -L {conf[1]} new -s Work", cwd="/")
    e.daemon()
    e.source(uri(e.src / "f.txt"))
    time.sleep(0.4)
    e.drag(SRC, (500, 300))
    e.file(e.b / "f.txt")
    e.drag(SRC, (150, 300))
    e.file(e.a / "f.txt")
    yield "tmux opened by a launcher script: each pane"
    t("send-keys", "-t", "Work:.0", f"env -u TMUX tmux -S {e.dir}/sock2 -f /dev/null new", "Enter")
    time.sleep(0.6)
    (e.a / "f.txt").unlink()
    e.drag(SRC, (150, 300), 250, 400)
    time.sleep(0.5)
    assert names(e.a) == [] and "unknown" in e.log("daemon"), (names(e.a), e.log("daemon"))
    yield "tmux inside tmux: refused instead of guessed"
    for server in conf[:2], ["-S", e.dir / "sock2"]:
        sp.run(["tmux", *server, "kill-server"], capture_output=True)


def changes(e):
    """The desktop changes in the middle of a drag."""
    (e.src / "f.txt").write_text("x")
    e.foot("a"), e.sink(), e.daemon()
    e.source(uri(e.src / "f.txt"))
    do = lambda what: e.run("hyprctl", "eval", f"hl.dispatch(hl.dsp.{what})")
    start = lambda: e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *A, "200 sleep 100")
    e.run("hyprctl", "eval", 'hl.window_rule({ match = { class = "term-b" }, workspace = "2 silent" })')
    e.foot("b")
    start()
    do("focus({ workspace = 2 })")
    e.ptr("sleep 400 glide", *B, "200 sleep 150")
    e.shot("workspace2")
    e.ptr("up sleep 100")
    e.file(e.b / "f.txt")
    assert names(e.a) == [], names(e.a)
    yield "workspace switched: the terminal shown there takes the file"
    e.quiet()
    do("focus({ workspace = 1 })")
    time.sleep(0.2)
    start()
    do("focus({ workspace = 3 })")
    e.ptr("sleep 30 up sleep 300")
    assert names(e.a) == [], names(e.a)
    do("focus({ workspace = 1 })")
    e.quiet()
    yield "terminal gone at the last moment: nothing saved behind the user's back"
    start()
    e.run("hyprctl", "eval", 'hl.dispatch(hl.dsp.window.move({ x = 60, y = 80, window = "class:test.sink" }))')
    e.ptr("sleep 400 glide 330 210 100 sleep 150 up sleep 200")
    e.until(lambda: "files " in e.log("sink"), "the app moved over the terminal did not get the drop")
    assert names(e.a) == [], names(e.a)
    e.quiet()
    yield "app window moved over the terminal: the app gets the drop"


def stuck(e):
    """While a drop is being read, the compositor sends no click to anyone."""
    (e.src / "f.txt").write_text("x")
    e.foot("a"), e.foot("b"), e.sink(), e.daemon()
    e.source(uri(e.src / "f.txt"))
    freeze = lambda sig: [os.kill(c["pid"], sig) for c in e.clients() if c["class"] == "test.src"]
    clicks = lambda: e.log("sink").count("click")

    def clickable(why):
        n = clicks()
        e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 100")
        e.until(lambda: clicks() > n, f"clicks are dead {why}")

    slow_drop = lambda: (e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *A, "200 sleep 150"), freeze(signal.SIGSTOP), e.ptr("up sleep 100"))
    slow_drop()
    e.ptr("glide 620 700 100 glide", *A, "100 glide 620 700 100 glide", *A, 100)
    freeze(signal.SIGCONT)
    e.file(e.a / "f.txt")
    clickable("after leaving and coming back")
    yield "slow app, pointer wanders off and back: file saved, clicks work"
    e.quiet()
    slow_drop()
    e.ptr("move 1000 900 sleep 50 down sleep 50 glide 1200 1000 100 up sleep 50")
    freeze(signal.SIGCONT)
    clickable("after a press during the read")
    yield "slow app, another press meanwhile: clicks work"
    e.quiet()
    slow_drop()
    e.kill_daemon()
    e.daemon()
    freeze(signal.SIGCONT)
    clickable("after a crash in the middle of a drop")
    yield "service killed in the middle of a drop: clicks work after its restart"
    (e.a / "f.txt").unlink()
    e.source(uri(e.src / "f.txt"))
    e.drag(SRC, A)
    e.file(e.a / "f.txt")
    yield "and so do drops"


def foreign(e):
    """Apps with habits of their own: X11 windows, mail programs."""
    wide = lambda s: "".join(f"\\x{b:02x}" for b in s.encode("utf-16-le"))
    e.foot("a"), e.foot("b"), e.sink(), e.daemon()
    tmp = e.dir / "dnd_file-3"
    tmp.mkdir()
    (tmp / "invoice.pdf").write_text("%PDF")
    e.src_proc = e.start("/usr/bin/python3", ROOT / "tests/nest/dnd3.py", "slow", 5, f"application/x-moz-file-promise-url={wide('imap://me@host/fetch?part=2')}",
                         f"application/x-moz-file-promise-dest-filename={wide('invoice.pdf')}", uri(tmp / "invoice.pdf"), log="source")
    e.window("test.src")
    e.drag(SRC, B)
    e.until(lambda: "busy" in e.log("source"), "the attachment was not asked for")
    time.sleep(1.3)
    n = e.log("sink").count("click")
    e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 100")
    e.until(lambda: e.log("sink").count("click") > n, "clicks are dead while the mail program works", 1)
    e.shot("waiting")
    assert "sent text/uri-list" not in e.log("source")
    e.file(e.b / "invoice.pdf", b"%PDF")
    yield "attachment that takes 5 s: saved, and clicks work meanwhile"
    e.quiet()
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *SHELF, "300 sleep 200 up sleep 100")
    e.file(e.home / "Downloads/invoice.pdf", b"%PDF")
    yield "attachment on the shelf: kept in Downloads"
    # Xwayland starts with the first X11 app; its display number is in the environment of the nested Hyprland.
    display = e.until(lambda: e.x11(), "no Xwayland")
    e.start("env", "GDK_BACKEND=x11", f"DISPLAY={display}", "/usr/bin/python3", ROOT / "tests/nest/dnd3.py", "sink", log="xsink")
    e.window("xsink")
    (e.a / "one.txt").write_text("1")
    e.ptr("move", *A, "sleep 100")
    e.run(BIN, "drag", e.a / "one.txt")
    time.sleep(0.4)
    e.drag((A[0] + 100, A[1] + 18 + 44 + 15), (950, 800), 300, 200)
    e.until(lambda: "one.txt" in e.log("xsink"), "the X11 app did not get the file")
    yield "file card into an X11 app"
    before = e.layers()
    e.ptr("move", *A, "sleep 100")
    e.run(BIN, "drag", e.a / "one.txt")
    time.sleep(5.3)
    assert e.layers() == 1, (before, e.layers())
    yield "a new card right after that stays"


def privacy(e):
    (e.a / "one.txt").write_text("1")
    e.foot("a"), e.sink(), e.daemon()
    one = e.start("wl-copy", "--primary", "--paste-once", "--foreground", "secret one.txt", log="copy")
    time.sleep(0.3)
    e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 400")
    assert e.run("wl-paste", "--primary", "-n").stdout == "secret one.txt", "the selection of another app was read"
    yield "selections in other apps are not read"
    e.start("wl-copy", "--primary", "one.txt", log="copy")
    time.sleep(2)
    e.ptr("move", *A, "sleep 60 down sleep 30 up sleep 500")
    assert e.layers() == 0, "handle for a selection that this click did not make"
    yield "a plain click shows no handle for an old selection"


def scaled(e):
    (e.src / "f.txt").write_text("x")
    # logical screen 1200x675: other places than in the unscaled tests
    e.run("hyprctl", "eval", 'hl.window_rule({ match = { class = "test.src" }, float = true, size = { 300, 200 }, move = { 850, 40 } })')
    e.run("hyprctl", "eval", 'hl.window_rule({ match = { class = "term-b" }, float = true, size = { 400, 300 }, move = { 300, 300 } })')
    e.foot("a"), e.foot("b"), e.daemon()
    e.source(uri(e.src / "f.txt"))
    p = lambda x, y: (round(x * 1.6), round(y * 1.6))
    e.ptr("move", *p(1000, 140), "sleep 60 down sleep 50 glide", *p(100, 120), "250 sleep 150")
    e.shot("scaled")
    e.ptr("up sleep 60")
    e.file(e.a / "f.txt")
    yield "fractional scale 1.6"
    # b floats above a: the covered part of a belongs to b
    e.drag(p(1000, 140), p(450, 450))
    e.file(e.b / "f.txt")
    yield "overlapping windows: the upper one gets the file"
    e.quiet()
    # part of a's name button is under b, where it neither shows nor works
    e.drag(p(1000, 140), p(320, 442), 250, 0)
    time.sleep(0.4)
    assert not name_card(e)
    yield "no button reaches over the window in front"


def herdr(e):
    (e.src / "f.txt").write_text("x")
    call = lambda *a: json.loads(e.run("herdr", "pane", *a).stdout or "{}")
    e.foot("a", "herdr", cwd=e.a), e.daemon()
    first = e.until(lambda: call("list").get("result", {}).get("panes"), "herdr did not start", 10)[0]["pane_id"]
    second = call("split", first, "--direction", "right", "--no-focus", "--cwd", str(e.b))["result"]["pane"]["pane_id"]
    e.run("herdr", "pane", "run", first, f"cd {e.a}")
    e.run("herdr", "pane", "run", second, f"cd {e.b}")
    e.source(uri(e.src / "f.txt"))
    time.sleep(0.8)
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide 540 300 250 sleep 200")
    e.shot("panes")
    e.ptr("up sleep 60")
    e.file(e.b / "f.txt")
    assert names(e.a) == [], names(e.a)
    yield "herdr: right pane"
    (e.b / "f.txt").unlink()
    e.drag(SRC, (300, 300))
    e.file(e.a / "f.txt")
    assert names(e.b) == [], names(e.b)
    yield "herdr: left pane"
    e.quiet()
    e.run("herdr", "server", "stop")


def trouble(e):
    (e.src / "f.txt").write_text("x")
    (e.src / "big.bin").write_bytes(os.urandom(1 << 20) * 300)
    e.foot("a"), e.foot("b"), e.sink(), e.daemon()
    clicks = lambda: e.log("sink").count("click")

    def clickable(why):
        n = clicks()
        e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 100")
        e.until(lambda: clicks() > n, f"clicks are blocked {why}")

    e.source(uri(e.src / "f.txt"))
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *A, "200 sleep 100")
    e.run("wtype", "-k", "Escape")
    e.ptr("sleep 100 up sleep 100")
    e.quiet()
    clickable("after Escape")
    yield "Escape in the middle of a drag"
    [f.unlink() for f in e.a.iterdir()]
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *A, "200 sleep 100 glide 620 700 100 sleep 80 up sleep 100")
    e.quiet()
    assert names(e.a) == names(e.b) == [], (names(e.a), names(e.b))
    clickable("after a drop on nothing")
    yield "dropped next to a terminal: nothing saved"
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *A, "200 sleep 100")
    e.kill_daemon()
    e.ptr("sleep 200 up sleep 100")
    assert e.layers() == 0
    clickable("after the daemon was killed")
    yield "daemon killed in the middle of a drag: desktop unaffected"
    e.daemon()
    e.drag(SRC, A)
    e.file(e.a / "f.txt")
    yield "works again after a restart"
    e.source(uri(e.src / "big.bin"))
    e.drag(SRC, B)
    clickable("while a big file is copied")
    e.until(lambda: (e.b / "big.bin").exists(), "big file did not arrive", 20)
    assert (e.b / "big.bin").stat().st_size == 300 << 20 and names(e.b) == ["big.bin"], names(e.b)
    yield "300 MB file: complete, desktop usable meanwhile"
    (e.b / "big.bin").unlink(), (e.src / "big.bin").unlink()
    os.chmod(e.a, 0o555)
    e.source(uri(e.src / "f.txt"))
    (e.src / "f.txt").write_text("y")
    e.drag(SRC, A)
    time.sleep(0.3)
    e.shot("readonly")
    os.chmod(e.a, 0o755)
    assert names(e.a) == ["f.txt"] and (e.a / "f.txt").read_text() == "x"
    e.quiet()
    yield "read-only folder: refused, nothing changed"
    for _ in range(12):
        e.ptr("move", *SRC, "sleep 20 down sleep 20 glide", *A, "150 up sleep 30")
    e.quiet()
    assert names(e.a) == ["f (1).txt", "f.txt"], names(e.a)
    clickable("after many quick drags")
    yield "twelve quick drags in a row"


class Plugin:
    """The plugin in a real omarchy-shell, handled with the real `omarchy plugin` commands. Omarchy's own services are off."""
    ID = "mulm.anydrop"

    def __init__(self, e):
        self.e, self.repo = e, e.dir / "repo"
        self.unit = f"anydrop-nest-{e.name}.service"
        self.bin, self.dir = e.home / ".local/bin", e.home / ".config/omarchy/plugins" / self.ID
        self.bin.mkdir(parents=True)
        self.env = {**os.environ, "PATH": f"{ROOT}/tests/nest/bin:{self.bin}:/usr/share/omarchy/bin:/usr/bin", "OMARCHY_PATH": "/usr/share/omarchy"}
        sp.run(["systemctl", "--user", "stop", self.unit], capture_output=True)
        ids = [p["id"] for p in json.loads(sp.run(["omarchy-plugin-catalog"], capture_output=True, text=True, env=self.env).stdout) if p["firstParty"]]
        self.dir.parent.mkdir(parents=True)
        (e.home / ".config/omarchy/shell.json").write_text(json.dumps(
            {"version": 1, "bar": {"layout": {}}, "plugins": [], "disabledPlugins": [i for i in ids if i != "omarchy.bar"]}))
        self.repo.mkdir()
        for n in "manifest.json", "Service.qml", "run", "src", "Cargo.toml", "Cargo.lock", "README.md", "LICENSE", "THIRD-PARTY-LICENSES":
            sp.run(["cp", "-r", ROOT / n, self.repo], check=True)
        self.prog = self.repo / "bin" / os.uname().machine / "anydrop"
        self.prog.parent.mkdir(parents=True)
        shutil.copy(BIN, self.prog)
        self.git("init", "-q"), self.commit()
        self.shell()

    def git(self, *a):
        sp.run(["git", "-c", "user.name=test", "-c", "user.email=test@localhost", "-c", "commit.gpgsign=false", *a], cwd=self.repo, check=True, capture_output=True)

    def commit(self):
        self.git("add", "-A"), self.git("commit", "-qm", "test")

    def sh(self, *cmd, ok=True):
        r = self.e.run(*cmd, env=self.env)
        assert r.returncode == 0 or not ok, f"{' '.join(map(str, cmd))}: {r.stdout[-300:]} {r.stderr[-300:]}"
        return r.stdout.strip()

    def shell(self):
        self.e.start("quickshell", "-n", "-p", "/usr/share/omarchy/shell", log="shell", env=self.env)
        self.e.until(lambda: self.sh("omarchy-shell", "shell", "listPlugins", ok=False).startswith("["), "omarchy-shell did not start", 20)

    def end_shell(self, how):
        pid = next(i["pid"] for i in json.loads(self.sh("quickshell", "list", "-a", "-j")))
        os.kill(pid, how)
        self.e.until(lambda: not Path(f"/proc/{pid}").exists(), "omarchy-shell did not end")

    def pid(self):
        return int(sp.run(["systemctl", "--user", "show", "-P", "MainPID", self.unit], capture_output=True, text=True).stdout or 0)

    def binds(self):
        return sum(b["description"].startswith("anydrop") for b in json.loads(self.e.run("hyprctl", "binds", "-j").stdout))

    def up(self, why, binds=5):
        self.e.until(lambda: self.pid() and self.e.run(self.bin / "anydrop", "status").returncode == 0, f"not running {why}", 12)
        assert self.binds() == binds, f"{self.binds()} binds {why}"
        return self.pid()

    def down(self, why):
        self.e.until(lambda: self.pid() == 0, f"still running {why}")
        self.e.until(lambda: self.binds() == 0, f"binds left {why}")
        assert names(self.bin) == [], f"{names(self.bin)} left {why}"


def plugin(e):
    (e.src / "f.txt").write_text("x")
    (e.src / "g.txt").write_text("y")
    e.foot("a"), e.foot("b")
    e.source(uri(e.src / "f.txt"))
    p = Plugin(e)
    assert p.binds() == 0
    p.sh("omarchy", "plugin", "add", f"file://{p.repo}", "--enable", "--yes")
    first = p.up("after `omarchy plugin add`")
    e.drag(SRC, A)
    e.file(e.a / "f.txt", b"x")
    assert os.readlink(p.bin / "drag") == str(p.dir / p.prog.relative_to(p.repo))
    yield "`omarchy plugin add URL --enable`: a drop lands in the terminal's folder"
    e.run("hyprctl", "reload")
    e.until(lambda: p.binds() == 5, f"{p.binds()} binds after a config reload")
    e.drag(SRC, B)
    e.file(e.b / "f.txt", b"x")
    yield "Hyprland reads its config again: works on"
    other = p.dir.parent / "test.other"
    other.mkdir()
    (other / "x.qml").write_text("import QtQuick\nItem {}\n")
    time.sleep(1.5)
    assert p.up("after another plugin changed") == first, "restarted because of another plugin"
    yield "another plugin is edited: the daemon keeps running"
    m = json.loads((p.repo / "manifest.json").read_text())
    (p.repo / "manifest.json").write_text(json.dumps({**m, "version": "99.0.0"}))
    with open(p.prog, "ab") as f:
        f.write(b"\0")
    p.commit()
    p.sh("omarchy", "plugin", "update", p.ID, "--yes")
    e.until(lambda: p.pid() not in (0, first), "the old daemon still runs after an update", 12)
    p.up("after an update")
    assert Path(f"/proc/{p.pid()}/exe").read_bytes() == p.prog.read_bytes()
    yield "`omarchy plugin update`: the new version runs"
    r = e.run(p.bin / "anydrop", "daemon")
    assert r.returncode == 1 and "already running" in r.stderr, r
    p.up("after a second daemon gave up")
    yield "a second daemon does not disarm the first"
    os.kill(p.pid(), signal.SIGKILL)
    time.sleep(0.2)
    p.sh("omarchy", "plugin", "disable", p.ID)
    p.down("after a crash and disabling")
    p.sh("omarchy", "plugin", "enable", p.ID)
    p.up("after a crash, disabling and enabling")
    yield "disabled right after a crash: nothing left"
    p.sh("omarchy", "plugin", "remove", p.ID, "--yes")
    p.down("after `omarchy plugin remove`")
    assert not p.dir.exists() and e.layers() == 0
    yield "`omarchy plugin remove`: nothing left"


def shell(e):
    (e.src / "f.txt").write_text("x")
    e.foot("a", "sh", "-c", "touch one.txt; exec sh")
    e.source(uri(e.src / "f.txt"))
    e.run("hyprctl", "eval", 'hl.bind("SUPER + ALT + V", hl.dsp.event("mine"), { description = "mine" })')
    p = Plugin(e)
    p.sh("omarchy", "plugin", "add", f"file://{p.repo}", "--yes")
    time.sleep(0.5)
    p.down("before it is enabled")
    p.sh("omarchy", "plugin", "enable", p.ID)
    first = p.up("after enabling", 4)
    assert '"mine"' in e.run("hyprctl", "binds", "-j").stdout
    yield "a hotkey that is in use stays with its owner"
    (e.home / ".config/anydrop").mkdir()
    (e.home / ".config/anydrop/config").write_text("pick = SUPER + F9\n")
    e.ptr("move", *A, "sleep 60 down sleep 30 up sleep 100")
    e.until(lambda: p.binds() == 5, "the changed key was not bound")
    e.run("wtype", "-M", "logo", "-k", "F9", "-m", "logo")
    e.until(lambda: e.layers() == 1, "the hotkey does not open the file list")
    e.run("wtype", "-k", "Escape")
    e.quiet()
    yield "a changed setting applies from the next click on"
    for bad in "SUPER + CTRL + 1", "SUPER ALT V", 'V", print("x")) --', "SUPER + Banana":
        e.run("hyprctl", "eval", 'hl.bind("SUPER + CTRL + code:10", hl.dsp.event("panel"), { description = "Bar panel" })')
        (e.home / ".config/anydrop/config").write_text(f"pick = {bad}\n")
        e.ptr("move", *A, "sleep 60 down sleep 30 up sleep 100")
        assert p.binds() == 4, (bad, p.binds())
    e.run("hyprctl", "reload")
    e.until(lambda: p.binds() == 4, f"{p.binds()} binds after a reload with a bad key")
    assert p.pid() == first and "does not work" in e.run(p.bin / "anydrop", "status").stdout
    e.drag(SRC, A)
    e.file(e.a / "f.txt", b"x")
    (e.a / "f.txt").unlink()
    (e.home / ".config/anydrop/config").unlink()
    e.ptr("move", *A, "sleep 60 down sleep 30 up sleep 100")
    e.until(lambda: p.binds() == 5, "the default key did not come back")
    yield "a key that cannot be bound costs the key, not the drops"
    p.end_shell(signal.SIGKILL)
    assert p.up("after the shell crashed") == first
    p.shell()
    time.sleep(1.5)
    assert p.up("after the shell came back") == first, "restarted for nothing"
    yield "the shell crashes: the daemon keeps running, and is not started twice"
    p.end_shell(signal.SIGTERM)
    p.shell()
    p.up("after a restart of the shell")
    e.drag(SRC, A)
    e.file(e.a / "f.txt", b"x")
    yield "the shell restarts: works again"
    os.kill(p.pid(), signal.SIGSTOP)
    old = p.pid()
    e.until(lambda: p.pid() not in (0, old), "a frozen daemon was not replaced", 12)
    p.up("after it froze")
    yield "a frozen daemon is replaced"
    p.sh("omarchy", "plugin", "disable", p.ID)
    p.down("after disabling")
    p.sh("omarchy", "plugin", "enable", p.ID)
    p.up("after enabling it again")
    p.sh("omarchy", "plugin", "disable", p.ID)
    p.down("after disabling it again")
    yield "off, on, off: nothing left behind"


def installer(e):
    """./install, with a cargo that has nothing to do."""
    p = Plugin(e)
    proj = p.repo
    shutil.rmtree(proj / ".git")
    shutil.copy(ROOT / "install", proj)
    built = proj / "target/release/anydrop"
    built.parent.mkdir(parents=True)
    shutil.copy(BIN, built)
    (p.bin / "cargo").write_text("#!/bin/sh\n")
    (p.bin / "cargo").chmod(0o755)

    def install(what):
        out = p.sh(proj / "install")
        assert "anydrop is running" in out, out
        pid = p.up(what)
        assert Path(f"/proc/{pid}/exe").read_bytes() == built.read_bytes(), f"old program {what}"
        return pid

    pids = [install("after the first ./install")]
    for i in range(3):
        m = json.loads((proj / "manifest.json").read_text())
        (proj / "manifest.json").write_text(json.dumps({**m, "version": f"99.{i}"}))
        with open(built, "ab") as f:
            f.write(b"\0")
        pids.append(install("after an update"))
    pids.append(install("after ./install without a change"))
    assert len(set(pids)) == len(pids), pids
    yield "./install: first time, updates, and once more"
    sp.run(["systemctl", "--user", "stop", p.unit], check=True)
    install("after ./install with a stopped service")
    yield "./install starts a service that was stopped"
    (p.dir / ".git").mkdir()
    before = p.prog.stat().st_mtime_ns
    r = e.run(proj / "install", env=p.env)
    assert r.returncode == 1 and "comes from git" in r.stderr and p.prog.stat().st_mtime_ns == before, r
    yield "a plugin that comes from git is left alone"
    (p.dir / ".git").rmdir()
    (p.bin / "cargo").unlink()
    p.sh("omarchy", "plugin", "remove", p.ID, "--yes")
    p.down("after removing it")


class Slow(http.server.BaseHTTPRequestHandler):
    """Takes its time, and only then says what the file is really called."""
    go = threading.Event()

    def do_GET(self):
        self.go.wait(15)
        self.send_response(200)
        self.send_header("Content-Type", "application/pdf")
        self.send_header("Content-Disposition", 'attachment; filename="report 7.pdf"')
        self.send_header("Content-Length", "4")
        self.end_headers()
        self.wfile.write(b"%PDF")

    def log_message(self, *a):
        pass


def name_card(e):
    c = json.loads(e.run("hyprctl", "layers", "-j").stdout)
    return [l for m in c.values() for lv in m["levels"].values() for l in lv if l["namespace"] == "anydrop" and l["w"] == 440]


def ask_name(e, start=SRC, button=NAME_A):
    e.drag(start, button)
    e.until(lambda: name_card(e), "nobody asks for a name")
    time.sleep(0.2)


def named(e, *keys):
    if keys:
        e.run("wtype", *keys)
    e.until(lambda: not name_card(e), "the field stays open")


def naming(e):
    (e.src / "IMG_1.jpg").write_text("one")
    e.foot("a"), e.sink(), e.daemon()
    e.source(uri(e.src / "IMG_1.jpg"))
    e.ptr("move", *SRC, "sleep 60 down sleep 50 glide", *NAME_A, "250 sleep 150")
    e.shot("button")
    e.ptr("up sleep 60")
    e.until(lambda: name_card(e), "nobody asks for a name")
    e.file(e.a / "IMG_1.jpg", b"one")
    time.sleep(0.2)
    e.shot("field")
    e.run("wtype", "kätzchen 3")
    time.sleep(0.2)
    e.shot("typed")
    named(e, "-k", "Return")
    e.file(e.a / "kätzchen 3.jpg", b"one")
    assert names(e.a) == ["kätzchen 3.jpg"], names(e.a)
    yield "a name of one's own: typed over the old one, the extension stays"
    ask_name(e)
    named(e, "nope", "-k", "Escape")
    time.sleep(0.3)
    assert names(e.a) == ["IMG_1.jpg", "kätzchen 3.jpg"], names(e.a)
    yield "Esc: the file keeps its name"
    ask_name(e)
    e.run("wtype", "copy")
    e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 60")
    named(e)
    e.file(e.a / "copy.jpg", b"one")
    assert names(e.a) == ["IMG_1.jpg", "copy.jpg", "kätzchen 3.jpg"], names(e.a)
    e.until(lambda: "click" in e.log("sink"), "the click did not reach the app")
    yield "a click elsewhere takes the name; what was there before the drop is copied, not renamed"
    (e.a / "mine.jpg").write_text("another picture")
    ask_name(e)
    named(e, "mine", "-k", "Return")
    e.file(e.a / "mine (1).jpg", b"one")
    assert (e.a / "mine.jpg").read_text() == "another picture"
    yield "name taken: numbered, nothing overwritten"
    ask_name(e)
    e.run("wtype", "first")
    ask_name(e)
    e.file(e.a / "first.jpg", b"one")
    named(e, "second", "-k", "Return")
    e.file(e.a / "second.jpg", b"one")
    yield "the next file can be dragged while the field is still open"
    e.quiet()
    ask_name(e)
    c = name_card(e)[0]
    e.ptr("move", c["x"] + 418, c["y"] + 22, "sleep 80 down sleep 30 up sleep 100")
    named(e)
    e.quiet()
    n = e.log("sink").count("click")
    e.ptr("move", *SINK, "sleep 60 down sleep 30 up sleep 60")
    e.until(lambda: e.log("sink").count("click") > n, "clicks no longer reach the apps")
    yield "the cross closes it; clicks reach the apps, nothing left on screen"


def naming_more(e):
    (e.src / "IMG_1.jpg").write_text("one"), (e.src / "notes.tar.gz").write_text("two")
    e.foot("a"), e.daemon()
    e.source(uri(e.src / "IMG_1.jpg"))
    ask_name(e)
    e.run("wtype", "-M", "ctrl", "a", "-m", "ctrl", "x" * 30 + ".txt")
    e.run("wtype", "-P", "BackSpace", "-s", "2500", "-p", "BackSpace")
    e.start("wl-copy", "--foreground", "--paste-once", "../from the\nclipboard.md\n", log="copy")
    time.sleep(0.4)
    e.run("wtype", "-M", "ctrl", "v", "-m", "ctrl")
    time.sleep(0.5)
    e.shot("pasted")
    named(e, "-k", "Return")
    e.file(e.a / "..from the clipboard.md", b"one")
    yield "a held key repeats, Ctrl+A and Ctrl+V work, no name leads out of the folder"
    (e.a / "..from the clipboard.md").unlink()
    e.source(f"text/uri-list=file://{e.src}/IMG_1.jpg\\r\\nfile://{e.src}/notes.tar.gz\\r\\n")
    ask_name(e)
    e.run("wtype", "trip")
    time.sleep(0.2)
    e.shot("several")
    named(e, "-k", "Return")
    e.file(e.a / "trip 1.jpg", b"one"), e.file(e.a / "trip 2.tar.gz", b"two")
    assert len(names(e.a)) == 2, names(e.a)
    yield "several files: one name, numbered, each with its extension"
    for p in e.a.iterdir():
        p.unlink()
    for d in "x", "y":
        (e.src / d).mkdir()
        (e.src / d / "__init__.py").write_text("")
    e.source(f"text/uri-list=file://{e.src}/x/__init__.py\\r\\nfile://{e.src}/y/__init__.py\\r\\n")
    ask_name(e)
    named(e, "pkg", "-k", "Return")
    e.file(e.a / "pkg.py", b"")
    time.sleep(0.3)
    assert names(e.a) == ["pkg.py"] and "cannot give" not in e.log("daemon"), (names(e.a), e.log("daemon"))
    yield "two equal files of the same name are one"
    (e.a / "pkg.py").unlink()
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Slow)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    e.source(f"text/x-moz-url=http://127.0.0.1:{srv.server_port}/get.php")
    ask_name(e)
    named(e, "bill", "-k", "Return")
    time.sleep(0.5)
    e.shot("loading")
    assert not [n for n in names(e.a) if not n.endswith(".part")], names(e.a)
    Slow.go.set()
    e.file(e.a / "bill.pdf", b"%PDF")
    Slow.go.clear()
    e.quiet()
    ask_name(e)
    Slow.go.set()
    e.file(e.a / "report 7.pdf", b"%PDF")
    time.sleep(0.3)
    e.shot("arrived")
    named(e, "bill 2", "-k", "Return")
    e.file(e.a / "bill 2.pdf", b"%PDF")
    assert names(e.a) == ["bill 2.pdf", "bill.pdf"], names(e.a)
    yield "a download can be named before it has arrived, the server's extension counts"


def keyboard(e):
    """With tiled windows, where the keyboard follows the pointer as it does on a real desktop."""
    (e.src / "IMG_1.jpg").write_text("one")
    e.foot("a", "sh", "-c", f"stty raw -echo; exec cat > {e.dir}/typed"), e.source(uri(e.src / "IMG_1.jpg")), e.daemon()
    for c in "term-a", "test.src":
        e.run("hyprctl", "eval", f'hl.dispatch(hl.dsp.window.float({{ window = "class:{c}" }}))')
    time.sleep(0.5)
    (ax, ay, aw, ah), (sx, sy, sw, sh) = (next(c["at"] + c["size"] for c in e.clients() if c["class"] == n) for n in ("term-a", "test.src"))
    start, button = (sx + sw // 2, sy + sh // 2), (ax + aw // 2, ay + ah - 118)

    def reaches(text):
        e.until(lambda: (e.dir / "typed").read_text() == text, f"not {text!r}, but {(e.dir / 'typed').read_text()!r} reached the terminal")

    ask_name(e, start, button)
    named(e, "cat", "-k", "Return")
    e.file(e.a / "cat.jpg", b"one")
    e.run("wtype", "ls")
    reaches("ls")
    ask_name(e, start, button)
    named(e, "x", "-k", "Escape")
    e.run("wtype", " -l")
    reaches("ls -l")
    yield "what is typed as a name does not reach the terminal, and right after it has the keyboard again"
    e.run(BIN, "pick")
    e.until(lambda: e.layers() >= 1, "no file list")
    time.sleep(0.3)
    e.run("wtype", "ca", "-k", "Escape", "-k", "Escape")
    time.sleep(0.3)
    e.run("wtype", "a")
    reaches("ls -la")
    yield "the same for the file list"


class Desk:
    """The real Omarchy config on two monitors, side by side: workspace 1 on the first, 11 on the second."""

    def __init__(self, e):
        self.e = e
        e.run("hyprctl", "output", "create", "wayland", "second")
        e.until(lambda: len(json.loads(e.run("hyprctl", "monitors", "-j").stdout)) == 2, "no second monitor")
        time.sleep(0.5)
        (e.src / "f.txt").write_text("x")

    def eval(self, lua):
        out = self.e.run("hyprctl", "eval", lua).stdout.strip()
        assert out == "ok", f"{lua}: {out}"
        time.sleep(0.4)

    def do(self, what):
        self.eval(f"hl.dispatch(hl.dsp.{what})")

    def mode(self, name, workspace=1):
        self.eval(f'o.workspace_mode({{ workspace = "{workspace}", mode = "{name}" }})')

    def place(self, which, x, y, w, h):
        win = f'window = "class:{which if "." in which else "term-" + which}"'
        self.do(f"window.resize({{ x = {w}, y = {h}, {win} }})"), self.do(f"window.move({{ x = {x}, y = {y}, {win} }})")

    def terms(self, *which):
        for w in which:
            (self.e.dir / w).mkdir(exist_ok=True)
            self.e.foot(w)

    def box(self, cls):
        return next(c["at"] + c["size"] for c in self.e.clients() if c["class"] == cls)

    def card(self, x, y):
        """Opens a card with the file at the pointer; returns where to drag it from."""
        self.e.ptr("move", x, y, "sleep 80")
        assert self.e.run(BIN, "drag", self.e.src / "f.txt").returncode == 0
        find = lambda: [l for m in json.loads(self.e.run("hyprctl", "layers", "-j").stdout).values() for v in m["levels"].values() for l in v if l["namespace"] == "anydrop" and l["w"] == 400]
        c = self.e.until(find, "no card")[0]
        time.sleep(0.2)
        return c["x"] + 100, c["y"] + 59

    def lands(self, want, end, start=None, over=None):
        """Drags the file to a point: only the terminal `want` may get it (None: nobody)."""
        if not start:
            x, y, w, h = self.box("test.src")
            start = (x + w // 2, y + h // 2)
        dirs = [d for d in self.e.dir.iterdir() if d.is_dir() and d != self.e.src]
        if over:
            self.e.ptr("move", *start, "sleep 60 down sleep 50 glide", *over, "250 sleep 50 glide", *end, "400 sleep 300 up sleep 60")
        else:
            self.e.drag(start, end)
        if want:
            self.e.file(self.e.dir / want / "f.txt")
        else:
            time.sleep(0.4)
        got = [d.name for d in dirs if (d / "f.txt").exists()]
        assert got == ([want] if want else []), f"dropped at {end}, for {want}, but landed in {got}"
        for d in got:
            (self.e.dir / d / "f.txt").unlink()


def layouts(e):
    d = Desk(e)
    d.do('focus({ workspace = "11" })')
    d.terms("c")
    d.do('focus({ workspace = "1" })')
    e.source(uri(e.src / "f.txt")), d.terms("a", "b"), e.daemon()
    middle = lambda w: (lambda x, y, w, h: (x + w // 2, y + h // 3))(*d.box(f"term-{w}"))
    for w in "a", "b", "c":
        d.lands(w, middle(w))
    yield "tiled, two monitors"
    d.do('layout("togglesplit")')
    d.lands("a", middle("a")), d.lands("b", middle("b"))
    yield "split turned"
    d.terms("d")
    d.mode("scrolling")
    d.do('focus({ window = "class:test.src" })')
    assert any(c["at"][0] >= 1920 and c["workspace"]["id"] == 1 for c in e.clients()), "no column is scrolled out"
    d.lands("a", middle("a"))
    for x in 2000, 2700, 3200, 3700:
        d.lands("c", (x, 300))
    yield "scrolling: the terminal on the other monitor is not covered by columns that are scrolled out"
    d.do('focus({ window = "class:term-d" })')
    x, y, w, h = d.box("term-d")
    d.lands("d", (x + w // 2, 800), d.card(x + 100, 200)), d.lands("c", (2300, 300), d.card(x + 100, 200))
    yield "scrolling: moved to another column"
    d.do('focus({ window = "class:test.src" })')
    x, y, w, h = next(d.box(f"term-{t}") for t in "abd" if 1700 < d.box(f"term-{t}")[0] < 1920)
    cut = next(t for t in "abd" if d.box(f"term-{t}")[0] == x)
    d.lands(cut, (1910, 300), d.card(2300, 300), over=(1500, 300))
    e.until(lambda: d.box(f"term-{cut}")[0] < 1700, "the column did not scroll into view, so this tested nothing")
    yield "scrolling: a column cut off at the edge scrolls into view on release and still gets the file"
    d.mode("dwindle")
    d.do('focus({ window = "class:term-b" })'), d.do("group.toggle()")
    d.do('focus({ window = "class:term-a" })')
    for way in "l", "r", "u", "d":
        e.run("hyprctl", "eval", f'hl.dispatch(hl.dsp.window.move({{ into_group = "{way}" }}))')
    time.sleep(0.4)
    tabs = [c for c in e.clients() if c["grouped"]]
    assert len(tabs) == 2, [c["class"] for c in tabs]
    for _ in 1, 2:
        front = next(c for c in e.clients() if c["grouped"] and c["visible"])["class"][-1]
        d.lands(front, middle(front))
        d.do(f'focus({{ window = "class:term-{front}" }})'), d.do("group.next()")
    yield "tabs: the one in front gets it"
    e.quiet()


def overlays(e):
    d = Desk(e)
    e.source(uri(e.src / "f.txt")), d.terms("a", "b"), e.sink(), e.daemon()
    d.mode("floating")
    d.place("test.src", 1300, 60, 400, 300), d.place("test.sink", 1300, 700, 400, 300)
    d.place("a", 60, 100, 700, 700), d.place("b", 500, 300, 700, 700)
    e.ptr("move 800 600 sleep 60 down sleep 30 up sleep 200")
    d.lands("b", (650, 500)), d.lands("a", (250, 250)), d.lands("b", (1100, 900))
    e.ptr("move 250 250 sleep 60 down sleep 30 up sleep 200")
    d.lands("a", (650, 500))
    yield "floating: the window in front gets it, also after another was raised"
    d.place("b", 1600, 400, 700, 500)
    d.lands("b", (1800, 600)), d.lands("b", (2100, 600))
    yield "floating across two monitors: a target on both"
    d.do('focus({ window = "class:term-b" })'), d.do('window.move({ workspace = "special:scratchpad", follow = false })')
    d.lands("a", (250, 250))
    scratchpad = lambda: d.do('workspace.toggle_special("scratchpad")')
    scratchpad()
    x, y, w, h = d.box("term-b")
    d.lands("b", (x + w // 2, y + h - 200), d.card(x + 60, y + 60))
    d.terms("c")
    d.do('window.float({ action = "on", window = "class:term-c" })'), d.place("c", x + 300, y + 200, 500, 400), d.do('window.pin({ window = "class:term-c" })')
    e.shot("pinned")
    d.lands("c", (x + 500, y + 300), d.card(x + 60, y + 60))
    e.run("hyprctl", "eval", 'hl.dispatch(hl.dsp.window.close({ window = "class:term-c" }))')
    e.gone("term-c")
    scratchpad()
    d.lands("a", (250, 250))
    yield "scratchpad: gets it while open, nothing while closed; a pinned terminal is above it"
    d.do('window.fullscreen({ mode = "maximized", window = "class:term-a" })')
    d.lands("a", (300, 900), d.card(960, 300))
    yield "full width"
    e.quiet()


GROUPS = {"layouts": layouts, "overlays": overlays, "naming": naming, "naming-more": naming_more, "keyboard": keyboard, "installer": installer, "plugin": plugin, "shell": shell, "launched": tmux_launched, "changes": changes, "stuck": stuck, "foreign": foreign, "privacy": privacy, "herdr": herdr, "trouble": trouble, "basic": basic, "cards": cards, "chrome": chrome, "firefox": firefox, "tmux": tmux, "scaled": scaled}


def run(group, keep):
    out, e, t = [], None, time.time()
    try:
        e = Env(group, "1", "omarchy", "3840x1080") if group in ("layouts", "overlays") else Env(group, "1.6" if group == "scaled" else "1")
        for what in GROUPS[group](e):
            out.append(f"  ok    {what}")
        assert "panicked" not in e.log("daemon"), e.log("daemon")
        ok = True
    except BaseException as x:
        ok = False
        if e:
            e.shot("FAILED")
        where = traceback.extract_tb(x.__traceback__)[1:2]
        out.append(f"  FAIL  {type(x).__name__}: {x} (line {where[0].lineno if where else '?'}), see target/e2e/{group}/")
    finally:
        if e:
            e.close(keep)
    return ok, f"{group} ({time.time() - t:.0f} s)\n" + "\n".join(out)


if __name__ == "__main__":
    keep = "--keep" in sys.argv
    groups = [a for a in sys.argv[1:] if not a.startswith("-")] or list(GROUPS)
    good = True
    # More at a time makes the compositors too slow for the timing to mean anything.
    with cf.ThreadPoolExecutor(min(len(groups), 6)) as ex:
        for f in cf.as_completed([ex.submit(run, g, keep) for g in groups]):
            ok, text = f.result()
            good &= ok
            print(text, flush=True)
    sys.exit(not good)
