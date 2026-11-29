//! The swarm behind penix.dev.
//!
//! Particles drift on a curl-noise field, flock through a coarse density grid
//! and gather into the formation of whichever section is on screen. The grid
//! is then shaded like a fragment shader, one character cell at a time, and
//! blitted from a 6×10 bitmap font into an RGBA framebuffer. The page copies
//! that buffer, and a cell-sized glow buffer under it, to two canvas 2D
//! layers, so nothing here needs WebGL, and nothing reads a canvas back.

#![no_std]

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

const CW: usize = 6;
const CH: usize = 10;
const MAX_PIXELS: usize = 2048 * 1280;
const MAX_CELLS: usize = MAX_PIXELS / (CW * CH) + 4096;
const MAX_P: usize = 40_000;
const WORD_N: usize = 8192;
const MAX_CALM: usize = 16;
const MAX_TILES: usize = 4096;
const LEADERS: usize = 10;
const GLYPHS: usize = 96;
const INK_N: usize = 32;
const FREE: u32 = u32::MAX;
const TAU: f32 = 6.283_185_5;
const PI: f32 = 3.141_592_7;

// Formations, as numbered by data-form in the page.
const WORD: u32 = 1;
const ORBIT: u32 = 2;
const HOSTS: u32 = 3;
const ORACLE: u32 = 4;
const FAN: u32 = 5;
const TILES: u32 = 6;
const GALAXY: u32 = 7;

const BG: [f32; 3] = [8.0, 9.0, 11.0];

// Cold slate, bone, apricot, vermilion, white heat.
const STOPS: [(f32, [f32; 3]); 6] = [
    (0.00, [42.0, 52.0, 66.0]),
    (0.20, [112.0, 126.0, 146.0]),
    (0.42, [226.0, 218.0, 202.0]),
    (0.62, [246.0, 172.0, 100.0]),
    (0.80, [255.0, 92.0, 38.0]),
    (1.00, [255.0, 242.0, 224.0]),
];

