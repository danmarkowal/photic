//! A small software canvas: everything is drawn on one pixel grid and scaled up once.

pub const W: i32 = 576;
pub const H: i32 = 360;

pub type Color = [u8; 3];
pub const BLACK: Color = [0, 0, 0];
pub const WHITE: Color = [255, 255, 255];
pub const CYAN: Color = [0x32, 0xFC, 0xFE];
pub const YELLOW: Color = [0xFF, 0xFC, 0x43];
pub const PEACH: Color = [0xFF, 0xCE, 0x89];
pub const PINK: Color = [0xFF, 0x76, 0xC6];
/// Quiet lines and secondary text.
pub const DUST: Color = [0x4C, 0x48, 0x5E];
pub const HAZE: Color = [0xA9, 0xA4, 0xBE];
/// The cover's stripe order.
pub const STRIPES: [Color; 4] = [CYAN, YELLOW, PEACH, PINK];

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x as f32 && y >= self.y as f32 && x < (self.x + self.w) as f32 && y < (self.y + self.h) as f32
    }
    pub fn inset(&self, d: i32) -> Rect {
        rect(self.x + d, self.y + d, self.w - 2 * d, self.h - 2 * d)
    }
    pub fn moved(&self, dx: i32, dy: i32) -> Rect {
        rect(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn cx(&self) -> i32 {
        self.x + self.w / 2
    }
    pub fn cy(&self) -> i32 {
        self.y + self.h / 2
    }
}

/// Darkens a colour, for button lips.
pub fn shade(c: Color, k: f32) -> Color {
    c.map(|v| (v as f32 * k) as u8)
}

const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
/// Ordered dithering: whether a pixel is lit at `level` 0..1.
#[inline]
pub fn dither(x: i32, y: i32, level: f32) -> bool {
    (BAYER[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0 < level
}

pub struct Canvas {
    /// RGBA, row by row.
    pub px: Vec<u8>,
    pub clip: Rect,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        Canvas { px: vec![255; (W * H * 4) as usize], clip: rect(0, 0, W, H) }
    }
    pub fn clear(&mut self, c: Color) {
        for p in self.px.chunks_exact_mut(4) {
            p[..3].copy_from_slice(&c);
        }
    }
    pub fn unclip(&mut self) {
        self.clip = rect(0, 0, W, H);
    }
    #[inline]
    pub fn dot(&mut self, x: i32, y: i32, c: Color) {
        let k = self.clip;
        if x >= k.x && y >= k.y && x < k.x + k.w && y < k.y + k.h && (0..W).contains(&x) && (0..H).contains(&y) {
            let i = ((y * W + x) * 4) as usize;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }
    pub fn fill(&mut self, r: Rect, c: Color) {
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                self.dot(x, y, c);
            }
        }
    }
    pub fn shaded(&mut self, r: Rect, c: Color, level: f32) {
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                if dither(x, y, level) {
                    self.dot(x, y, c);
                }
            }
        }
    }
    pub fn frame(&mut self, r: Rect, c: Color) {
        self.fill(rect(r.x, r.y, r.w, 1), c);
        self.fill(rect(r.x, r.y + r.h - 1, r.w, 1), c);
        self.fill(rect(r.x, r.y, 1, r.h), c);
        self.fill(rect(r.x + r.w - 1, r.y, 1, r.h), c);
    }
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color) {
        let n = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0);
        for i in 0..=n as i32 {
            let t = i as f32 / n;
            self.dot((x0 + (x1 - x0) * t).round() as i32, (y0 + (y1 - y0) * t).round() as i32, c);
        }
    }
    pub fn disc(&mut self, cx: i32, cy: i32, r: f32, c: Color) {
        let n = r.ceil() as i32;
        for y in -n..=n {
            for x in -n..=n {
                if ((x * x + y * y) as f32) < r * r + r * 0.8 {
                    self.dot(cx + x, cy + y, c);
                }
            }
        }
    }
    /// A ring coloured by angle (0..1, clockwise from the top).
    pub fn ring(&mut self, cx: i32, cy: i32, r: f32, width: f32, mut color: impl FnMut(f32) -> Option<Color>) {
        let n = r.ceil() as i32 + 1;
        for y in -n..=n {
            for x in -n..=n {
                let d = ((x * x + y * y) as f32).sqrt();
                if d <= r + 0.35 && d > r + 0.35 - width {
                    let a = (x as f32).atan2(-y as f32) / std::f32::consts::TAU;
                    if let Some(c) = color(a.rem_euclid(1.0)) {
                        self.dot(cx + x, cy + y, c);
                    }
                }
            }
        }
    }
    /// The cover's four-pointed star.
    pub fn sparkle(&mut self, x: i32, y: i32, r: i32, c: Color) {
        self.dot(x, y, c);
        for i in 1..=r {
            for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
                self.dot(x + dx * i, y + dy * i, c);
            }
        }
        if r >= 3 {
            for (dx, dy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                self.dot(x + dx, y + dy, c);
            }
        }
        if r >= 6 {
            for i in 1..=r / 3 {
                for (dx, dy) in [(1, i), (-1, i), (1, -i), (-1, -i), (i, 1), (i, -1), (-i, 1), (-i, -1)] {
                    self.dot(x + dx, y + dy, c);
                }
            }
        }
    }
    /// Draws a sprite made of rows of characters; `map` picks the colour of each character.
    pub fn sprite(&mut self, x: i32, y: i32, rows: &[&str], map: impl Fn(char) -> Option<Color>) {
        for (j, row) in rows.iter().enumerate() {
            for (i, ch) in row.chars().enumerate() {
                if let Some(c) = map(ch) {
                    self.dot(x + i as i32, y + j as i32, c);
                }
            }
        }
    }
    /// Stretches a sprite over `r`, keeping `b` pixel borders intact and tiling the rest.
    pub fn nine(&mut self, r: Rect, rows: &[&str], b: i32, map: impl Fn(char) -> Option<Color>) {
        let sw = rows[0].len() as i32;
        let sh = rows.len() as i32;
        let pick = |i: i32, n: i32, s: i32| {
            if i < b {
                i
            } else if i >= n - b {
                s - (n - i)
            } else {
                b + (i - b).rem_euclid(s - 2 * b)
            }
        };
        for y in 0..r.h {
            let row = rows[pick(y, r.h, sh) as usize].as_bytes();
            for x in 0..r.w {
                if let Some(c) = map(row[pick(x, r.w, sw) as usize] as char) {
                    self.dot(r.x + x, r.y + y, c);
                }
            }
        }
    }

    pub fn text(&mut self, x: i32, y: i32, s: &str, c: Color) -> i32 {
        self.glyphs(x, y, s, 5, 7, |_, _| c)
    }
    pub fn small(&mut self, x: i32, y: i32, s: &str, c: Color) -> i32 {
        self.glyphs(x, y, s, 4, 5, |_, _| c)
    }
    /// The 7 pixel face at double size.
    pub fn big(&mut self, mut x: i32, y: i32, s: &str, c: Color) {
        for ch in s.chars() {
            let (rows, w) = glyph(ch, 5);
            for (j, row) in rows.iter().enumerate() {
                for i in 0..w {
                    if row >> (w - 1 - i) & 1 == 1 {
                        self.fill(rect(x + 2 * i, y + 2 * j as i32, 2, 2), c);
                    }
                }
            }
            x += 2 * (w + 1);
        }
    }
    /// Shifts a horizontal band sideways, wrapping round: the cheapest glitch there is.
    pub fn slip(&mut self, r: Rect, dx: i32) {
        let mut row = vec![0u8; (r.w * 4) as usize];
        for y in r.y.max(0)..(r.y + r.h).min(H) {
            let a = ((y * W + r.x) * 4) as usize;
            let line = &mut self.px[a..a + (r.w * 4) as usize];
            row.copy_from_slice(line);
            for x in 0..r.w {
                let from = ((x - dx).rem_euclid(r.w) * 4) as usize;
                let to = (x * 4) as usize;
                line[to..to + 4].copy_from_slice(&row[from..from + 4]);
            }
        }
    }
    pub fn text_mid(&mut self, cx: i32, y: i32, s: &str, c: Color) {
        self.text(cx - text_w(s) / 2, y, s, c);
    }
    pub fn small_mid(&mut self, cx: i32, y: i32, s: &str, c: Color) {
        self.small(cx - small_w(s) / 2, y, s, c);
    }
    fn glyphs(&mut self, mut x: i32, y: i32, s: &str, w: i32, h: usize, c: impl Fn(i32, usize) -> Color) -> i32 {
        for ch in s.chars() {
            let (rows, gw) = glyph(ch, w);
            for (j, row) in rows.iter().take(h).enumerate() {
                for i in 0..gw {
                    if row >> (gw - 1 - i) & 1 == 1 {
                        self.dot(x + i, y + j as i32, c(x + i, j));
                    }
                }
            }
            x += gw + 1;
        }
        x
    }
}

