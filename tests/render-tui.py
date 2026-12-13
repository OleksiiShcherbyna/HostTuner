# Host side: replay a recorded terminal stream into text screenshots. Needs `pip install pyte`.
import json, sys, pyte
raw_path, marks_path = sys.argv[1], sys.argv[2]
raw = open(raw_path, 'rb').read()
meta = json.load(open(marks_path))
screen = pyte.Screen(meta['cols'], meta['rows'])
stream = pyte.ByteStream(screen)
pos = 0
for mark in meta['marks']:
    stream.feed(raw[pos:mark['offset']]); pos = mark['offset']
    print('=' * 20, mark['name'], '=' * 20)
    lines = [l.rstrip() for l in screen.display]
    while lines and not lines[-1]: lines.pop()
    print('\n'.join(lines))