// Glyphs as rows of '#' and '.', separated by '|'. Five-by-eight glyphs sit
// one pixel below the top of their 6×10 cell; six-by-ten ones fill it, so
// lines and corners join their neighbours. Uppercase keys are drawing glyphs:
// H V F B are lines (─ │ ╱ ╲), Q W E R corners (┌ ┐ └ ┘), L is λ, and ` is a
// single dot.
const FONT: &str = "\
0 .###.|#...#|#..##|#.#.#|##..#|#...#|.###.|.....
1 ..#..|.##..|..#..|..#..|..#..|..#..|.###.|.....
2 .###.|#...#|....#|...#.|..#..|.#...|#####|.....
3 #####|...#.|..#..|...#.|....#|#...#|.###.|.....
4 ...#.|..##.|.#.#.|#..#.|#####|...#.|...#.|.....
5 #####|#....|####.|....#|....#|#...#|.###.|.....
6 ..##.|.#...|#....|####.|#...#|#...#|.###.|.....
7 #####|....#|...#.|..#..|.#...|.#...|.#...|.....
8 .###.|#...#|#...#|.###.|#...#|#...#|.###.|.....
9 .###.|#...#|#...#|.####|....#|...#.|.##..|.....
a .....|.....|.###.|....#|.####|#...#|.####|.....
b #....|#....|####.|#...#|#...#|#...#|####.|.....
c .....|.....|.###.|#....|#....|#...#|.###.|.....
d ....#|....#|.####|#...#|#...#|#...#|.####|.....
e .....|.....|.###.|#...#|#####|#....|.###.|.....
f ..##.|.#...|.#...|###..|.#...|.#...|.#...|.....
g .....|.....|.####|#...#|#...#|.####|....#|.###.
h #....|#....|#.##.|##..#|#...#|#...#|#...#|.....
i ..#..|.....|.##..|..#..|..#..|..#..|.###.|.....
j ...#.|.....|..##.|...#.|...#.|...#.|#..#.|.##..
k #....|#....|#..#.|#.#..|##...|#.#..|#..#.|.....
l .##..|..#..|..#..|..#..|..#..|..#..|.###.|.....
m .....|.....|##.#.|#.#.#|#.#.#|#...#|#...#|.....
n .....|.....|#.##.|##..#|#...#|#...#|#...#|.....
o .....|.....|.###.|#...#|#...#|#...#|.###.|.....
p .....|.....|####.|#...#|#...#|####.|#....|#....
q .....|.....|.####|#...#|#...#|.####|....#|....#
r .....|.....|#.##.|##..#|#....|#....|#....|.....
s .....|.....|.####|#....|.###.|....#|####.|.....
t .#...|.#...|###..|.#...|.#...|.#..#|..##.|.....
u .....|.....|#...#|#...#|#...#|#..##|.##.#|.....
v .....|.....|#...#|#...#|#...#|.#.#.|..#..|.....
w .....|.....|#...#|#...#|#.#.#|#.#.#|.#.#.|.....
x .....|.....|#...#|.#.#.|..#..|.#.#.|#...#|.....
y .....|.....|#...#|#...#|#...#|.####|....#|.###.
z .....|.....|#####|...#.|..#..|.#...|#####|.....
. .....|.....|.....|.....|.....|.##..|.##..|.....
, .....|.....|.....|.....|.....|.##..|..#..|.#...
: .....|.....|.##..|.##..|.....|.##..|.##..|.....
- .....|.....|.....|.....|.###.|.....|.....|.....
~ .....|.....|.....|.##.#|#..#.|.....|.....|.....
= .....|.....|.....|#####|.....|#####|.....|.....
+ .....|.....|..#..|..#..|#####|..#..|..#..|.....
* .....|..#..|#.#.#|.###.|#.#.#|..#..|.....|.....
# .....|.#.#.|#####|.#.#.|#####|.#.#.|.....|.....
% ##...|##..#|...#.|..#..|.#...|#..##|...##|.....
@ .###.|#...#|#.###|#.#.#|#.##.|#....|.####|.....
$ ..#..|.####|#.#..|.###.|..#.#|####.|..#..|.....
> .....|.....|.#...|..#..|...#.|..#..|.#...|.....
/ ....#|....#|...#.|..#..|.#...|#....|#....|.....
_ .....|.....|.....|.....|.....|.....|.....|#####
' ..#..|..#..|.....|.....|.....|.....|.....|.....
` .....|.....|.....|.....|..#..|.....|.....|.....
L ##...|..#..|..#..|.#.#.|.#.#.|#...#|#...#|.....
H ......|......|......|......|......|######|......|......|......|......
V ..#...|..#...|..#...|..#...|..#...|..#...|..#...|..#...|..#...|..#...
F .....#|....#.|....#.|...#..|...#..|..#...|..#...|.#....|.#....|#.....
B #.....|.#....|.#....|..#...|..#...|...#..|...#..|....#.|....#.|.....#
Q ......|......|......|......|......|..####|..#...|..#...|..#...|..#...
W ......|......|......|......|......|###...|..#...|..#...|..#...|..#...
E ..#...|..#...|..#...|..#...|..#...|..####|......|......|......|......
R ..#...|..#...|..#...|..#...|..#...|###...|......|......|......|......
";

// The oracle formation shows the same store paths twice.
const NAMES: [&str; 16] = [
    "glibc", "bash", "gcc", "openssl", "python3", "rustc", "systemd", "hyprland", "linux",
    "coreutils", "claude-code", "zlib", "curl", "pipewire", "mesa", "nixos-system",
];
const BASE32: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";

// What the terminal in the PenixOS formation types.
const TERM: [&str; 6] = [
    "$ claude",
    "> put a clock in the bar",
    "editing /etc/penixos/host.nix",
    "$ sudo penixos-rebuild test",
    "> looks good, keep it",
    "$ sudo penixos-rebuild switch",
];

#[derive(Clone, Copy)]
struct Stage {
    id: u32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

#[derive(Clone, Copy)]
struct Tile {
    dx: u16,
    dy: u16,
    ch: u8,
    kind: u8,
    idx: u16,
}

// A stage's geometry for one frame, in framebuffer pixels and cells.
#[derive(Clone, Copy)]
struct Shape {
    id: u32,
    y1: f32,
    cx: f32,
    cy: f32,
    sw: f32,
    sh: f32,
    c0: i32,
    r0: i32,
    gc: i32,
    gr: i32,
    oc: i32,
    orr: i32,
    gap: i32,
    bx: i32,
    by: i32,
    stacked: bool,
    scale: f32,
}

#[derive(Clone, Copy)]
struct Target {
    x: f32,
    y: f32,
    ch: u8,
    warm: f32,
    snap: bool,
    jump: bool,
}

struct World {
    ready: bool,
    still: bool,
    mobile: bool,
    w: usize,
    h: usize,
    cols: usize,
    rows: usize,
    n: usize,
    live: usize,
    t: f32,

    x: [f32; MAX_P],
    y: [f32; MAX_P],
    vx: [f32; MAX_P],
    vy: [f32; MAX_P],
    heat: [f32; MAX_P],
    ch: [u8; MAX_P],
    pu: [f32; MAX_P],
    ps: [f32; MAX_P],
    pa: [f32; MAX_P],
    pb: [f32; MAX_P],
    pd: [f32; MAX_P],
    rank: [[u32; MAX_P]; 2],
    cur: usize,

    cnt: [u16; MAX_CELLS],
    cvx: [f32; MAX_CELLS],
    cvy: [f32; MAX_CELLS],
    chot: [f32; MAX_CELLS],
    cch: [u8; MAX_CELLS],
    ink: [f32; MAX_CELLS],
    temp: [f32; MAX_CELLS],
    gch: [u8; MAX_CELLS],
    dir: [u8; MAX_CELLS],
    calmc: [f32; MAX_CELLS],
    gl: [f32; MAX_CELLS * 3],
    gl2: [f32; MAX_CELLS * 3],
    glow: [u8; MAX_CELLS * 4],
    fb: [u8; MAX_PIXELS * 4],

    wx: [f32; WORD_N],
    wy: [f32; WORD_N],
    word_w: f32,
    word_h: f32,
    word_hw: f32,
    otxt: [[u8; 40]; 16],
    tiles: [Tile; MAX_TILES],
    ntiles: usize,
    tiles_key: u32,
    tchars: u32,
    bar_h: u32,

    mx: f32,
    my: f32,
    m_on: bool,
    scroll_v: f32,
    calm: [[f32; 5]; MAX_CALM],
    ncalm: usize,
    stage: [Stage; 2],
    switched: f32,

    // Free particles fly in flocks, each around a wandering leader.
    lx: [f32; LEADERS],
    ly: [f32; LEADERS],
    lvx: [f32; LEADERS],
    lvy: [f32; LEADERS],
    nlead: usize,

    font: [[u8; CH]; GLYPHS],
    gi: [u8; 128],
    dither: [u8; 4],
    ramp: [u8; 16],
    nramp: usize,
    pal: [[u8; 3]; 256],
    inklut: [f32; INK_N],
}

const NO_STAGE: Stage = Stage { id: 0, x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 };
const NO_TILE: Tile = Tile { dx: 0, dy: 0, ch: 0, kind: 0, idx: 0 };

// All zeros, so the 15 MB of state lands in .bss instead of the binary.
static mut WORLD: World = World {
    ready: false,
    still: false,
    mobile: false,
    w: 0,
    h: 0,
    cols: 0,
    rows: 0,
    n: 0,
    live: 0,
    t: 0.0,
    x: [0.0; MAX_P],
    y: [0.0; MAX_P],
    vx: [0.0; MAX_P],
    vy: [0.0; MAX_P],
    heat: [0.0; MAX_P],
    ch: [0; MAX_P],
    pu: [0.0; MAX_P],
    ps: [0.0; MAX_P],
    pa: [0.0; MAX_P],
    pb: [0.0; MAX_P],
    pd: [0.0; MAX_P],
    rank: [[0; MAX_P]; 2],
    cur: 0,
    cnt: [0; MAX_CELLS],
    cvx: [0.0; MAX_CELLS],
    cvy: [0.0; MAX_CELLS],
    chot: [0.0; MAX_CELLS],
    cch: [0; MAX_CELLS],
    ink: [0.0; MAX_CELLS],
    temp: [0.0; MAX_CELLS],
    gch: [0; MAX_CELLS],
    dir: [0; MAX_CELLS],
    calmc: [0.0; MAX_CELLS],
    gl: [0.0; MAX_CELLS * 3],
    gl2: [0.0; MAX_CELLS * 3],
    glow: [0; MAX_CELLS * 4],
    fb: [0; MAX_PIXELS * 4],
    wx: [0.0; WORD_N],
    wy: [0.0; WORD_N],
    word_w: 0.0,
    word_h: 0.0,
    word_hw: 0.0,
    otxt: [[0; 40]; 16],
    tiles: [NO_TILE; MAX_TILES],
    ntiles: 0,
    tiles_key: 0,
    tchars: 0,
    bar_h: 0,
    mx: 0.0,
    my: 0.0,
    m_on: false,
    scroll_v: 0.0,
    calm: [[0.0; 5]; MAX_CALM],
    ncalm: 0,
    stage: [NO_STAGE; 2],
    switched: 0.0,
    lx: [0.0; LEADERS],
    ly: [0.0; LEADERS],
    lvx: [0.0; LEADERS],
    lvy: [0.0; LEADERS],
    nlead: 0,
    font: [[0; CH]; GLYPHS],
    gi: [0; 128],
    dither: [0; 4],
    ramp: [0; 16],
    nramp: 0,
    pal: [[0; 3]; 256],
    inklut: [0.0; INK_N],
};

fn world() -> &'static mut World {
    // The page is single-threaded and every export runs to completion.
    unsafe { &mut *core::ptr::addr_of_mut!(WORLD) }
}

// ---- math (no std here, and these are fast enough for pictures) ----

#[inline]
fn abs(x: f32) -> f32 {
    f32::from_bits(x.to_bits() & 0x7fff_ffff)
}

#[inline]
fn floor(x: f32) -> f32 {
    let i = x as i32 as f32;
    if i > x {
        i - 1.0
    } else {
        i
    }
}

#[inline]
fn fract(x: f32) -> f32 {
    x - floor(x)
}

#[inline]
fn clamp01(x: f32) -> f32 {
    x.max(0.0).min(1.0)
}

#[inline]
fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let y = f32::from_bits(0x5f37_5a86 - (x.to_bits() >> 1));
    let y = y * (1.5 - 0.5 * x * y * y);
    let y = y * (1.5 - 0.5 * x * y * y);
    x * y
}

#[inline]
fn sin(x: f32) -> f32 {
    let x = x - TAU * floor(x * (1.0 / TAU) + 0.5);
    let y = 1.273_239_5 * x - 0.405_284_73 * x * abs(x);
    0.225 * (y * abs(y) - y) + y
}

#[inline]
fn cos(x: f32) -> f32 {
    sin(x + 0.5 * PI)
}

#[inline]
fn exp(x: f32) -> f32 {
    let t = x.max(-30.0).min(30.0) * 1.442_695;
    let i = floor(t);
    let f = t - i;
    let p = 1.0 + f * (0.693_147_2 + f * (0.240_226_5 + f * (0.055_504_1 + f * 0.009_618_1)));
    f32::from_bits(((i as i32 + 127) as u32) << 23) * p
}

#[inline]
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn h01(x: u32) -> f32 {
    (hash(x) >> 8) as f32 * (1.0 / 16_777_216.0)
}

const GRADS: [(f32, f32); 16] = [
    (1.0, 0.0),
    (0.924, 0.383),
    (0.707, 0.707),
    (0.383, 0.924),
    (0.0, 1.0),
    (-0.383, 0.924),
    (-0.707, 0.707),
    (-0.924, 0.383),
    (-1.0, 0.0),
    (-0.924, -0.383),
    (-0.707, -0.707),
    (-0.383, -0.924),
    (0.0, -1.0),
    (0.383, -0.924),
    (0.707, -0.707),
    (0.924, -0.383),
];

#[inline]
fn grad(i: i32, j: i32) -> (f32, f32) {
    let h = hash((i as u32).wrapping_mul(0x8da6_b343) ^ (j as u32).wrapping_mul(0xd816_3841));
    GRADS[(h >> 28) as usize]
}

// The gradient of 2D gradient noise (quintic fade), analytically.
fn noise_grad(x: f32, y: f32) -> (f32, f32) {
    let fx0 = floor(x);
    let fy0 = floor(y);
    let (i, j) = (fx0 as i32, fy0 as i32);
    let (fx, fy) = (x - fx0, y - fy0);
    let (ax, ay) = grad(i, j);
    let (bx, by) = grad(i + 1, j);
    let (cx, cy) = grad(i, j + 1);
    let (dx, dy) = grad(i + 1, j + 1);
    let va = ax * fx + ay * fy;
    let vb = bx * (fx - 1.0) + by * fy;
    let vc = cx * fx + cy * (fy - 1.0);
    let vd = dx * (fx - 1.0) + dy * (fy - 1.0);
    let u = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let v = fy * fy * fy * (fy * (fy * 6.0 - 15.0) + 10.0);
    let du = 30.0 * fx * fx * (fx * (fx - 2.0) + 1.0);
    let dv = 30.0 * fy * fy * (fy * (fy - 2.0) + 1.0);
    let k1 = vb - va;
    let k2 = vc - va;
    let k3 = va - vb - vc + vd;
    let gx = ax + (bx - ax) * u + (cx - ax) * v + (ax - bx - cx + dx) * u * v + du * (k1 + k3 * v);
    let gy = ay + (by - ay) * u + (cy - ay) * v + (ay - by - cy + dy) * u * v + dv * (k2 + k3 * u);
    (gx, gy)
}

// Divergence-free flow: the curl of two octaves of drifting noise.
fn curl(x: f32, y: f32, t: f32) -> (f32, f32) {
    let (ax, ay) = noise_grad(x + t * 0.11, y - t * 0.07);
    let (bx, by) = noise_grad(x * 2.3 - t * 0.09 + 17.3, y * 2.3 + t * 0.05 - 4.1);
    (ay + by * 0.5, -(ax + bx * 0.5))
}

// ---- setup ----

fn load_font(s: &mut World) {
    let mut g = 1;
    for line in FONT.lines() {
        if line.len() < 3 {
            continue;
        }
        let mut rows = [0u8; CH];
        let mut n = 0;
        let mut wide = false;
        for part in line[2..].split('|') {
            wide |= part.len() == CW;
            let mut bits = 0u8;
            for (c, b) in part.bytes().enumerate() {
                if b == b'#' {
                    bits |= 1 << c;
                }
            }
            if n < CH {
                rows[n] = bits;
            }
            n += 1;
        }
        if !wide {
            for r in (0..8).rev() {
                rows[r + 1] = rows[r];
            }
            rows[0] = 0;
            rows[9] = 0;
        }
        s.font[g] = rows;
        s.gi[line.as_bytes()[0] as usize] = g as u8;
        g += 1;
    }
    // Ordered dither at 25, 50, 75 and 100 percent.
    for level in 1..=4u8 {
        let mut rows = [0u8; CH];
        for (r, row) in rows.iter_mut().enumerate() {
            for c in 0..CW {
                if [[0u8, 2], [3, 1]][r & 1][c & 1] < level {
                    *row |= 1 << c;
                }
            }
        }
        s.font[g] = rows;
        s.dither[level as usize - 1] = g as u8;
        g += 1;
    }
    // The density ramp, sorted by how many pixels each glyph lights.
    let mut ramp = [0u8; 16];
    let mut n = 0;
    for &c in b"`.:-~=+*o%#8@" {
        ramp[n] = s.gi[c as usize];
        n += 1;
    }
    let cover = |g: u8| -> u32 { s.font[g as usize].iter().map(|r| r.count_ones()).sum() };
    for i in 1..n {
        let mut j = i;
        while j > 0 && cover(ramp[j - 1]) > cover(ramp[j]) {
            ramp.swap(j - 1, j);
            j -= 1;
        }
    }
    s.ramp = ramp;
    s.nramp = n;
}

