#!/usr/bin/env python3
"""Drive a TUI in a pseudo-terminal and save its final screen as a PNG window.

    uv run -q --with pyte --with pillow python3 scripts/screenshot.py \\
        --out assets/x.png --cols 100 --rows 30 [--args "--no-images"] \\
        [--home DIR] [--wait 2] [--delay 0.2] [--settle 0.8] [--title TEXT] \\
        BIN DOC [STEP ...]

Each STEP is a space-separated list of keys, sent one by one with --delay
between them. A key is a name from KEYS below (ESC ENTER SPACE TAB S-TAB BS
UP PGDN F1 C-n M-x ...), SLEEP:1.5 to pause, or literal text typed as is.
--home sets HOME, so the app reads e.g. $HOME/Library/Application Support/
wodu/config.toml (macOS) or $HOME/.config/wodu/config.toml (Linux) and keeps
its saved state out of the real one. --dump prints the screen as text.

Pictures are drawn as Kitty draws them: the terminal says it knows Kitty's
graphics protocol, and the pixels the app sends are pasted where its
placeholder characters stand. --no-graphics is a terminal without it.
"""
import argparse, base64, fcntl, os, pty, re, select, shlex, signal, struct, sys, termios, time  # noqa: E401

import pyte
from PIL import Image, ImageDraw, ImageFilter, ImageFont

KEYS = {'ESC': b'\x1b', 'ENTER': b'\r', 'TAB': b'\t', 'S-TAB': b'\x1b[Z', 'BS': b'\x7f',
        'SPACE': b' ', 'UP': b'\x1b[A', 'DOWN': b'\x1b[B', 'RIGHT': b'\x1b[C',
        'LEFT': b'\x1b[D', 'HOME': b'\x1b[H', 'END': b'\x1b[F', 'PGUP': b'\x1b[5~',
        'PGDN': b'\x1b[6~', 'INS': b'\x1b[2~', 'DEL': b'\x1b[3~', 'C-SPACE': b'\x00',
        'F1': b'\x1bOP', 'F2': b'\x1bOQ', 'F3': b'\x1bOR', 'F4': b'\x1bOS'}
KEYS.update({f'F{n}': f'\x1b[{c}~'.encode() for n, c in zip(range(5, 13), (15, 17, 18, 19, 20, 21, 23, 24))})
KEYS.update({f'C-{c}': bytes([ord(c) - 96]) for c in 'abcdefghijklmnopqrstuvwxyz'})

# Dark theme. ANSI order: black red green yellow blue magenta cyan white, then bright.
# crossterm sends ratatui's Red..Gray as 256-colour 1..7, DarkGray as 8, LightRed..White as 9..15.
BG, FG, CURSOR = '1e1f29', 'e6e6e6', 'e6e6e6'
ANSI = ['21222c', 'ff6e6e', '7ee08f', 'f0c674', '6b9bf2', 'c792ea', '78d6e6', 'c5c8d6',
        '8b90a8', 'ff8f8f', 'a3f0b2', 'ffdd8a', '93b8ff', 'dcb1ff', 'a4eef8', 'ffffff']
ANSI_BG = {4: '4f7fdc', 8: '44475a'}  # fills: Blue under White text, DarkGray status bar
NAMES = {n: i for i, n in enumerate('black red green brown blue magenta cyan white'.split())}
NAMES.update({'bright' + n: i + 8 for n, i in NAMES.items()}, bfightmagenta=13)  # pyte typo, SGR 105
CHROME = {'dots': ('ff5f57', 'febc2e', '28c840'), 'title': '8b90a8', 'edge': (255, 255, 255, 26)}

