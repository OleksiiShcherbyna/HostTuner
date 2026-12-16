#!/usr/bin/env python3
"""The animated demo in the README: check, problems found, one fixed, the history.

Recorded from the real program in a throwaway Ubuntu 24.04 container, like
`tests/screenshots.py`, whose terminal driver it uses.

    cargo build --release -p tw
    pip install pyte pillow
    python3 tests/demo_gif.py [path/to/tw]      # writes docs/screenshots/demo.gif
"""
import os
import signal
import subprocess
import sys
import time

from PIL import Image, ImageDraw, ImageFont

import screenshots as base

FONTS = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono{}.ttf"
REGULAR = ImageFont.truetype(FONTS.format(""), 14)
BOLD = ImageFont.truetype(FONTS.format("-Bold"), 14)
NAME = base.NAME
frames = []


def picture(screen, caption):
    width = base.COLS * base.CELL_W + 24
    height = base.ROWS * base.CELL_H + 24 + 34
    image = Image.new("RGB", (width, height), base.BACKGROUND)
    draw = ImageDraw.Draw(image)
    for y in range(base.ROWS):
        line = screen.buffer[y]
        for x in range(base.COLS):
            cell = line[x]
            fg = base.color(cell.fg, base.TEXT)
            bg = base.color(cell.bg, base.BACKGROUND)
            if cell.reverse:
                fg, bg = bg, fg
            left, top = 12 + x * base.CELL_W, 12 + y * base.CELL_H
            if bg != base.BACKGROUND:
                draw.rectangle([left, top, left + base.CELL_W - 1, top + base.CELL_H - 1], fill=bg)
            if cell.data.strip():
                draw.text((left, top + 1), cell.data, font=BOLD if cell.bold else REGULAR, fill=fg)
    draw.rectangle([0, height - 34, width, height], fill="#1e293b")
    draw.text((14, height - 25), caption, font=BOLD, fill="#e2e8f0")
    return image


def show(term, caption, seconds):
    frames.append((picture(term.screen, caption), int(seconds * 1000)))
    print(f"{seconds:>4}s  {caption}", flush=True)


def main():
    binary = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else base.BINARY)
    subprocess.run(["docker", "rm", "-f", NAME], capture_output=True, check=False)
    subprocess.run(
        ["docker", "run", "-d", "--rm", "--name", NAME, "--hostname", "demo-server", "--cpus", "2",
         "-v", f"{binary}:/usr/local/bin/tw:ro", "ubuntu:24.04", "sh", "-c", base.SETUP],
        check=True, capture_output=True,
    )
    try:
        for _ in range(900):
            if subprocess.run(["docker", "exec", NAME, "test", "-e", "/tmp/ready"], check=False).returncode == 0:
                break
            time.sleep(1)
        else:
            raise SystemExit("the container did not get ready")
        term = base.Terminal(["docker", "exec", "-it", "-e", "TERM=xterm-256color", "-e", "TW_ICONS=plain",
                              "-w", "/root", NAME, "tw"])
        term.pump(400, "UPDATES AVAILABLE")
        show(term, "1. sudo tw checks the server: updates are waiting", 3)
        term.key("\x1b", 3, needle="WHAT IS THE SERVER")
        term.pump(180, "listening ports")
        show(term, "2. The check is done. Nothing has been changed", 3.5)
        term.key("f", needle="PROBLEMS")
        show(term, "3. Problems found, each with what the fix changes and its risk", 4.5)
        for _ in range(8):
            if any("▌ ● fix   Turn on automatic" in line for line in term.screen.display):
                break
            term.key("\x1b[B", 1)
            show(term, "3. Problems found, each with what the fix changes and its risk", 0.6)
        show(term, "4. Choose one: automatic security updates", 2.5)
        term.key("\r", needle="CONFIRM")
        show(term, "5. Nothing happens until you type the word", 2.5)
        for letter in "APPLY":
            term.key(letter, 0.4)
            show(term, "5. Nothing happens until you type the word", 0.3)
        term.key("\r", 5)
        show(term, "6. Done, and checked", 3.5)
        term.key("\r", 1)
        term.key("\x1b", 3)
        term.pump(180, "listening ports")
        term.key("H", needle="HISTORY")
        show(term, "7. Every change is in the history and can be rolled back", 4.5)
        os.kill(term.pid, signal.SIGKILL)
        os.waitpid(term.pid, 0)
    finally:
        subprocess.run(["docker", "rm", "-f", NAME], capture_output=True, check=False)
    images = [f.quantize(colors=64, dither=Image.Dither.NONE) for f, _ in frames]
    out = os.path.join(base.OUT, "demo.gif")
    images[0].save(out, save_all=True, append_images=images[1:],
                   duration=[d for _, d in frames], loop=0, optimize=True)
    print(out, os.path.getsize(out), "bytes", sum(d for _, d in frames) / 1000, "s")


if __name__ == "__main__":
    main()