fn build_palette(s: &mut World) {
    for i in 0..256 {
        let t = i as f32 / 255.0;
        let mut k = 0;
        while k < STOPS.len() - 2 && t > STOPS[k + 1].0 {
            k += 1;
        }
        let (t0, a) = STOPS[k];
        let (t1, b) = STOPS[k + 1];
        let f = clamp01((t - t0) / (t1 - t0));
        for c in 0..3 {
            s.pal[i][c] = (a[c] + (b[c] - a[c]) * f) as u8;
        }
    }
}

fn build_oracle(s: &mut World) {
    for (r, name) in NAMES.iter().enumerate() {
        let mut row = [b' '; 40];
        let mut n = 0;
        for k in 0..12 {
            row[n] = BASE32[(hash((r * 31 + k) as u32 ^ 0x51ed_270b) >> 27) as usize];
            n += 1;
        }
        for &c in b"-".iter().chain(name.as_bytes()).chain(b".drv") {
            row[n] = c;
            n += 1;
        }
        s.otxt[r] = row;
    }
}

fn seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (pax, pay, bax, bay) = (px - ax, py - ay, bx - ax, by - ay);
    let h = clamp01((pax * bax + pay * bay) / (bax * bax + bay * bay));
    let (dx, dy) = (pax - bax * h, pay - bay * h);
    sqrt(dx * dx + dy * dy)
}

fn ring(px: f32, py: f32, cx: f32, cy: f32) -> f32 {
    let (dx, dy) = (px - cx, py - cy);
    abs(sqrt(dx * dx + dy * dy) - 0.5)
}

// "penix" as a monoline geometric wordmark: x-height 1, baseline 0, y up.
fn word_sdf(x: f32, y: f32, hw: f32) -> f32 {
    let mut d = seg(x, y, 0.0, -0.52, 0.0, 1.0);
    d = d.min(ring(x, y, 0.5, 0.5));
    let e = x - 1.42;
    let (dx, dy) = (e - 0.5, y - 0.5);
    let sine = dy / (sqrt(dx * dx + dy * dy) + 1e-6);
    if !(dx > 0.0 && sine > -0.8 && sine < -0.06) {
        d = d.min(ring(e, y, 0.5, 0.5));
    }
    d = d.min(seg(e, y, 0.0, 0.5, 1.0, 0.5));
    let n = x - 2.84;
    d = d.min(seg(n, y, 0.0, 0.0, 0.0, 1.0));
    if y >= 0.5 {
        d = d.min(ring(n, y, 0.5, 0.5));
    }
    d = d.min(seg(n, y, 1.0, 0.0, 1.0, 0.5));
    let i = x - 4.26;
    d = d.min(seg(i, y, 0.0, 0.0, 0.0, 1.0));
    let dot = sqrt(i * i + (y - 1.42) * (y - 1.42)) - hw * 0.3;
    let xx = x - 4.68;
    d = d.min(seg(xx, y, 0.0, 0.0, 0.9, 1.0));
    d = d.min(seg(xx, y, 0.0, 1.0, 0.9, 0.0));
    (d - hw).min(dot - hw)
}

fn build_word(s: &mut World, hw: f32) {
    let (bx0, bx1) = (-hw - 0.02, 5.58 + hw + 0.02);
    let (by0, by1) = (-0.52 - hw - 0.02, 1.42 + hw * 1.3 + 0.02);
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    let mut n = 0;
    let mut k = 0u32;
    while n < WORD_N && k < 600_000 {
        let x = bx0 + h01(k.wrapping_mul(2).wrapping_add(11)) * bw;
        let y = by0 + h01(k.wrapping_mul(2).wrapping_add(12)) * bh;
        k += 1;
        if word_sdf(x, y, hw) < 0.0 {
            s.wx[n] = (x - bx0) / bw;
            s.wy[n] = 1.0 - (y - by0) / bh;
            n += 1;
        }
    }
    let filled = n.max(1);
    while n < WORD_N {
        s.wx[n] = s.wx[n % filled];
        s.wy[n] = s.wy[n % filled];
        n += 1;
    }
    s.word_w = bw;
    s.word_h = bh;
    s.word_hw = hw;
}