pub fn text_w(s: &str) -> i32 {
    s.chars().map(|c| glyph(c, 5).1 + 1).sum::<i32>() - 1
}
pub fn small_w(s: &str) -> i32 {
    s.chars().map(|c| glyph(c, 4).1 + 1).sum::<i32>() - 1
}
/// Cuts text to fit a width.
pub fn fit(s: &str, w: i32, small: bool) -> &str {
    let mut end = s.len();
    while end > 0 && (if small { small_w(&s[..end]) } else { text_w(&s[..end]) }) > w {
        end -= 1;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
    }
    &s[..end]
}

/// Bitmap rows and width of a glyph. `size` 5 is the 7 pixel tall face, 4 the 5 pixel one.
fn glyph(c: char, size: i32) -> ([u8; 7], i32) {
    let c = c.to_ascii_uppercase();
    if size == 5 {
        let r = match c {
            'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
            'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
            'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
            'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
            'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
            'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
            'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
            'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
            'I' => return ([7, 2, 2, 2, 2, 2, 7], 3),
            'J' => [0x01, 0x01, 0x01, 0x01, 0x11, 0x11, 0x0E],
            'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
            'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
            'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
            'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
            'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
            'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
            'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
            'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
            'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
            'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
            'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
            'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
            'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
            'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
            'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
            'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
            '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
            '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
            '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
            '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
            '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
            '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
            '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
            '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
            '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
            '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
            '.' => return ([0, 0, 0, 0, 0, 0, 1], 1),
            ',' => return ([0, 0, 0, 0, 0, 1, 2], 2),
            ':' => return ([0, 0, 1, 0, 0, 1, 0], 1),
            '!' => return ([3, 3, 3, 3, 0, 0, 3], 2),
            '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
            '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
            '-' => return ([0, 0, 0, 7, 0, 0, 0], 3),
            '/' => return ([1, 1, 2, 2, 4, 4, 0], 3),
            '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
            '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
            '\'' => return ([1, 1, 0, 0, 0, 0, 0], 1),
            '>' => return ([4, 2, 1, 1, 2, 4, 0], 3),
            '<' => return ([1, 2, 4, 4, 2, 1, 0], 3),
            '_' => [0, 0, 0, 0, 0, 0, 0x1F],
            _ => return ([0; 7], 3),
        };
        return (r, 5);
    }
    let r = match c {
        'A' => [6, 9, 15, 9, 9],
        'B' => [14, 9, 14, 9, 14],
        'C' => [7, 8, 8, 8, 7],
        'D' => [14, 9, 9, 9, 14],
        'E' => [15, 8, 14, 8, 15],
        'F' => [15, 8, 14, 8, 8],
        'G' => [7, 8, 11, 9, 7],
        'H' => [9, 9, 15, 9, 9],
        'I' => return ([1, 1, 1, 1, 1, 0, 0], 1),
        'J' => [1, 1, 1, 9, 6],
        'K' => [9, 10, 12, 10, 9],
        'L' => return ([4, 4, 4, 4, 7, 0, 0], 3),
        'M' => return ([17, 27, 21, 17, 17, 0, 0], 5),
        'N' => [9, 13, 11, 9, 9],
        'O' => [6, 9, 9, 9, 6],
        'P' => [14, 9, 14, 8, 8],
        'Q' => [6, 9, 9, 10, 5],
        'R' => [14, 9, 14, 10, 9],
        'S' => [7, 8, 6, 1, 14],
        'T' => return ([7, 2, 2, 2, 2, 0, 0], 3),
        'U' => [9, 9, 9, 9, 6],
        'V' => return ([5, 5, 5, 5, 2, 0, 0], 3),
        'W' => return ([17, 17, 21, 27, 17, 0, 0], 5),
        'X' => [9, 9, 6, 9, 9],
        'Y' => return ([5, 5, 2, 2, 2, 0, 0], 3),
        'Z' => [15, 1, 6, 8, 15],
        '0' => [6, 9, 9, 9, 6],
        '1' => return ([2, 6, 2, 2, 7, 0, 0], 3),
        '2' => [14, 1, 6, 8, 15],
        '3' => [14, 1, 6, 1, 14],
        '4' => [9, 9, 15, 1, 1],
        '5' => [15, 8, 14, 1, 14],
        '6' => [6, 8, 14, 9, 6],
        '7' => [15, 1, 2, 4, 4],
        '8' => [6, 9, 6, 9, 6],
        '9' => [6, 9, 7, 1, 6],
        '.' => return ([0, 0, 0, 0, 1, 0, 0], 1),
        ',' => return ([0, 0, 0, 1, 2, 0, 0], 2),
        ':' => return ([0, 1, 0, 1, 0, 0, 0], 1),
        '!' => return ([1, 1, 1, 0, 1, 0, 0], 1),
        '?' => return ([7, 1, 2, 0, 2, 0, 0], 3),
        '+' => return ([0, 2, 7, 2, 0, 0, 0], 3),
        '-' => return ([0, 0, 3, 0, 0, 0, 0], 2),
        '/' => return ([1, 1, 2, 4, 4, 0, 0], 3),
        '%' => [9, 1, 6, 8, 9],
        '#' => return ([10, 31, 10, 31, 10, 0, 0], 5),
        '\'' => return ([1, 1, 0, 0, 0, 0, 0], 1),
        '>' => return ([4, 2, 1, 2, 4, 0, 0], 3),
        '<' => return ([1, 2, 4, 2, 1, 0, 0], 3),
        '_' => [0, 0, 0, 0, 15],
        _ => return ([0; 7], 2),
    };
    ([r[0], r[1], r[2], r[3], r[4], 0, 0], 4)
}

