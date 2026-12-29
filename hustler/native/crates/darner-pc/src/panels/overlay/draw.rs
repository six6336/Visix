//! What the panels are drawn with: boxes, and Windows' own letters with a shadow under them, at the sizes and in the colours of Darner's panels
//! (its `overlay/dfont.rs`).
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::*;

use super::super::page::Colour;
use super::super::paint::Canvas;

/// The colours of every box: Visix Hustler's turquoise with burgundy on it, or one of the dark themes chosen by `panel_color`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    pub(super) bg: Colour,
    pub(super) border: Colour,
    pub(super) divider: Colour,
    pub(super) graph_bg: Colour,
    pub(super) over_bg: Colour,
    /// The bar on top runs from one to the other.
    pub(super) pink: Colour,
    pub(super) cyan: Colour,
    /// On; changed; too much.
    pub(super) mint: Colour,
    pub(super) amber: Colour,
    pub(super) coral: Colour,
    pub(super) cpu_graph: Colour,
    /// A value, the name beside it, and what matters less.
    pub(super) text: Colour,
    pub(super) label: Colour,
    pub(super) muted: Colour,
    pub(super) shadow: Colour,
    pub(super) bar_text: Colour,
    pub(super) light: bool,
}

impl Palette {
    /// Visix's light turquoise palette.
    pub(super) const VISIX: Palette = Palette {
        bg: [64, 200, 196],
        border: [112, 10, 44],
        divider: [36, 146, 146],
        graph_bg: [112, 230, 224],
        over_bg: [226, 158, 166],
        pink: [128, 0, 42],
        cyan: [104, 0, 52],
        mint: [0, 74, 38],
        amber: [104, 44, 0],
        coral: [160, 0, 20],
        cpu_graph: [24, 60, 120],
        text: [72, 4, 28],
        label: [92, 8, 38],
        muted: [104, 44, 66],
        shadow: [150, 240, 234],
        bar_text: [64, 200, 196],
        light: true,
    };

    /// Palette for a `panel_color` choice (`"visix"` is light turquoise; all others are dark themes).
    pub(super) fn for_colour(name: &str, corners: &[Colour; 4]) -> Palette {
        if name == "visix" {
            return Self::VISIX;
        }
        let (bg, border, graph_bg) = if name == "black" {
            ([14, 15, 20], [44, 48, 62], [22, 24, 32])
        } else {
            let bg = corners[2];
            let border = corners[1];
            let graph_bg = bg.map(|c| (u32::from(c) * 70 / 100) as u8);
            (bg, border, graph_bg)
        };
        let divider = mix(bg, border, 0.55);
        Palette {
            bg,
            border,
            divider,
            graph_bg,
            over_bg: [88, 28, 38],
            pink: [255, 86, 140],
            cyan: [72, 220, 230],
            mint: [86, 224, 146],
            amber: [255, 196, 76],
            coral: [255, 96, 108],
            cpu_graph: [96, 168, 255],
            text: [236, 240, 248],
            label: [176, 184, 200],
            muted: [130, 138, 156],
            shadow: [0, 0, 0],
            bar_text: [14, 15, 20],
            light: false,
        }
    }

    /// Bar segment colour tuned for contrast against this palette's ground.
    pub(super) const fn bar(&self, rgb: Colour) -> Colour {
        if self.light { deep(rgb) } else { rgb }
    }
}

/// A colour of a part, dark enough to be read on the turquoise ground.
pub(super) const fn deep([r, g, b]: Colour) -> Colour {
    [(r as u32 * 42 / 100) as u8, (g as u32 * 42 / 100) as u8, (b as u32 * 42 / 100) as u8]
}

/// The scale of a box in percent for a picture so many lines high.
pub(super) fn scale_for(height: u32) -> u32 {
    (height * 117 / 1080).clamp(95, 275)
}

/// `base` texels (at 100 %) at `pct` percent.
pub(super) const fn s(base: u32, pct: u32) -> u32 {
    (base * pct + 50) / 100
}

/// The smallest text that can still be read, and the scale below which the room for a text does not shrink any more.
const SMALLEST: u32 = 8;
const LEAST_LAYOUT: u32 = 73;

pub(super) fn text_px(base: u32, pct: u32) -> u32 {
    s(base, pct).max(SMALLEST)
}

pub(super) fn layout_scale(pct: u32) -> u32 {
    pct.max(LEAST_LAYOUT)
}

/// How thick a line is, and how far a text's shadow lies from it.
pub(super) fn border(pct: u32) -> u32 {
    if pct < 200 { 1 } else { pct / 100 }
}

pub(super) fn shadow(pct: u32) -> i32 {
    if pct < 220 { 1 } else { (pct / 110) as i32 }
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    [0, 1, 2].map(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8)
}

fn texel([r, g, b]: Colour) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// How a text looks: its height in texels, and whether it is bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Face(pub(super) u32, pub(super) bool);

/// A box that is drawn.
pub(super) struct Sheet {
    canvas: Canvas,
    pub(super) size: [u32; 2],
    palette: Palette,
    fonts: Vec<(Face, HFONT)>,
}

impl Sheet {
    pub(super) fn new(size: [u32; 2], palette: Palette) -> Result<Sheet, String> {
        Ok(Sheet { canvas: Canvas::new(size.map(|n| n.max(1) as usize))?, size, palette, fonts: Vec::new() })
    }

    /// From one corner to before the other, as far as it lies in the box.
    pub(super) fn fill(&mut self, [x0, y0]: [u32; 2], [x1, y1]: [u32; 2], colour: Colour) {
        let [w, h] = self.size;
        let (x0, x1, y0, y1) = (x0.min(w) as usize, x1.min(w) as usize, y0.min(h) as usize, y1.min(h) as usize);
        if x0 < x1 && y0 < y1 {
            self.canvas.texels().chunks_exact_mut(w as usize).take(y1).skip(y0).for_each(|row| row[x0..x1].fill(texel(colour)));
        }
    }