fn tile(s: &mut World, dx: usize, dy: usize, ch: u8, kind: u8, idx: u16) {
    if s.ntiles < MAX_TILES {
        s.tiles[s.ntiles] = Tile { dx: dx as u16, dy: dy as u16, ch, kind, idx };
        s.ntiles += 1;
    }
}

fn frame_box(s: &mut World, x0: usize, y0: usize, x1: usize, y1: usize, kind: u8) {
    let g = |c: u8| s.gi[c as usize];
    let (h, v, q, w, e, r) = (g(b'H'), g(b'V'), g(b'Q'), g(b'W'), g(b'E'), g(b'R'));
    for x in x0..=x1 {
        let (top, bottom) = if x == x0 {
            (q, e)
        } else if x == x1 {
            (w, r)
        } else {
            (h, h)
        };
        tile(s, x, y0, top, kind, 0);
        tile(s, x, y1, bottom, kind, 0);
    }
    for y in y0 + 1..y1 {
        tile(s, x0, y, v, kind, 0);
        tile(s, x1, y, v, kind, 0);
    }
}

// A tiled desktop: a bar, a terminal that types, a page and a monitor.
fn build_tiles(s: &mut World, gc: usize, gr: usize) {
    s.ntiles = 0;
    s.tchars = 0;
    s.bar_h = 1;
    if gc < 18 || gr < 12 {
        return;
    }
    let clock = b"12:30";
    for x in 0..gc {
        let c = match x {
            1 => b'1',
            3 => b'2',
            5 => b'3',
            _ if x + 6 >= gc && x + 1 < gc => clock[x + 6 - gc],
            _ => 0,
        };
        if c != 0 {
            let g = s.gi[c as usize];
            tile(s, x, 0, g, 0, 0);
        } else {
            let g = s.dither[0];
            tile(s, x, 0, g, 5, 0);
        }
    }
    let top = 2;
    let stacked = gc < 44;
    let (mw, mh) = if stacked { (gc - 1, top + (gr - top) * 3 / 5) } else { (gc * 3 / 5, gr - 1) };
    frame_box(s, 0, top, mw, mh, 1);
    let mut idx = 0u16;
    let mut last = top + 1;
    for (k, line) in TERM.iter().enumerate() {
        let y = top + 1 + k;
        if y + 1 >= mh {
            break;
        }
        for (c, b) in line.bytes().enumerate().take(mw - 3) {
            idx += 1;
            if b != b' ' {
                let g = s.gi[b as usize];
                tile(s, 2 + c, y, g, 2, idx);
            }
        }
        last = y;
    }
    s.tchars = idx as u32;
    if last + 1 < mh {
        tile(s, 2, last + 1, 0, 4, 0);
    }
    let (b1, b2) = if stacked {
        ((0, mh + 2, gc / 2 - 1, gr - 1), (gc / 2 + 1, mh + 2, gc - 1, gr - 1))
    } else {
        let mid = top + (gr - 1 - top) / 2;
        ((mw + 2, top, gc - 1, mid - 1), (mw + 2, mid + 1, gc - 1, gr - 1))
    };
    if b1.2 > b1.0 + 5 && b1.3 > b1.1 + 3 {
        frame_box(s, b1.0, b1.1, b1.2, b1.3, 0);
        let iw = b1.2 - b1.0 - 3;
        let (mut y, mut r) = (b1.1 + 1, 0u32);
        while y < b1.3 {
            let len = if r == 0 { iw * 3 / 5 } else { (iw as f32 * (0.35 + 0.6 * h01(r * 7 + 3))) as usize };
            let (g, kind) = if r == 0 { (s.gi[b'=' as usize], 0) } else { (s.gi[b'-' as usize], 5) };
            for x in 0..len.min(iw) {
                tile(s, b1.0 + 2 + x, y, g, kind, 0);
            }
            y += 2;
            r += 1;
        }
    }
    if b2.2 > b2.0 + 5 && b2.3 > b2.1 + 3 {
        frame_box(s, b2.0, b2.1, b2.2, b2.3, 0);
        let ih = b2.3 - b2.1 - 1;
        s.bar_h = ih as u32;
        let (mut x, mut col) = (b2.0 + 2, 0u16);
        while x + 1 < b2.2 {
            for level in 1..=ih {
                tile(s, x, b2.3 - level, level as u8, 3, col);
            }
            x += 2;
            col += 1;
        }
    }
}

// The share of particles each formation takes; the rest keep flocking. With
// about one particle per cell, this fills each shape four to seven deep.
fn bound_fraction(id: u32) -> f32 {
    match id {
        WORD => 0.46,
        ORBIT => 0.5,
        HOSTS => 0.36,
        ORACLE => 0.38,
        FAN => 0.46,
        TILES => 0.42,
        GALAXY => 0.55,
        _ => 0.0,
    }
}

// The box a formation covers plus a margin of two cells, which flocks steer
// around, so a dark moat keeps the shape legible.
fn form_box(s: &World, k: usize) -> Stage {
    let st = s.stage[k];
    let (mx, my) = (2.0 * CW as f32, 2.0 * CH as f32);
    if st.id != WORD {
        return Stage { id: st.id, x0: st.x0 - mx, y0: st.y0 - my, x1: st.x1 + mx, y1: st.y1 + my };
    }
    let f = shape(s, k);
    let (hw, hh) = (s.word_w * f.scale * 0.5 + mx, s.word_h * f.scale * 0.5 + my);
    Stage { id: st.id, x0: f.cx - hw, y0: f.cy - hh, x1: f.cx + hw, y1: f.cy + hh }
}

// Pushes a point out of every text block; returns the push as an acceleration.
fn keep_out(s: &World, x: f32, y: f32, push: f32) -> (f32, f32) {
    let (mut ax, mut ay) = (0.0, 0.0);
    let mut out = |x0: f32, y0: f32, x1: f32, y1: f32, wide: bool| {
        if x > x0 && x < x1 && y > y0 && y < y1 {
            let (l, r, t, b) = (x - x0, x1 - x, y - y0, y1 - y);
            if wide {
                ay += if t < b { -push } else { push };
            } else {
                let low = l.min(r).min(t).min(b);
                if low == l {
                    ax -= push;
                } else if low == r {
                    ax += push;
                } else if low == t {
                    ay -= push;
                } else {
                    ay += push;
                }
            }
        }
    };
    for r in s.calm.iter().take(s.ncalm).filter(|r| r[4] < 1.5) {
        out(r[0] - 4.0, r[1] - 4.0, r[2] + 4.0, r[3] + 4.0, r[4] > 0.5);
    }
    (ax, ay)
}

// Leaders wander on slow Lissajous paths over the whole screen and drift
// around the current formation; the first one follows the pointer. Text
// blocks only push the particles, so a flock parts around a paragraph.
fn move_leaders(s: &mut World, dt: f32) {
    let (w, h, t) = (s.w as f32, s.h as f32, s.t);
    let avoid = form_box(s, 0);
    for j in 0..s.nlead {
        let k = j as f32;
        let (tx, ty) = if j == 0 && s.m_on {
            (s.mx, s.my)
        } else {
            (
                w * (0.5 + 0.44 * sin(t * (0.11 + 0.017 * k) + k * 2.1) * cos(t * 0.031 + k * 0.9)),
                h * (0.5 + 0.42 * sin(t * (0.083 + 0.013 * k) + k * 1.3 + 0.7)),
            )
        };
        let (mut px, mut py) = (0.0, 0.0);
        let (x, y) = (s.lx[j], s.ly[j]);
        if avoid.id != 0 && x > avoid.x0 && x < avoid.x1 && y > avoid.y0 && y < avoid.y1 {
            px = if x < (avoid.x0 + avoid.x1) * 0.5 { -90.0 } else { 90.0 };
            py = if y < (avoid.y0 + avoid.y1) * 0.5 { -60.0 } else { 60.0 };
        }
        s.lvx[j] += ((tx - s.lx[j]) * 1.1 - s.lvx[j] * 1.5 + px) * dt;
        s.lvy[j] += ((ty - s.ly[j]) * 1.1 - s.lvy[j] * 1.5 + py) * dt;
        s.lx[j] += s.lvx[j] * dt;
        s.ly[j] += s.lvy[j] * dt;
    }
}