// Nine-slice sprites. '#' outline, 'o' face, '+' highlight, 'l' lip.
pub const FACE: &[&str] = &[
    ".#####.",
    "#+++++#",
    "#+oooo#",
    "#+oooo#",
    "#+oooo#",
    "#ooooo#",
    ".#####.",
];
pub const LIP: &[&str] = &[
    ".#####.",
    "#lllll#",
    "#lllll#",
    "#lllll#",
    "#lllll#",
    "#lllll#",
    ".#####.",
];
pub const PANEL: &[&str] = &[
    "..#####..",
    ".#ooooo#.",
    "#ooooooo#",
    "#ooooooo#",
    "#ooooooo#",
    "#ooooooo#",
    "#ooooooo#",
    ".#ooooo#.",
    "..#####..",
];
/// Recessed field for values and lists.
pub const WELL: &[&str] = &[
    "#####",
    "#ooo#",
    "#ooo#",
    "#ooo#",
    "#####",
];

pub mod icons {
    pub const UNDO: &[&str] = &["..#....", ".##....", "######.", ".##...#", "..#...#", "......#", "..####."];
    pub const REDO: &[&str] = &["....#..", "....##.", ".######", "#...##.", "#...#..", "#......", ".####.."];
    pub const SAVE: &[&str] = &["#######", "#.###.#", "#.###.#", "#.....#", "#.###.#", "#.###.#", "#######"];
    pub const EAR: &[&str] = &["..####.", ".#....#", ".#.##.#", "...#..#", "...#.#.", "..##...", "..#...."];
    pub const EYE: &[&str] = &["..#####..", ".#.....#.", "#..###..#", "#..###..#", "#..###..#", ".#.....#.", "..#####.."];
    pub const MIDI: &[&str] = &["#############", "#..###.###..#", "#..###.###..#", "#..###.###..#", "#...#...#...#", "#...#...#...#", "#############"];
    pub const CLOSE: &[&str] = &["##...##", ".##.##.", "..###..", "...#...", "..###..", ".##.##.", "##...##"];
    pub const MOVE: &[&str] = &["....#....", "...###...", "....#....", ".#..#..#.", "#########", ".#..#..#.", "....#....", "...###...", "....#...."];
    pub const TRASH: &[&str] = &["..###..", "#######", ".#...#.", ".#.#.#.", ".#.#.#.", ".#.#.#.", ".#####."];
    pub const PLUS: &[&str] = &["..#..", "..#..", "#####", "..#..", "..#.."];
    pub const WARN: &[&str] = &[
        "......#......",
        ".....###.....",
        ".....###.....",
        "....##.##....",
        "....##.##....",
        "...###.###...",
        "...###.###...",
        "..####.####..",
        "..####.####..",
        ".#####.#####.",
        ".###########.",
        "######.######",
        "#############",
    ];
}
/// Heavy display letters for the wordmark, 14 pixels tall.
pub const WORDMARK: [&[&str]; 6] = [
    &["#########.", "##########", "####..####", "####..####", "####..####", "####..####", "####..####", "##########", "#########.", "####......", "####......", "####......", "####......", "####......"],
    &["####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "##########", "##########", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####"],
    &[".########.", "##########", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "####..####", "##########", ".########."],
    &["##########", "##########", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####...", "...####..."],
    &["####", "####", "####", "####", "####", "####", "####", "####", "####", "####", "####", "####", "####", "####"],
    &[".########.", "##########", "####..####", "####..####", "####......", "####......", "####......", "####......", "####......", "####......", "####..####", "####..####", "##########", ".########."],
];

/// Diagonal stripes, as on the cover's highlights.
pub fn stripe(x: i32, y: i32, band: i32) -> Color {
    STRIPES[((x + y).div_euclid(band)).rem_euclid(4) as usize]
}
/// The stripe at a 0..1 position.
pub fn band(t: f32) -> Color {
    STRIPES[((t * 4.0) as usize).min(3)]
}