USER, MAC, LINUX = os.path.expanduser('~/Library/Fonts/'), '/System/Library/Fonts/', '/usr/share/fonts/'
FONT_SETS = [  # (regular, bold, italic, bold italic) as (path, ttc index); the first found wins
    [(f'{USER}CaskaydiaCoveNerdFontMono-{s}.ttf', 0) for s in ('Regular', 'Bold', 'Italic', 'BoldItalic')],
    [(MAC + 'Menlo.ttc', i) for i in range(4)],
    [(f'{LINUX}truetype/dejavu/DejaVuSansMono{s}.ttf', 0) for s in ('', '-Bold', '-Oblique', '-BoldOblique')],
]
FALLBACKS = [  # per-glyph fallbacks, in order: monospace first, then symbols, maths, CJK
    USER + 'DejaVuSansMNerdFontMono-Regular.ttf', USER + 'Iosevka.ttc', MAC + 'Menlo.ttc',
    MAC + 'Apple Symbols.ttf', MAC + 'Supplemental/STIXTwoMath.otf', MAC + 'Hiragino Sans GB.ttc',
    MAC + 'AppleSDGothicNeo.ttc', MAC + 'Supplemental/Arial Unicode.ttf', MAC + 'SFNS.ttf',
    LINUX + 'truetype/dejavu/DejaVuSans.ttf', LINUX + 'opentype/noto/NotoSansCJK-Regular.ttc']
EMOJI = MAC + 'Apple Color Emoji.ttc'


def rgb(h):
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def mix(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def lum(c):
    v = [x / 255 / 12.92 if x <= 10 else ((x / 255 + .055) / 1.055) ** 2.4 for x in c]
    return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]


def legible(fg, bg, k):
    """Lift dark text on a dark fill toward white until contrast >= k (like iTerm2's setting)."""
    if k <= 0 or lum(bg) > .1:
        return fg
    lifts = (mix(fg, (255, 255, 255), i / 20) for i in range(21))
    return next((c for c in lifts if (lum(c) + .05) / (lum(bg) + .05) >= k), fg)


class Term(pyte.Screen):
    """pyte screen that answers the app's queries, keeps 256-colour 0-15 as names
    (so the theme applies) and tints the 24-step grey ramp to suit the theme."""

    def __init__(self, cols, rows, fd):
        super().__init__(cols, rows)
        self.fd = fd
        self.images = {}

    def write_process_input(self, data):  # replies to ESC[6n (cursor) and ESC[c (device)
        os.write(self.fd, data.encode())

    def select_graphic_rendition(self, *attrs, **_):
        out, a = [], list(attrs)
        while a:
            x = a.pop(0)
            if x in (38, 48) and len(a) >= 2 and a[0] == 5 and a[1] < 16:
                n = a[1]
                out.append((30 if x == 38 else 40) + n if n < 8 else (90 if x == 38 else 100) + n - 8)
                del a[:2]
            elif x in (38, 48) and len(a) >= 2 and a[0] == 5 and a[1] >= 232:
                v = 8 + (a[1] - 232) * 10
                out += [x, 2, max(0, v - 3), v, min(255, v + 10)]
                del a[:2]
            elif x in (38, 48) and a:
                k = 2 if a[0] == 5 else 4 if a[0] == 2 else 1
                out += [x] + a[:k]
                del a[:k]
            else:
                out.append(x)
        super().select_graphic_rendition(*out)


PLACEHOLDER = '\U0010eeee'  # a cell of a picture; the marks on it are its row and column


def diacritics():
    """The marks that count 0, 1, 2... on a placeholder: kitty's
    rowcolumn-diacritics.txt is those of Unicode 6.0 in class 230 that
    stand alone, in order; only as many as a screen has rows are needed."""
    return [chr(c) for c in (
        0x305, 0x30D, 0x30E, 0x310, 0x312, 0x33D, 0x33E, 0x33F, 0x346, 0x34A, 0x34B, 0x34C, 0x350,
        0x351, 0x352, 0x357, 0x35B, 0x363, 0x364, 0x365, 0x366, 0x367, 0x368, 0x369, 0x36A, 0x36B,
        0x36C, 0x36D, 0x36E, 0x36F, 0x483, 0x484, 0x485, 0x486, 0x487, 0x592, 0x593, 0x594, 0x595,
        0x597, 0x598, 0x599, 0x59C, 0x59D, 0x59E, 0x59F, 0x5A0, 0x5A1, 0x5A8, 0x5A9, 0x5AB, 0x5AC,
        0x5AF, 0x5C4, 0x610, 0x611, 0x612, 0x613, 0x614, 0x615, 0x616, 0x617, 0x657, 0x658)]