// ---- formations ----

#[inline]
fn floor_i(x: f32) -> i32 {
    floor(x) as i32
}

fn shape(s: &World, k: usize) -> Shape {
    let st = s.stage[k];
    let (x0, y0, x1, y1) = (st.x0, st.y0, st.x1, st.y1);
    let (sw, sh) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let c0 = -floor_i(-x0 / CW as f32);
    let r0 = -floor_i(-y0 / CH as f32);
    let gc = floor_i(x1 / CW as f32) - c0;
    let gr = floor_i(y1 / CH as f32) - r0;
    let stacked = gc < 50;
    let (oc, orr, gap) = if stacked {
        ((gc - 2).min(30), ((gr - 6) / 2).min(8), 6)
    } else {
        (((gc - 8) / 2).min(30), (gr - 2).min(16), 8)
    };
    let (bx, by) = if stacked {
        (c0 + (gc - oc) / 2, r0 + (gr - (2 * orr + gap)) / 2)
    } else {
        (c0 + (gc - (2 * oc + gap)) / 2, r0 + (gr - orr) / 2)
    };
    Shape {
        id: st.id,
        y1,
        cx: (x0 + x1) * 0.5,
        cy: (y0 + y1) * 0.5,
        sw,
        sh,
        c0,
        r0,
        gc,
        gr,
        oc,
        orr,
        gap,
        bx,
        by,
        stacked,
        scale: (sw * 0.9 / s.word_w).min(sh * 0.88 / s.word_h),
    }
}

// Where particle i (the rank-th bound one) belongs in formation f at time t.
fn target(s: &World, f: &Shape, i: usize, rank: u32, t: f32) -> Option<Target> {
    let (u, a, b) = (s.ps[i], s.pa[i], s.pb[i]);
    let mut g = Target { x: 0.0, y: 0.0, ch: 0, warm: 0.3, snap: false, jump: false };
    match f.id {
        WORD => {
            let q = (rank as usize).wrapping_mul(7) % WORD_N;
            let (bw, bh) = (s.word_w * f.scale, s.word_h * f.scale);
            let ph = a * TAU + t * 1.3;
            g.x = f.cx + (s.wx[q] - 0.5) * bw + cos(ph) * 1.5;
            g.y = f.cy + (s.wy[q] - 0.5) * bh + sin(ph * 1.13) * 1.2;
            // A warm band sweeps across the letters every few seconds.
            let band = s.wx[q] * 4.0 - fract(t * 0.13) * 7.0 + 1.5;
            g.warm = 0.34 + 0.52 * exp(-band * band * 3.0);
        }
        ORBIT => {
            let w = f.sw.min(f.sh * 2.5);
            if u < 0.7 {
                let rho = 0.72 + 0.36 * b;
                let th = a * TAU + 0.42 / (rho * sqrt(rho)) * t;
                let (c, sn) = (cos(th), sin(th));
                let (ex, ey) = (c * rho * 0.46 * w, sn * rho * 0.16 * w);
                g.x = f.cx + ex * 0.98 + ey * 0.2;
                g.y = f.cy - ex * 0.2 + ey * 0.98;
                g.warm = if sn > 0.0 { 0.62 } else { 0.3 };
            } else {
                let rc = 0.13 * w;
                let r = rc * sqrt(b) * (1.0 + 0.08 * sin(t * 2.6 + a * 40.0));
                let ph = a * TAU * 3.0 + t * (0.4 + b);
                g.x = f.cx + cos(ph) * r;
                g.y = f.cy + sin(ph) * r * 0.92;
                g.warm = 1.0 - 0.42 * (r / rc);
            }
        }
        HOSTS => {
            // Three hosts; every few seconds one of them evaluates again.
            let wide = f.sw > f.sh * 1.25;
            let host = rank % 3;
            let size = if wide { (f.sw / 4.2).min(f.sh * 0.6) } else { (f.sh / 4.2).min(f.sw * 0.6) };
            let off = (host as f32 - 1.0) * if wide { f.sw } else { f.sh } * 0.31;
            let (hx, hy) = if wide { (f.cx + off, f.cy) } else { (f.cx, f.cy + off) };
            let band = (b * 3.0) as u32;
            let r1 = h01(i as u32 ^ 0x6b43_a9b5);
            g.x = hx + (a - 0.5) * size;
            g.y = hy - 0.5 * size + (band as f32 + 0.1 + 0.62 * r1) * size / 3.0;
            g.warm = 0.24;
            let ph = t / 3.0;
            if host == (ph as u32) % 3 {
                let k = fract(ph);
                let pulse = if k < 0.32 { sin(k / 0.32 * PI) } else { 0.0 };
                let ang = h01(i as u32 ^ 0x1f35_6d29) * TAU;
                g.x += cos(ang) * size * 0.8 * pulse;
                g.y += sin(ang) * size * 0.8 * pulse;
                g.warm = 0.24 + 0.72 * clamp01(1.0 - k / 0.6);
            }
        }
        ORACLE => {
            if f.oc < 6 || f.orr < 2 {
                return None;
            }
            let (oc, orr) = (f.oc as u32, f.orr as u32);
            let cells = 2 * oc * orr;
            let k = rank % (cells + 6);
            let mut glyph = 0;
            let (mut col, mut row) = (0, 0);
            if k < cells {
                let blk = k / (oc * orr);
                let rr = (k % (oc * orr)) / oc;
                let cc = k % oc;
                let c = s.otxt[rr as usize][cc as usize];
                if c != b' ' {
                    glyph = s.gi[c as usize];
                    let (ox, oy) = if f.stacked {
                        (f.bx, f.by + blk as i32 * (f.orr + f.gap))
                    } else {
                        (f.bx + blk as i32 * (f.oc + f.gap), f.by)
                    };
                    col = ox + cc as i32;
                    row = oy + rr as i32;
                    g.warm = if rr == (t * 2.4) as u32 % orr { 0.92 } else { 0.32 };
                }
            }
            if glyph == 0 {
                // The equals sign between the two copies.
                let e = (rank % 6) as i32;
                let (mx, my) = if f.stacked {
                    (f.bx + f.oc / 2, f.by + f.orr + f.gap / 2)
                } else {
                    (f.bx + f.oc + f.gap / 2, f.by + f.orr / 2)
                };
                col = mx - 1 + e % 3;
                row = my - 1 + (e / 3) * 2;
                glyph = s.gi[b'H' as usize];
                g.warm = 0.62;
            }
            g.x = (col as f32 + 0.5) * CW as f32;
            g.y = (row as f32 + 0.5) * CH as f32;
            g.ch = glyph;
            g.snap = true;
        }
        FAN => {
            // One client asks the cache about everything at once.
            let l = (f.sh * 0.84).min(f.sw * 0.52);
            let (ox, oy) = (f.cx, f.y1 - f.sh * 0.07);
            if u < 0.16 {
                let be = -1.2 + 2.4 * a;
                let r = l * (1.0 + 0.07 * b);
                g.x = ox + sin(be) * r;
                g.y = oy - cos(be) * r;
                g.warm = 0.5;
            } else if u < 0.22 {
                g.x = ox + (a - 0.5) * l * 0.18;
                g.y = oy + (b - 0.5) * l * 0.05 + l * 0.02;
                g.warm = 0.36;
            } else {
                let al = -1.12 + 2.24 * ((rank % 32) as f32 + 0.5) / 32.0;
                let p = fract(a + t * (0.3 + 0.28 * b));
                g.x = ox + sin(al) * l * p;
                g.y = oy - cos(al) * l * p;
                g.warm = 0.22 + 0.62 * p;
                g.jump = p < 0.05;
            }
        }
        TILES => {
            if s.ntiles == 0 {
                return None;
            }
            let e = s.tiles[rank as usize % s.ntiles];
            g.x = ((f.c0 + e.dx as i32) as f32 + 0.5) * CW as f32;
            g.y = ((f.r0 + e.dy as i32) as f32 + 0.5) * CH as f32;
            g.snap = true;
            let dot = s.gi[b'`' as usize];
            let cycle = s.tchars as f32 + 70.0;
            let typed = fract(t * 15.0 / cycle) * cycle;
            let (ch, warm) = match e.kind {
                1 => (e.ch, 0.8),
                2 if (e.idx as f32) < typed => (e.ch, 0.44),
                2 => (dot, 0.05),
                3 => {
                    let c = e.idx as f32;
                    let h = (0.5 + 0.42 * sin(t * 1.9 + c * 0.83) * (0.62 + 0.38 * sin(t * 0.7 + c * 1.7)))
                        * s.bar_h as f32;
                    if e.ch as f32 <= h + 0.5 {
                        (s.dither[2], 0.3 + 0.5 * e.ch as f32 / s.bar_h as f32)
                    } else {
                        (dot, 0.05)
                    }
                }
                4 if typed >= s.tchars as f32 && fract(t * 1.6) < 0.55 => (s.dither[3], 0.9),
                4 => (dot, 0.04),
                5 => (e.ch, 0.14),
                _ => (e.ch, 0.3),
            };
            g.ch = ch;
            g.warm = warm;
        }
        GALAXY => {
            let r0 = (f.sw * 0.5).min(f.sh * 0.92);
            if u < 0.16 {
                let r = r0 * 0.16 * sqrt(b);
                let ph = a * TAU + t * 0.8;
                g.x = f.cx + cos(ph) * r;
                g.y = f.cy + sin(ph) * r * 0.62;
                g.warm = 0.98 - 0.4 * sqrt(b);
            } else {
                let arm = (rank % 3) as f32;
                let rr = 0.12 + 0.88 * b;
                let th = arm * TAU / 3.0 + rr * 4.4 + (a - 0.5) * (1.0 - 0.55 * rr) + t * 0.15 * (1.7 - rr);
                g.x = f.cx + cos(th) * rr * r0;
                g.y = f.cy + sin(th) * rr * r0 * 0.56;
                g.warm = 0.26 + 0.42 * (1.0 - rr);
            }
        }
        _ => return None,
    }
    Some(g)
}

