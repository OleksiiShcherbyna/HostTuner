import pty, os, select, fcntl, termios, struct, time, sys
pid, fd = pty.fork()
if not pid:
    fcntl.ioctl(1, termios.TIOCSWINSZ, struct.pack('HHHH', 45, 170, 0, 0))
    os.environ['TERM'] = 'xterm-256color'
    os.execv('/usr/local/bin/tw', ['tw'])
buf = b''
def pump(t=1.0):
    global buf
    if select.select([fd], [], [], t)[0]:
        buf += os.read(fd, 65536)
def key(k):
    os.write(fd, k.encode()); time.sleep(.4)
def wait(needle, limit=240):
    global buf
    end = time.monotonic() + limit
    while time.monotonic() < end:
        if needle.encode() in buf:
            print('OK', needle, flush=True); buf = buf[buf.index(needle.encode()) + len(needle.encode()):]; return
        pump()
    print(buf.decode(errors='replace')[-1500:])
    raise SystemExit('нет экрана: ' + needle)
def swappiness(n):
    got = open('/proc/sys/vm/swappiness').read().strip()
    assert got == str(n), got
    print('swappiness', n, flush=True)
def reboot_prompt():
    end = time.monotonic() + 20
    while time.monotonic() < end and not has('ручной'):
        pump(1)
    if has('ручной'): key('R')
def has(text):
    return text.encode() in buf
def until(cond, what, limit=420):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        if cond(): print('OK', what, flush=True); return
        pump(1)
    print(buf.decode(errors='replace')[-800:])
    raise SystemExit('не наступило: ' + what)
def sw(): return open('/proc/sys/vm/swappiness').read().strip()
BASE = '/var/lib/tunewright/benchmarks/baseline.json'
wait('Шаг 2 из 9'); wait('Веб-сайт')
for _ in range(3): key('\x1b[B')
key('\r')
time.sleep(5); pump(2)
swappiness(60)
# без базового замера применение отклоняется
assert not os.path.exists(BASE)
key('a'); wait('применить'); key('!')
reboot_prompt()
time.sleep(5); pump(2)
swappiness(60)
assert not os.path.exists(BASE)
print('OK применение без замера отклонено', flush=True)
key('m'); time.sleep(2)
key('M')
until(lambda: os.path.exists(BASE), 'базовый замер сохранён')
time.sleep(3); pump(2)
key('a'); wait('применить'); key('!')
reboot_prompt()
until(lambda: sw() == '10', 'swappiness стал 10', 120)
time.sleep(3)
key('k'); time.sleep(2)
swappiness(10)
key('q')
print('PASS tui flow')