COUNT = {mark: n for n, mark in enumerate(diacritics())}


class Graphics:
    """Takes Kitty's graphics commands out of what the app writes, and answers
    them: pyte would print them as text."""

    def __init__(self, fd, screen, cell):
        self.fd, self.screen, self.cell = fd, screen, cell
        self.rest, self.open, self.sent = b'', None, []

    def filter(self, data):
        data, self.rest = self.rest + data, b''
        out = []
        while True:
            at = data.find(b'\x1b_G')
            if at < 0:
                break
            end = data.find(b'\x1b\\', at)
            if end < 0:
                self.rest, data = data[at:], data[:at]
                break
            out.append(data[:at])
            self.command(data[at + 3:end])
            data = data[end + 2:]
        if not self.rest and (cut := re.search(rb'\x1b(_|\[[0-9;]*)?$', data)):
            self.rest, data = data[cut.start():], data[:cut.start()]
        data = b''.join(out) + data
        if b'\x1b[16t' in data:
            os.write(self.fd, b'\x1b[6;%d;%dt' % (self.cell[1], self.cell[0]))
            data = data.replace(b'\x1b[16t', b'')
        for code, colour in ((b'10', FG), (b'11', BG)):  # its text and background colours
            for end in (b'\x07', b'\x1b\\'):
                ask = b'\x1b]' + code + b';?' + end
                if ask in data:
                    parts = '/'.join(colour[i:i + 2] * 2 for i in (0, 2, 4))
                    os.write(self.fd, b'\x1b]' + code + b';rgb:' + parts.encode() + end)
                    data = data.replace(ask, b'')
        # pyte knows "save the cursor" by its older name only.
        return data.replace(b'\x1b[s', b'\x1b7').replace(b'\x1b[u', b'\x1b8')

    def command(self, body):
        keys, _, payload = body.partition(b';')
        keys = dict(k.split('=') for k in keys.decode().split(',') if k)
        if keys.get('a') == 'q':
            os.write(self.fd, b'\x1b_Gi=%s;OK\x1b\\' % keys['i'].encode())
            return
        if 'i' in keys:
            self.open, self.sent = keys, []
        if self.open is None:
            return
        self.sent.append(base64.b64decode(payload))
        if keys.get('m', '0') == '0':
            k = self.open
            mode = {'32': 'RGBA', '24': 'RGB'}[k.get('f', '32')]
            image = Image.frombytes(mode, (int(k['s']), int(k['v'])), b''.join(self.sent))
            self.screen.images = {**self.screen.images, int(k['i']) & 0xFFFFFF: image.convert('RGBA')}
            self.open = None


def run(a, seen=None, pressed=None):
    """Play a.steps and return the last screen. `seen(screen)` is called when
    the screen may have changed, `pressed(step)` before each step. `a.cell` is
    a cell's size in pixels, or None for a terminal without graphics."""
    cell = a.cell
    env = {k: v for k, v in os.environ.items() if not k.startswith(
        ('TERM_PROGRAM', 'KITTY', 'ITERM', 'WEZTERM', 'GHOSTTY', 'TMUX', 'LC_TERMINAL', 'VTE'))}
    if a.home:
        env['HOME'] = os.path.abspath(a.home)
        for k in ('XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_STATE_HOME', 'XDG_CACHE_HOME'):
            env.pop(k, None)
    env.update(TERM='xterm-256color', COLORTERM='truecolor', COLUMNS=str(a.cols), LINES=str(a.rows))
    argv = [a.bin] + ([a.doc] if a.doc else []) + shlex.split(a.args)
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execvpe(a.bin, argv, env)
        finally:
            os._exit(127)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', a.rows, a.cols, *(n * c for n, c in zip((a.cols, a.rows), cell or (0, 0)))))
    screen = Term(a.cols, a.rows, fd)
    stream = pyte.ByteStream(screen)
    graphics = Graphics(fd, screen, cell) if cell else None

    def pump(secs):
        end = time.time() + secs
        while (left := end - time.time()) > 0:
            if select.select([fd], [], [], min(left, 0.05))[0]:
                try:
                    data = os.read(fd, 65536) or b''
                except OSError:  # EIO: the app has exited
                    return
                stream.feed(graphics.filter(data) if graphics else data)
                if seen:
                    seen(screen)

    pump(a.wait)
    for step in a.steps:
        if pressed:
            pressed(step)
        for k in step.split():
            if k.startswith('SLEEP:'):
                pump(float(k[6:]))
                continue
            os.write(fd, KEYS.get(k, b'\x1b' + k[2:].encode() if k.startswith('M-') and len(k) > 2
                                  else k.encode()))
            pump(a.delay)
    pump(a.settle)
    if os.waitpid(pid, os.WNOHANG)[0]:
        print(f'warning: {a.bin} exited before the capture', file=sys.stderr)
    else:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    os.close(fd)
    return screen