// ---- simulation ----

fn simulate(s: &mut World, dt: f32) {
    let t = s.t;
    let shapes = [shape(s, 0), shape(s, 1)];
    let since = t - s.switched;
    let (w, h) = (s.w as f32, s.h as f32);
    let fs = 1.0 / (CW as f32 * 22.0);
    let flow = if s.still { 0.0 } else { 70.0 };
    let damp_free = exp(-dt * 1.6);
    let damp_bound = exp(-dt * 0.8);
    let cool = exp(-dt / 0.55);
    let pr = (w.min(h) * 0.16).max(60.0).min(220.0);
    let radius = w.min(h) * 0.1;
    let epoch = t / 30.0;
    let avoid = form_box(s, 0);
    let cols = s.cols as i32;
    let rows = s.rows as i32;
    for i in 0..s.n {
        let (mut x, mut y, mut vx, mut vy) = (s.x[i], s.y[i], s.vx[i], s.vy[i]);
        let prev = s.stage[1].id != 0 && since < s.pd[i] * 0.7 && !s.still;
        let slot = prev as usize;
        let rank = s.rank[if prev { s.cur ^ 1 } else { s.cur }][i];
        let tg = if rank == FREE { None } else { target(s, &shapes[slot], i, rank, t) };
        let (mut ax, mut ay) = (0.0, 0.0);
        let mut ch = 0;
        let mut warm = 0.0;
        let mut snap = None;
        match tg {
            Some(g) => {
                ch = g.ch;
                warm = g.warm;
                let (dx, dy) = (g.x - x, g.y - y);
                let d = sqrt(dx * dx + dy * dy);
                if s.still || (g.jump && d > 40.0) {
                    x = g.x;
                    y = g.y;
                    vx = 0.0;
                    vy = 0.0;
                } else {
                    let want = (d * 5.5).min(w * (0.45 + 0.35 * s.ps[i]));
                    let inv = 1.0 / (d + 0.001);
                    ax += (dx * inv * want - vx) * 7.5;
                    ay += (dy * inv * want - vy) * 7.5;
                    if d > 6.0 {
                        // In transit: wander on the flow, more the farther away.
                        let (fx, fy) = curl(x * fs, y * fs, t);
                        let k = flow * 1.6 * (d / 70.0).min(1.0);
                        ax += fx * k;
                        ay += fy * k;
                    }
                }
                if g.snap {
                    snap = Some((g.x, g.y));
                }
            }
            None => {
                let (fx, fy) = curl(x * fs, y * fs, t);
                ax += fx * flow;
                ay += fy * flow;
                if !s.still && s.nlead > 0 && s.pd[i] > 0.05 {
                    // Circle this particle's leader at a radius of its own, so a
                    // flock has a dense core and a thin halo. Every half minute,
                    // at its own moment, it leaves for the next flock.
                    let j = (i + (epoch + s.pd[i]) as usize) % s.nlead;
                    let (dx, dy) = (s.lx[j] - x, s.ly[j] - y);
                    let d = sqrt(dx * dx + dy * dy) + 1.0;
                    let pull = (d - radius * (0.25 + 0.75 * s.pb[i] * s.pb[i])).min(radius * 1.5) * 2.4;
                    let spin = if j % 2 == 0 { 95.0 } else { -95.0 } * (0.5 + s.pa[i]);
                    ax += (dx * pull - dy * spin) / d;
                    ay += (dy * pull + dx * spin) / d;
                }
                // Crowded cells push particles apart.
                let (cx, cy) = ((x / CW as f32) as i32, (y / CH as f32) as i32);
                if cx > 0 && cy > 0 && cx < cols - 1 && cy < rows - 1 {
                    let c = (cy * cols + cx) as usize;
                    let n = |k: usize| (s.cnt[k] as f32).min(6.0);
                    ax -= (n(c + 1) - n(c - 1)) * 14.0;
                    ay -= (n(c + s.cols) - n(c - s.cols)) * 9.0;
                }
                // Flow around the formation on screen instead of through it.
                if avoid.id != 0 && x > avoid.x0 && x < avoid.x1 && y > avoid.y0 && y < avoid.y1 {
                    ax += if x < (avoid.x0 + avoid.x1) * 0.5 { -380.0 } else { 380.0 };
                    ay += if y < (avoid.y0 + avoid.y1) * 0.5 { -220.0 } else { 220.0 };
                }
                ay -= s.scroll_v * 0.5;
            }
        }
        // Text blocks are calm water: push particles out of them.
        let (px, py) = keep_out(s, x, y, if tg.is_some() { 300.0 } else { 900.0 });
        ax += px;
        ay += py;
        if s.m_on {
            let (dx, dy) = (x - s.mx, y - s.my);
            let d2 = dx * dx + dy * dy;
            if d2 < pr * pr {
                let d = sqrt(d2) + 0.5;
                let f = 1.0 - d / pr;
                let k = f * f / d;
                ax += (-dy * 1100.0 + dx * 420.0) * k;
                ay += (dx * 1100.0 + dy * 420.0) * k;
                s.heat[i] = s.heat[i].max(f * 0.95);
            }
        }
        vx += ax * dt;
        vy += ay * dt;
        let damp = if tg.is_some() { damp_bound } else { damp_free };
        vx *= damp;
        vy *= damp;
        x += vx * dt;
        y += vy * dt;
        if let Some((sx, sy)) = snap {
            if abs(sx - x) < 1.5 && abs(sy - y) < 1.5 {
                x = sx;
                y = sy;
                vx *= 0.5;
                vy *= 0.5;
            }
        }
        if tg.is_none() {
            if x < 0.0 {
                x += w;
            } else if x >= w {
                x -= w;
            }
            if y < 0.0 {
                y += h;
            } else if y >= h {
                y -= h;
            }
        }
        let sp = sqrt(vx * vx + vy * vy);
        let base = if tg.is_some() { warm.max((sp / 520.0).min(0.8)) } else { 0.05 + (sp / 700.0).min(0.3) };
        s.heat[i] = (s.heat[i] * cool).max(base);
        s.x[i] = x;
        s.y[i] = y;
        s.vx[i] = vx;
        s.vy[i] = vy;
        s.ch[i] = ch;
    }
}