    /// The box's ground, a line around it, and the coloured bar along its top.
    pub(super) fn ground(&mut self, line: u32, bar: u32) {
        let [w, h] = self.size;
        let p = self.palette;
        self.fill([0, 0], [w, h], p.border);
        self.fill([line, line], [w.saturating_sub(line), h.saturating_sub(line)], p.bg);
        let across: Vec<u32> = (0..w).map(|x| texel(mix(p.pink, p.cyan, x as f32 / w.saturating_sub(1).max(1) as f32))).collect();
        self.canvas.texels().chunks_exact_mut(w as usize).take(bar as usize).for_each(|row| row.copy_from_slice(&across));
    }

    /// Visix's logo, `side` texels wide and high, with its upper left corner there.
    pub(super) fn logo(&mut self, [x0, y0]: [u32; 2], side: u32) {
        let [w, h] = self.size;
        let logo = crate::panels::logo::at(side);
        for (i, of) in logo.chunks_exact(4).enumerate() {
            let (x, y) = (x0 + i as u32 % side, y0 + i as u32 / side);
            if x < w && y < h {
                let t = &mut self.canvas.texels()[(y * w + x) as usize];
                let under = [(*t >> 16) as u8, (*t >> 8) as u8, *t as u8];
                *t = texel(mix(under, [of[2], of[1], of[0]], f32::from(of[3]) / 255.0));
            }
        }
    }

    /// Runs `with` while the letters of `face` are chosen.
    fn chosen<R>(&mut self, face: Face, with: impl FnOnce(HDC) -> R) -> R {
        let font = match self.fonts.iter().find(|f| f.0 == face) {
            Some(f) => f.1,
            None => {
                let name: Vec<u16> = wide("Consolas\0");
                let weight = if face.1 { FW_BOLD } else { FW_NORMAL } as i32;
                // (A PC without them gives others whose letters are all as wide as each other.)
                let family = u32::from(FIXED_PITCH | FF_MODERN);
                // SAFETY: a plain creation; the name ends with a nought.
                let font = unsafe { CreateFontW(-(face.0 as i32), 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, family, name.as_ptr()) };
                self.fonts.push((face, font));
                font
            }
        };
        let dc = self.canvas.dc();
        // SAFETY: the canvas's own; the letters live as long as the sheet, and are not chosen any more after this.
        unsafe {
            let before = SelectObject(dc, font);
            let done = with(dc);
            SelectObject(dc, before);
            done
        }
    }

    pub(super) fn width(&mut self, text: &str, face: Face) -> i32 {
        let text = wide(text);
        self.chosen(face, |dc| width(dc, &text))
    }

    /// As much of a text from its beginning as fits.
    pub(super) fn fitted<'a>(&mut self, text: &'a str, face: Face, room: i32) -> &'a str {
        let units = wide(text);
        let (mut fits, mut size) = (0, SIZE::default());
        // SAFETY: the text is as long as is said; there is room for the answers.
        self.chosen(face, |dc| unsafe { GetTextExtentExPointW(dc, units.as_ptr(), units.len() as i32, room.max(0), &mut fits, null_mut(), &mut size) });
        let mut left = fits.max(0) as usize;
        let end = text.char_indices().find(|(_, c)| {
            let fits = c.len_utf16() <= left;
            left = left.saturating_sub(c.len_utf16());
            !fits
        });
        &text[..end.map_or(text.len(), |(at, _)| at)]
    }

    /// A text with its upper left corner there, or (`from_right`) its upper right one, over a shadow so far away (0: none).
    pub(super) fn text(&mut self, [x, y]: [i32; 2], text: &str, face: Face, colour: Colour, shadow: i32, from_right: bool) {
        let text = wide(text);
        let shadow_colour = self.palette.shadow;
        self.chosen(face, |dc| {
            let x = if from_right { x - width(dc, &text) } else { x };
            let put = |by: i32, [r, g, b]: Colour| {
                // SAFETY: the canvas's own; the text is as long as is said, and Windows draws nothing outside of the canvas.
                unsafe {
                    SetTextColor(dc, u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16);
                    TextOutW(dc, x + by, y + by, text.as_ptr(), text.len() as i32);
                }
            };
            if shadow > 0 {
                put(shadow, shadow_colour);
            }
            put(0, colour);
        });
    }

    /// The box as [`super::Pane`] has it: all of it covers, but for its ground, which does so much (0 to 1).
    pub(super) fn texels(&mut self, ground: f32) -> Vec<u32> {
        let covers = (ground.clamp(0.0, 1.0) * 255.0).round() as u32;
        let part = |shift: u32, c: u8| (u32::from(c) * covers + 127) / 255 << shift;
        let [r, g, b] = self.palette.bg;
        let (plain, laid) = (texel(self.palette.bg), covers << 24 | part(16, r) | part(8, g) | part(0, b));
        self.canvas.texels().iter().map(|&t| if t & 0xff_ffff == plain { laid } else { t | 0xff00_0000 }).collect()
    }
}

/// How wide a text is in the letters chosen now.
pub(super) fn width(dc: HDC, text: &[u16]) -> i32 {
    let mut size = SIZE::default();
    // SAFETY: the text is as long as is said, and there is room for the answer.
    unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size) };
    size.cx
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: made here, once each, and not chosen any more.
        self.fonts.iter().for_each(|&(_, font)| _ = unsafe { DeleteObject(font) });
    }
}