class Fonts:
    def __init__(self, size, font=None):
        sets = [[(font, 0)] * 4] if font else FONT_SETS
        styles = next(s for s in sets if os.path.exists(s[0][0]))
        styles = [(p, i) if os.path.exists(p) else styles[0] for p, i in styles]
        self.styles = [ImageFont.truetype(p, size, index=i) for p, i in styles]
        self.fallbacks = [ImageFont.truetype(p, size) for p in FALLBACKS if os.path.exists(p)]
        self.emoji = ImageFont.truetype(EMOJI, 160) if os.path.exists(EMOJI) else None
        self.size, self.cache, self.notdef, self.emojis = size, {}, {}, {}

    def _has(self, f, ch):
        def mask(c):
            im = Image.new('L', (self.size * 3, self.size * 2))
            ImageDraw.Draw(im).text((self.size // 2, self.size // 3), c, font=f, fill=255)
            return im.tobytes()
        if f not in self.notdef:
            self.notdef[f] = mask('\U0010fffd')
        return ch.isspace() or mask(ch) != self.notdef[f]

    def pick(self, ch, style):
        """Font for ch in style (0 regular, 1 bold, 2 italic, 3 bold italic); None means emoji."""
        key = (ch, style)
        if key not in self.cache:
            chain = [self.styles[style], self.styles[0]] + self.fallbacks
            self.cache[key] = next((f for f in chain if self._has(f, ch[0])),
                                   None if self.emoji_image(ch) else self.styles[style])
        return self.cache[key]

    def emoji_image(self, ch):
        if ch not in self.emojis:
            im = Image.new('RGBA', (220, 200))
            if self.emoji:
                ImageDraw.Draw(im).text((10, 10), ch, font=self.emoji, embedded_color=True)
            box = im.getbbox()
            self.emojis[ch] = im.crop(box) if box else None
        return self.emojis[ch]


BOX = {'╴': (0, 0, 0, 1), '╵': (1, 0, 0, 0), '╶': (0, 1, 0, 0), '╷': (0, 0, 1, 0)}
for _chars, _w in (('─│┌┐└┘├┤┬┴┼', 1), ('━┃┏┓┗┛┣┫┳┻╋', 2), ('═║╔╗╚╝╠╣╦╩╬', 3)):
    for _c, _arms in zip(_chars, ('0101', '1010', '0110', '0011', '1100', '1001',
                                  '1110', '1011', '0111', '1101', '1111')):
        BOX[_c] = tuple(_w * int(x) for x in _arms)  # (up, right, down, left)
ROUND = {'╭': (1, 1), '╮': (-1, 1), '╰': (1, -1), '╯': (-1, -1)}  # (dx, dy) of the two arms
BLOCK = {'█': (0, 0, 1, 1), '▀': (0, 0, 1, .5), '▐': (.5, 0, 1, 1), '▔': (0, 0, 1, 1 / 8),
         '▕': (7 / 8, 0, 1, 1)}
BLOCK.update({c: (0, 1 - n / 8, 1, 1) for n, c in enumerate('▁▂▃▄▅▆▇', 1)})
BLOCK.update({c: (0, 0, n / 8, 1) for n, c in enumerate('▏▎▍▌▋▊▉', 1)})
SHADE = {'░': .25, '▒': .5, '▓': .75}


def draw_special(d, ch, x, y, w, h, fg, bg, t):
    """Draw box/block characters as shapes so they join across cells."""
    if ch in BLOCK:
        x0, y0, x1, y1 = BLOCK[ch]
        d.rectangle([x + round(x0 * w), y + round(y0 * h), x + round(x1 * w) - 1,
                     y + round(y1 * h) - 1], fill=fg)
        return True
    if ch in SHADE:
        d.rectangle([x, y, x + w - 1, y + h - 1], fill=mix(bg, fg, SHADE[ch]))
        return True
    cx, cy = x + w // 2, y + h // 2

    def hl(x0, x1, yc, th):
        lo, hi = max(x, x0 - th // 2), min(x + w, x1 - th // 2 + th)
        d.rectangle([lo, yc - th // 2, hi - 1, yc - th // 2 + th - 1], fill=fg)

    def vl(y0, y1, xc, th):
        lo, hi = max(y, y0 - th // 2), min(y + h, y1 - th // 2 + th)
        d.rectangle([xc - th // 2, lo, xc - th // 2 + th - 1, hi - 1], fill=fg)

    if ch in ROUND:
        dx, dy = ROUND[ch]
        r = w // 2
        ax, ay, lo, hi = cx + dx * r, cy + dy * r, r + t // 2, r + t - t // 2 - 1
        start = {(1, 1): 180, (-1, 1): 270, (-1, -1): 0, (1, -1): 90}[dx, dy]
        d.arc([ax - lo, ay - lo, ax + hi, ay + hi], start, start + 90, fill=fg, width=t)
        hl(*sorted((cx + dx * r, x + w if dx > 0 else x)), cy, t)
        vl(*sorted((cy + dy * r, y + h if dy > 0 else y)), cx, t)
        return True
    if ch not in BOX:
        return False
    up, rt, dn, lf = BOX[ch]
    if 3 not in (up, rt, dn, lf):  # light or heavy: arms meet in the centre band
        th = t * max(up, rt, dn, lf)
        lf and hl(x, cx, cy, th), rt and hl(cx, x + w, cy, th)
        up and vl(y, cy, cx, th), dn and vl(cy, y + h, cx, th)
        return True
    A, o = {'u': up, 'r': rt, 'd': dn, 'l': lf}, max(t + 1, round(w / 5))
    for s, yc, opp in (('u', cy - o, 'd'), ('d', cy + o, 'u')):
        if A['l']:
            hl(x, cx - o if A[s] else cx + o if A[opp] and not A['r'] else cx, yc, t)
        if A['r']:
            hl(cx + o if A[s] else cx - o if A[opp] and not A['l'] else cx, x + w, yc, t)
    for s, xc, opp in (('l', cx - o, 'r'), ('r', cx + o, 'l')):
        if A['u']:
            vl(y, cy - o if A[s] else cy + o if A[opp] and not A['d'] else cy, xc, t)
        if A['d']:
            vl(cy + o if A[s] else cy - o if A[opp] and not A['u'] else cy, y + h, xc, t)
    return True


def colour(name, default, as_bg):
    """pyte stores 'default', a colour name, or 'rrggbb' for 256-colour and truecolour."""
    if name in NAMES:
        i = NAMES[name]
        return rgb(ANSI_BG.get(i, ANSI[i]) if as_bg else ANSI[i])
    return rgb(name) if len(name) == 6 else rgb(default)


def render_grid(screen, fonts, cw, chh, s, cursor, contrast):
    img = Image.new('RGB', (screen.columns * cw, screen.lines * chh), rgb(BG))
    d = ImageDraw.Draw(img)
    asc, desc = fonts.styles[0].getmetrics()
    base_off = (chh - asc - desc) // 2 + asc
    t = max(1, round(s))
    cur = None if screen.cursor.hidden or cursor == 'none' else (screen.cursor.x, screen.cursor.y)
    for row in range(screen.lines):
        line = screen.buffer[row]
        skip = False
        part = None  # the picture, and the row and column of it in the cell before
        for col in range(screen.columns):
            c = line[col]
            if skip or (c.data == '' and col > 0):
                skip = False
                continue  # right half of a wide character
            if c.data[:1] == PLACEHOLDER:
                if len(c.data) > 2:  # row, column, and the id's first byte, which is left out
                    part = (int(c.fg, 16), COUNT[c.data[1]], COUNT[c.data[2]])
                elif part:
                    part = (part[0], part[1], part[2] + 1)
                if part and part[0] in screen.images:
                    px, py = part[2] * cw, part[1] * chh
                    tile = screen.images[part[0]].crop((px, py, px + cw, py + chh))
                    img.paste(tile, (col * cw, row * chh), tile)
                continue
            # Pictographs such as 🖼️ (with VS16) are two cells wide in ratatui
            # and most terminals, but pyte gives them one: the next is stale.
            wide = col + 1 < screen.columns and c.data[:1] >= '\U0001F000'

            span = 2 if col + 1 < screen.columns and (line[col + 1].data == '' or wide) else 1
            skip = wide
            fg, bg = colour(c.fg, FG, False), colour(c.bg, BG, not c.reverse)
            if c.reverse:
                fg, bg = bg, fg
            x, y, w = col * cw, row * chh, span * cw
            if (col, row) == cur and cursor == 'block':
                fg, bg = bg, rgb(CURSOR)
            if bg != rgb(BG):
                d.rectangle([x, y, x + w - 1, y + chh - 1], fill=bg)
            ch = c.data or ' '
            if not ch.isspace() and not draw_special(d, ch, x, y, w, chh, fg, bg, t):
                f = fonts.pick(ch, (1 if c.bold else 0) + (2 if c.italics else 0))
                if f is None:
                    e = fonts.emoji_image(ch).copy()
                    e.thumbnail((w, round(chh * .8)), Image.LANCZOS)
                    img.paste(e, (x + (w - e.width) // 2, y + (chh - e.height) // 2), e)
                else:
                    d.text((x + (w - f.getlength(ch)) / 2, y + base_off), ch, font=f,
                           fill=legible(fg, bg, contrast), anchor='ls')
            if c.underscore:
                d.rectangle([x, y + base_off + 2 * t, x + w - 1, y + base_off + 3 * t - 1], fill=fg)
            if c.strikethrough:
                ys = y + base_off - asc * 3 // 10
                d.rectangle([x, ys, x + w - 1, ys + t - 1], fill=fg)
            if (col, row) == cur and cursor == 'bar':
                d.rectangle([x, y, x + 2 * t - 1, y + chh - 1], fill=rgb(CURSOR))
    return img


def rounded_mask(size, radius, inset=0, ss=4):
    """Anti-aliased rounded-rectangle mask (supersampled)."""
    m = Image.new('L', (size[0] * ss, size[1] * ss))
    ImageDraw.Draw(m).rounded_rectangle([inset * ss, inset * ss, (size[0] - inset) * ss - 1,
                                         (size[1] - inset) * ss - 1], radius * ss, fill=255)
    return m.resize(size, Image.LANCZOS)


def frame(grid, s, title, font):
    pad, bar, margin, radius = round(14 * s), round(34 * s), round(44 * s), round(10 * s)
    W, H = grid.width + 2 * pad, bar + grid.height + pad
    win = Image.new('RGBA', (W, H), rgb(BG) + (255,))
    d = ImageDraw.Draw(win)
    r, cy = round(6 * s), bar // 2
    for i, c in enumerate(CHROME['dots']):
        cx = round(20 * s + i * 20 * s)
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=rgb(c))
    if title:
        d.text((W / 2, cy), title, font=font.font_variant(size=round(13 * s)),
               fill=rgb(CHROME['title']), anchor='mm')
    win.paste(grid, (pad, bar))
    edge = Image.new('RGBA', (W, H), CHROME['edge'])
    ring = Image.eval(rounded_mask((W, H), radius - max(1, round(s)), max(1, round(s))),
                      lambda v: 255 - v)
    win.alpha_composite(Image.composite(edge, Image.new('RGBA', (W, H)), ring))
    win.putalpha(rounded_mask((W, H), radius))
    out = Image.new('RGBA', (W + 2 * margin, H + 2 * margin), (0, 0, 0, 0))
    shadow = Image.new('L', out.size)
    ImageDraw.Draw(shadow).rounded_rectangle(
        [margin, margin + round(10 * s), margin + W, margin + H + round(6 * s)], radius, fill=120)
    shadow = shadow.filter(ImageFilter.GaussianBlur(round(16 * s)))
    out.paste(Image.new('RGBA', out.size, (0, 0, 0, 255)), (0, 0), shadow)
    out.alpha_composite(win, (margin, margin))
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    p.add_argument('bin')
    p.add_argument('doc')
    p.add_argument('steps', nargs='*', help='space-separated keys per step')
    p.add_argument('--out', required=True, help='PNG to write')
    for flag, kind, default, text in (
            ('cols', int, 100, 'terminal columns'), ('rows', int, 30, 'terminal rows'),
            ('args', str, '', 'extra arguments for BIN, after DOC'),
            ('home', str, None, 'fake HOME directory (config and saved state)'),
            ('wait', float, 2.0, 'startup wait, seconds'), ('delay', float, 0.2, 'wait after each key'),
            ('settle', float, 0.8, 'wait after the last key'), ('title', str, '', 'window title'),
            ('scale', float, 2.0, 'pixel scale (2 = retina)'), ('font-size', float, 15.0, 'at scale 1'),
            ('line-height', float, 19.0, 'cell height at scale 1'),
            ('font', str, None, 'monospace TTF/OTF to use for every style'),
            ('min-contrast', float, 4.5, 'lift text darker than this on dark fills (0 = off)')):
        p.add_argument('--' + flag, type=kind, default=default, help=text)
    p.add_argument('--cursor', choices=('block', 'bar', 'none'), default='block')
    p.add_argument('--dump', action='store_true', help='print the final screen as text')
    p.add_argument('--no-graphics', action='store_true', help='a terminal that draws no pictures')
    p.add_argument('--light', action='store_true', help='a light terminal (Solarized-like beige)')
    argv = sys.argv[1:]
    if '--args' in argv[:-1]:  # let --args take a value that starts with '-'
        i = argv.index('--args')
        argv[i:i + 2] = ['--args=' + argv[i + 1]]
    a = p.parse_args(argv)
    if a.light:
        global BG, FG, CURSOR, ANSI, ANSI_BG
        BG, FG, CURSOR = 'eee8d5', '3b3b3b', '3b3b3b'
        ANSI = ['073642', 'c8312d', '5f8700', 'a07a00', '2a6fc0', 'b02f7a', '1f8a85', 'eee8d5',
                '7b6a4f', 'cb4b16', '6a7f00', 'b58900', '268bd2', '6c71c4', '2aa198', 'fdf6e3']
        ANSI_BG = {}
        a.min_contrast = 0

    fonts = Fonts(round(a.font_size * a.scale), a.font)
    cw, chh = round(fonts.styles[0].getlength('M')), round(a.line_height * a.scale)
    a.cell = None if a.no_graphics else (cw, chh)
    screen = run(a)
    if a.dump:
        print('\n'.join(line.rstrip() for line in screen.display))
    grid = render_grid(screen, fonts, cw, chh, a.scale, a.cursor, a.min_contrast)
    img = frame(grid, a.scale, a.title, fonts.styles[0])
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    img.save(a.out, optimize=True)
    print(f'{a.out}: {img.width}x{img.height}', file=sys.stderr)


if __name__ == '__main__':
    main()