fn accumulate(s: &mut World, dt: f32) {
    let nc = s.cols * s.rows;
    s.cnt[..nc].fill(0);
    s.cvx[..nc].fill(0.0);
    s.cvy[..nc].fill(0.0);
    s.chot[..nc].fill(0.0);
    s.cch[..nc].fill(0);
    let (wf, hf) = (s.w as f32, s.h as f32);
    for i in 0..s.n {
        let (x, y) = (s.x[i], s.y[i]);
        if !(x >= 0.0 && y >= 0.0 && x < wf && y < hf) {
            continue;
        }
        let c = (y as usize / CH) * s.cols + x as usize / CW;
        s.cnt[c] = s.cnt[c].saturating_add(1);
        s.cvx[c] += s.vx[i];
        s.cvy[c] += s.vy[i];
        s.chot[c] = s.chot[c].max(s.heat[i]);
        if s.ch[i] != 0 {
            s.cch[c] = s.ch[i];
        }
    }
    let fade_ink = exp(-dt / 0.32);
    let fade_heat = exp(-dt / 0.32);
    for c in 0..nc {
        let n = s.cnt[c] as usize;
        s.ink[c] = (s.ink[c] * fade_ink).max(s.inklut[n.min(INK_N - 1)]);
        s.temp[c] = (s.temp[c] * fade_heat).max(s.chot[c]);
        if n > 0 {
            let inv = 1.0 / n as f32;
            let (ax, ay) = (s.cvx[c] * inv, s.cvy[c] * inv);
            s.dir[c] = if ax * ax + ay * ay < 110.0 * 110.0 {
                0
            } else if abs(ax) > 2.2 * abs(ay) {
                1
            } else if abs(ay) > 2.2 * abs(ax) {
                2
            } else if ax * ay < 0.0 {
                3
            } else {
                4
            };
            s.gch[c] = s.cch[c];
        } else if s.ink[c] < 0.04 {
            s.gch[c] = 0;
            s.dir[c] = 0;
        }
    }
}

// ---- rendering ----

#[inline]
fn blit(fb: &mut [u8], w: usize, h: usize, glyph: &[u8; CH], x0: isize, y0: usize, rgb: [u8; 3], a: u8) {
    for (row, &bits) in glyph.iter().enumerate() {
        let y = y0 + row;
        if bits == 0 || y >= h {
            continue;
        }
        for col in 0..CW {
            let x = x0 + col as isize;
            if bits & (1 << col) != 0 && x >= 0 && (x as usize) < w {
                let o = (y * w + x as usize) * 4;
                fb[o] = rgb[0];
                fb[o + 1] = rgb[1];
                fb[o + 2] = rgb[2];
                fb[o + 3] = a;
            }
        }
    }
}

fn calm_mask(s: &mut World) {
    let (cols, rows) = (s.cols, s.rows);
    s.calmc[..cols * rows].fill(0.0);
    let feather = 16.0;
    for k in 0..s.ncalm {
        let r = s.calm[k];
        let cx0 = ((r[0] - feather) / CW as f32).max(0.0) as usize;
        let cx1 = (((r[2] + feather) / CW as f32).max(0.0) as usize + 1).min(cols);
        let cy0 = ((r[1] - feather) / CH as f32).max(0.0) as usize;
        let cy1 = (((r[3] + feather) / CH as f32).max(0.0) as usize + 1).min(rows);
        for cy in cy0..cy1 {
            let py = (cy as f32 + 0.5) * CH as f32;
            let dy = (r[1] - py).max(py - r[3]).max(0.0);
            for cx in cx0..cx1 {
                let px = (cx as f32 + 0.5) * CW as f32;
                let dx = (r[0] - px).max(px - r[2]).max(0.0);
                let v = 1.0 - sqrt(dx * dx + dy * dy) / feather;
                let c = cy * cols + cx;
                if v > s.calmc[c] {
                    s.calmc[c] = v;
                }
            }
        }
    }
}

fn blur_glow(s: &mut World) {
    let (cols, rows) = (s.cols, s.rows);
    for _ in 0..2 {
        for y in 0..rows {
            for x in 0..cols {
                let (l, r) = (x.saturating_sub(1), (x + 1).min(cols - 1));
                for k in 0..3 {
                    let row = y * cols;
                    s.gl2[(row + x) * 3 + k] =
                        (s.gl[(row + l) * 3 + k] + 2.0 * s.gl[(row + x) * 3 + k] + s.gl[(row + r) * 3 + k]) * 0.25;
                }
            }
        }
        for y in 0..rows {
            let (u, d) = (y.saturating_sub(1), (y + 1).min(rows - 1));
            for x in 0..cols {
                for k in 0..3 {
                    s.gl[(y * cols + x) * 3 + k] = (s.gl2[(u * cols + x) * 3 + k]
                        + 2.0 * s.gl2[(y * cols + x) * 3 + k]
                        + s.gl2[(d * cols + x) * 3 + k])
                        * 0.25;
                }
            }
        }
    }
    for c in 0..cols * rows {
        for k in 0..3 {
            s.glow[c * 4 + k] = (BG[k] + s.gl[c * 3 + k] * 1.15).min(255.0) as u8;
        }
        s.glow[c * 4 + 3] = 255;
    }
}

// ---- exports ----

#[no_mangle]
pub extern "C" fn fb() -> *const u8 {
    world().fb.as_ptr()
}

#[no_mangle]
pub extern "C" fn glow() -> *const u8 {
    world().glow.as_ptr()
}

/// Sets the framebuffer size (width × height must fit MAX_PIXELS), the number
/// of particles and whether the screen is small. Safe to call again on resize:
/// the swarm keeps its state and stretches to the new size.
#[no_mangle]
pub extern "C" fn init(w: u32, h: u32, n: u32, mobile: u32) {
    let s = world();
    if !s.ready {
        load_font(s);
        build_palette(s);
        build_oracle(s);
        for (k, v) in s.inklut.iter_mut().enumerate() {
            *v = 1.0 - exp(-0.45 * k as f32);
        }
        for i in 0..MAX_P {
            let k = (i as u32).wrapping_mul(5);
            s.pu[i] = h01(k + 1);
            s.ps[i] = h01(k + 2);
            s.pa[i] = h01(k + 3);
            s.pb[i] = h01(k + 4);
            s.pd[i] = h01(k + 5);
            s.rank[0][i] = FREE;
            s.rank[1][i] = FREE;
        }
        s.ready = true;
    }
    let w = (w as usize).clamp(1, MAX_PIXELS);
    let h = (h as usize).clamp(1, MAX_PIXELS / w);
    let mobile = mobile != 0;
    if s.word_hw == 0.0 || mobile != s.mobile {
        build_word(s, if mobile { 0.16 } else { 0.125 });
    }
    s.mobile = mobile;
    if s.w > 0 {
        let (fx, fy) = (w as f32 / s.w as f32, h as f32 / s.h as f32);
        for i in 0..s.live {
            s.x[i] *= fx;
            s.y[i] *= fy;
        }
        for j in 0..LEADERS {
            s.lx[j] *= fx;
            s.ly[j] *= fy;
        }
    } else {
        for j in 0..LEADERS {
            s.lx[j] = h01(j as u32 + 101) * w as f32;
            s.ly[j] = h01(j as u32 + 202) * h as f32;
        }
    }
    s.w = w;
    s.h = h;
    s.cols = w.div_ceil(CW);
    s.rows = h.div_ceil(CH);
    let nc = s.cols * s.rows;
    s.nlead = if nc > 6000 { 7 } else { 5 };
    s.ink[..nc].fill(0.0);
    s.temp[..nc].fill(0.0);
    s.gch[..nc].fill(0);
    s.dir[..nc].fill(0);
    s.cnt[..nc].fill(0);
    s.tiles_key = u32::MAX;
    count(n);
}

