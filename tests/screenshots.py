#!/usr/bin/env python3
"""Screenshots of the TUI as SVG, taken in a throwaway Ubuntu 24.04 container.

Nothing from the machine that runs this ends up in the pictures except its kernel version,
CPU model and load: the container has its own packages, SSH settings and journals.

    cargo build --release -p ht
    pip install pyte
    python3 tests/screenshots.py          # writes docs/screenshots/*.svg
"""
import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import termios
import time
from xml.sax.saxutils import escape

import pyte

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs", "screenshots")
BINARY = os.path.join(ROOT, "target", "release", "ht")
NAME = "tw-screenshots"
COLS, ROWS = 110, 34
CELL_W, CELL_H = 9, 19
BACKGROUND, TEXT = "#0f172a", "#e2e8f0"
NAMED = {
    "black": "#0f172a", "red": "#f87171", "green": "#4ade80", "brown": "#fbbf24",
    "blue": "#60a5fa", "magenta": "#c084fc", "cyan": "#22d3ee", "white": "#f8fafc",
}
SETUP = (
    "set -e; export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; "
    "apt-get install -y -qq openssh-server unattended-upgrades >/dev/null; "
    "printf 'APT::Periodic::Unattended-Upgrade \"0\";\\n' >/etc/apt/apt.conf.d/20auto-upgrades; "
    "mkdir -p /run/sshd; echo 'PermitRootLogin yes' >/etc/ssh/sshd_config.d/99-demo.conf; "
    "touch /tmp/ready; exec sleep 1800"
)


def color(value, fallback):
    if value == "default":
        return fallback
    if value in NAMED:
        return NAMED[value]
    return "#" + value


def svg(screen, path):
    width, height = COLS * CELL_W + 24, ROWS * CELL_H + 24
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}">',
        f'<rect width="100%" height="100%" rx="10" fill="{BACKGROUND}"/>',
        '<g font-family="DejaVu Sans Mono, Menlo, Consolas, monospace" font-size="15" xml:space="preserve">',
    ]
    for y in range(ROWS):
        line = screen.buffer[y]
        x = 0
        while x < COLS:
            cell = line[x]
            key = (cell.fg, cell.bg, cell.bold, cell.reverse)
            run = ""
            start = x
            while x < COLS and (line[x].fg, line[x].bg, line[x].bold, line[x].reverse) == key:
                run += line[x].data
                x += 1
            fg, bg = color(cell.fg, TEXT), color(cell.bg, BACKGROUND)
            if cell.reverse:
                fg, bg = bg, fg
            left, top, span = 12 + start * CELL_W, 12 + y * CELL_H, (x - start) * CELL_W
            if bg != BACKGROUND:
                parts.append(f'<rect x="{left}" y="{top}" width="{span}" height="{CELL_H}" fill="{bg}"/>')
            if run.strip():
                weight = ' font-weight="bold"' if cell.bold else ""
                parts.append(
                    f'<text x="{left}" y="{top + 14}" textLength="{span}" lengthAdjust="spacingAndGlyphs" '
                    f'fill="{fg}"{weight} style="white-space:pre">{escape(run)}</text>'
                )
    parts.append("</g></svg>")
    with open(path, "w", encoding="utf-8") as out:
        out.write("\n".join(parts) + "\n")


class Terminal:
    def __init__(self, command):
        self.pid, self.fd = pty.fork()
        if not self.pid:
            fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
            os.execvp(command[0], command)
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)

    def pump(self, seconds, needle=None):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if select.select([self.fd], [], [], 0.2)[0]:
                self.stream.feed(os.read(self.fd, 65536))
            if needle and any(needle in line for line in self.screen.display):
                self.pump(1.5)
                return True
        if needle:
            print("\n".join(self.screen.display), file=sys.stderr)
            raise SystemExit(f"screen not found: {needle}")
        return False

    def key(self, keys, wait=1.0, needle=None):
        wait = max(wait, 90) if needle else wait
        os.write(self.fd, keys.encode())
        self.pump(wait, needle)

    def shot(self, name):
        svg(self.screen, os.path.join(OUT, f"{name}.svg"))
        print(name, flush=True)


def main():
    os.makedirs(OUT, exist_ok=True)
    subprocess.run(["docker", "rm", "-f", NAME], capture_output=True, check=False)
    subprocess.run(
        ["docker", "run", "-d", "--rm", "--name", NAME, "--hostname", "demo-server",
         "-v", f"{BINARY}:/usr/local/bin/ht:ro", "ubuntu:24.04", "sh", "-c", SETUP],
        check=True, capture_output=True,
    )
    try:
        for _ in range(600):
            if subprocess.run(["docker", "exec", NAME, "test", "-e", "/tmp/ready"], check=False).returncode == 0:
                break
            time.sleep(1)
        else:
            raise SystemExit("the container did not get ready")
        term = Terminal(["docker", "exec", "-it", "-e", "TERM=xterm-256color", "-e", "TW_ICONS=plain",
                         "-w", "/root", NAME, "ht"])
        term.pump(300, "UPDATES AVAILABLE")
        term.shot("01-updates-offer")
        term.key("c", needle="PACKAGE UPDATES")
        term.key(" ")
        term.shot("02-updates")
        term.key("\x1b", 3, needle="WHAT IS THE SERVER")
        term.pump(120, "listening ports")
        term.shot("03-start")
        term.key("f", needle="PROBLEMS")
        term.shot("04-problems")
        # Turn automatic updates on for real (inside the container), so that history has an entry.
        for _ in range(8):
            if any("▌ ● fix   Turn on automatic" in line for line in term.screen.display):
                break
            term.key("\x1b[B", 1)
        term.key("\r", needle="CONFIRM")
        term.shot("05-confirm")
        term.key("APPLY", 0.5)
        term.key("\r", 3)
        term.key("\r", 1)
        term.key("\x1b", 3)
        term.pump(120, "listening ports")
        term.key("P", needle="PROGRAMS")
        term.key("a")
        term.shot("11-programs")
        term.key("\x1b", 1)
        term.key("H", needle="HISTORY")
        term.shot("06-history")
        term.key("\x1b", 1)
        term.key("D", 3)
        term.pump(90, "CPU busy")
        term.shot("07-diagnosis")
        term.key("\x1b", 1)
        term.key("\r", 3, needle="PLAN DETAILS")
        term.shot("08-plan")
        term.key("m", 1.5)
        term.key("M", 2)
        term.pump(600, "BASELINE  (")
        term.shot("09-charts")
        term.key("?", 1.5)
        term.shot("10-keys")
        os.kill(term.pid, signal.SIGKILL)
        os.waitpid(term.pid, 0)
    finally:
        subprocess.run(["docker", "rm", "-f", NAME], capture_output=True, check=False)


if __name__ == "__main__":
    main()
