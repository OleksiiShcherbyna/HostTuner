# Runs the real TUI in a pseudo-terminal inside a disposable guest and records the raw terminal
# stream plus named checkpoints. A host-side script replays it into screen snapshots.
import fcntl, json, os, pty, select, struct, sys, termios, time
ROWS, COLS = 48, 170
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack('HHHH', ROWS, COLS, 0, 0))
    os.environ['TERM'] = 'xterm-256color'
    os.environ['TW_NO_UPDATE_OFFER'] = '1'
    os.execv('/usr/local/bin/tw', ['tw'])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', ROWS, COLS, 0, 0))
raw = bytearray()
marks = []
def pump(t=1.0):
    if select.select([fd], [], [], t)[0]:
        try:
            raw.extend(os.read(fd, 65536))
        except OSError:
            pass
def settle(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        pump(0.5)
def key(k, wait=1.5):
    os.write(fd, k.encode()); settle(wait)
def mark(name):
    settle(1.5)
    marks.append({'name': name, 'offset': len(raw)})
    print('mark', name, flush=True)
def until(cond, what, limit=900):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        if cond():
            print('ok', what, flush=True); return
        pump(1)
    raise SystemExit('timeout: ' + what)
def sw(): return open('/proc/sys/vm/swappiness').read().strip()
def reboot_prompt():
    # Some plans ask for a separate reboot consent after "!". Press R only if that screen shows.
    settle(4)
    if b'manual' in bytes(raw[-4000:]) and b'reboot' in bytes(raw[-4000:]):
        key('R')
B = '/var/lib/tunewright/benchmarks/'
until(lambda: b'listening ports' in raw, 'background check finished', 900)
settle(2); mark('start')
for _ in range(3): key('\x1b[B', 0.6)
mark('task-selected')
key('\r', 5); mark('plan')
key('m', 2); mark('measure-consent')
key('M', 3); mark('measuring')
until(lambda: os.path.exists(B + 'baseline.json'), 'baseline saved')
settle(6); mark('baseline-charts')
key('a', 3); mark('confirm-apply')
key('!', 3); reboot_prompt()
until(lambda: sw() == '10', 'swappiness 10', 120)
settle(4); mark('applied')
key('m', 2); key('M', 3); mark('measuring-after')
until(lambda: os.path.exists(B + 'after.json'), 'after saved')
settle(6); mark('after-charts')
key('v', 2); mark('after-text-view')
key('v', 2)
key('r', 4)
until(lambda: sw() == '60', 'rolled back', 120)
settle(3); mark('rolled-back')
key('q', 1)
open('/tmp/tui.raw', 'wb').write(bytes(raw))
json.dump({'rows': ROWS, 'cols': COLS, 'marks': marks}, open('/tmp/tui.marks', 'w'))
print('recorded', len(raw), 'bytes')