/// Changes how many particles move, keeping the ones that stay.
#[no_mangle]
pub extern "C" fn count(n: u32) -> u32 {
    let s = world();
    let n = (n as usize).min(MAX_P);
    while s.live < n {
        let i = s.live;
        s.x[i] = h01(i as u32 ^ 0xa1b2_c3d4) * s.w as f32;
        s.y[i] = h01(i as u32 ^ 0x5e6f_7081) * s.h as f32;
        s.vx[i] = 0.0;
        s.vy[i] = 0.0;
        s.heat[i] = 0.0;
        s.live += 1;
    }
    s.n = n;
    n as u32
}

/// Moves the swarm to formation `id` (0: none); the current one becomes the
/// previous one, which particles leave over the next second.
#[no_mangle]
pub extern "C" fn morph(id: u32) {
    let s = world();
    if id == s.stage[0].id {
        return;
    }
    s.stage[1] = s.stage[0];
    s.stage[0].id = id;
    s.cur ^= 1;
    let fraction = bound_fraction(id);
    let mut k = 0;
    for i in 0..MAX_P {
        s.rank[s.cur][i] = if s.pu[i] < fraction {
            k += 1;
            k - 1
        } else {
            FREE
        };
    }
    s.switched = s.t;
}

/// The on-screen rectangle of the current (slot 0) or previous (1) formation.
#[no_mangle]
pub extern "C" fn stage(slot: u32, x0: f32, y0: f32, x1: f32, y1: f32) {
    let st = &mut world().stage[(slot as usize).min(1)];
    st.x0 = x0;
    st.y0 = y0;
    st.x1 = x1;
    st.y1 = y1;
}

/// A block of text to keep clear. Kind 0 pushes particles out, 1 pushes
/// them only up or down, 2 only dims what passes under it.
#[no_mangle]
pub extern "C" fn calm(i: u32, x0: f32, y0: f32, x1: f32, y1: f32, kind: u32) {
    let s = world();
    if (i as usize) < MAX_CALM {
        s.calm[i as usize] = [x0, y0, x1, y1, kind as f32];
    }
}

#[no_mangle]
pub extern "C" fn calms(n: u32) {
    world().ncalm = (n as usize).min(MAX_CALM);
}

#[no_mangle]
pub extern "C" fn pointer(x: f32, y: f32, on: u32) {
    let s = world();
    s.mx = x;
    s.my = y;
    s.m_on = on != 0 && !s.still;
}

/// Page scroll speed in framebuffer pixels per second (positive: down).
#[no_mangle]
pub extern "C" fn scroll(v: f32) {
    let s = world();
    s.scroll_v = if s.still { 0.0 } else { v.clamp(-2500.0, 2500.0) };
}

/// A click: everything nearby is thrown outward and heats up.
#[no_mangle]
pub extern "C" fn burst(x: f32, y: f32) {
    let s = world();
    if s.still {
        return;
    }
    let r = (s.w.min(s.h) as f32 * 0.42).max(120.0);
    for i in 0..s.n {
        let (dx, dy) = (s.x[i] - x, s.y[i] - y);
        let d2 = dx * dx + dy * dy;
        if d2 < r * r {
            let d = sqrt(d2) + 1.0;
            let f = 1.0 - d / r;
            let k = f * f * 1300.0 / d;
            s.vx[i] += dx * k;
            s.vy[i] += dy * k;
            s.heat[i] = s.heat[i].max(f + 0.2);
        }
    }
}

/// Reduced motion: particles snap to their places and nothing drifts.
#[no_mangle]
pub extern "C" fn still(on: u32) {
    world().still = on != 0;
}

#[no_mangle]
pub extern "C" fn step(dt: f32) {
    let s = world();
    if s.w == 0 {
        return;
    }
    let dt = dt.clamp(0.0, 1.0 / 30.0);
    s.t += dt;
    for k in 0..2 {
        if s.stage[k].id == TILES {
            let sh = shape(s, k);
            let (gc, gr) = (sh.gc.max(0) as usize, sh.gr.max(0) as usize);
            let key = (gc as u32) << 16 | gr as u32;
            if key != s.tiles_key {
                build_tiles(s, gc, gr);
                s.tiles_key = key;
            }
        }
    }
    move_leaders(s, dt);
    simulate(s, dt);
    accumulate(s, dt);
}

#[no_mangle]
pub extern "C" fn settle(steps: u32) {
    for _ in 0..steps {
        step(1.0 / 60.0);
    }
}

/// Shades every cell into the glyph framebuffer and the glow buffer.
#[no_mangle]
pub extern "C" fn render() {
    let s = world();
    if s.w == 0 {
        return;
    }
    calm_mask(s);
    let (w, h, cols, rows, t) = (s.w, s.h, s.cols, s.rows, s.t);
    s.fb[..w * h * 4].fill(0);
    let dot = s.gi[b'`' as usize] as usize;
    let lines = [0, s.gi[b'H' as usize], s.gi[b'V' as usize], s.gi[b'F' as usize], s.gi[b'B' as usize]];
    let top = (s.nramp - 1) as f32;
    for cy in 0..rows {
        for cx in 0..cols {
            let c = cy * cols + cx;
            let calm = s.calmc[c];
            let ink = s.ink[c];
            let temp = s.temp[c].min(1.0);
            let p = s.pal[(temp * 255.0) as usize];
            let gk = ink * (0.03 + 0.55 * temp * temp) * (1.0 - 0.8 * calm);
            s.gl[c * 3] = p[0] as f32 * gk;
            s.gl[c * 3 + 1] = p[1] as f32 * gk;
            s.gl[c * 3 + 2] = p[2] as f32 * gk;
            let lit = ink * (1.0 - 0.9 * calm);
            let (x0, y0) = ((cx * CW) as isize, cy * CH);
            if lit < 0.035 {
                // Dust: a few dots twinkle in the empty cells.
                if calm < 0.5 {
                    let phase = (t * 0.6 + h01(c as u32 ^ 0x2545_f491) * 9.0) as u32;
                    if h01((c as u32).wrapping_mul(0x9e37_79b1) ^ phase.wrapping_mul(0x85eb_ca77)) > 0.9958 {
                        blit(&mut s.fb, w, h, &s.font[dot], x0, y0, [92, 104, 122], 150);
                    }
                }
                continue;
            }
            let g = if s.gch[c] != 0 {
                s.gch[c]
            } else if s.dir[c] != 0 {
                lines[s.dir[c] as usize]
            } else {
                s.ramp[(lit * top + 0.5) as usize]
            } as usize;
            let a = (clamp01(lit * 1.3) * 255.0) as u8;
            if temp > 0.64 {
                // Hot cells split their colour a little, like a lens.
                let fa = ((temp - 0.64) / 0.36 * a as f32 * 0.55) as u8;
                blit(&mut s.fb, w, h, &s.font[g], x0 - 1, y0, [255, 48, 64], fa);
                blit(&mut s.fb, w, h, &s.font[g], x0 + 1, y0, [64, 140, 255], fa);
            }
            blit(&mut s.fb, w, h, &s.font[g], x0, y0, p, a);
        }
    }
    blur_glow(s);
}
