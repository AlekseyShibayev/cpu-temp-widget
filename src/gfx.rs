// SPDX-License-Identifier: MIT
//! Software rasterizer and font handling for the X11 overlay.

use crate::core;
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Color { r, g, b, a }
    }
    pub fn from_hex(value: &str) -> Self {
        let (r, g, b) = core::hex_to_rgb(&core::parse_hex_color(value, "#ffffff"));
        Color::rgb(r, g, b)
    }
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    clip: Option<(i32, i32, i32, i32)>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![0; (width as usize) * (height as usize) * 4],
            clip: None,
        }
    }

    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        Canvas {
            width,
            height,
            pixels,
            clip: None,
        }
    }

    pub fn set_clip(&mut self, clip: Option<(i32, i32, i32, i32)>) {
        self.clip = clip;
    }

    fn clipped_bounds(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> (i32, i32, i32, i32) {
        let mut x0 = x0.max(0);
        let mut y0 = y0.max(0);
        let mut x1 = x1.min(self.width as i32);
        let mut y1 = y1.min(self.height as i32);
        if let Some((cx, cy, cw, ch)) = self.clip {
            let cx1 = cx.saturating_add(cw);
            let cy1 = cy.saturating_add(ch);
            x0 = x0.max(cx);
            y0 = y0.max(cy);
            x1 = x1.min(cx1);
            y1 = y1.min(cy1);
        }
        (x0, y0, x1, y1)
    }

    pub fn fill(&mut self, color: Color) {
        let (x0, y0, x1, y1) = self.clipped_bounds(0, 0, self.width as i32, self.height as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row_len = (x1 - x0) as usize;
        let stride = self.width as usize;
        for y in y0..y1 {
            let start = (y as usize * stride + x0 as usize) * 4;
            for px in self.pixels[start..start + row_len * 4].chunks_exact_mut(4) {
                px[0] = color.r;
                px[1] = color.g;
                px[2] = color.b;
                px[3] = color.a;
            }
        }
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if let Some((cx, cy, cw, ch)) = self.clip {
            if x < cx || y < cy || x >= cx.saturating_add(cw) || y >= cy.saturating_add(ch) {
                return;
            }
        }
        let src_a = (color.a as f32 / 255.0) * coverage.clamp(0.0, 1.0);
        if src_a <= 0.0 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        let dst = &mut self.pixels[idx..idx + 4];
        let dst_a = dst[3] as f32 / 255.0;
        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a <= 0.0 {
            dst[0] = 0;
            dst[1] = 0;
            dst[2] = 0;
            dst[3] = 0;
            return;
        }
        let blend = |s: u8, d: u8| {
            ((s as f32 * src_a + d as f32 * dst_a * (1.0 - src_a)) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        dst[0] = blend(color.r, dst[0]);
        dst[1] = blend(color.g, dst[1]);
        dst[2] = blend(color.b, dst[2]);
        dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    fn rounded_coverage(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let half_w = w / 2.0;
        let half_h = h / 2.0;
        let cx = x + half_w;
        let cy = y + half_h;
        let qx = (px - cx).abs() - (half_w - r);
        let qy = (py - cy).abs() - (half_h - r);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let inside = qx.max(qy).min(0.0);
        let dist = outside + inside - r;
        (0.5 - dist).clamp(0.0, 1.0)
    }

    pub fn rounded_rect(&mut self, x: i32, y: i32, w: i32, h: i32, radius: f32, color: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.clipped_bounds(x - 1, y - 1, x + w + 1, y + h + 1);
        for py in y0..y1 {
            for px in x0..x1 {
                let cov = Self::rounded_coverage(
                    px as f32 + 0.5,
                    py as f32 + 0.5,
                    x as f32,
                    y as f32,
                    w as f32,
                    h as f32,
                    radius,
                );
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    pub fn rounded_rect_ring(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: f32,
        thickness: f32,
        color: Color,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        let (x0, y0, x1, y1) = self.clipped_bounds(x - 1, y - 1, x + w + 1, y + h + 1);
        for py in y0..y1 {
            for px in x0..x1 {
                let px_c = px as f32 + 0.5;
                let py_c = py as f32 + 0.5;
                let outer = Self::rounded_coverage(
                    px_c,
                    py_c,
                    x as f32,
                    y as f32,
                    w as f32,
                    h as f32,
                    radius,
                );
                let inner = Self::rounded_coverage(
                    px_c,
                    py_c,
                    x as f32 + thickness,
                    y as f32 + thickness,
                    w as f32 - 2.0 * thickness,
                    h as f32 - 2.0 * thickness,
                    (radius - thickness).max(0.0),
                );
                let cov = (outer - inner).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color) {
        let (x0, y0, x1, y1) = self.clipped_bounds(
            (cx - radius - 1.0).floor() as i32,
            (cy - radius - 1.0).floor() as i32,
            (cx + radius + 1.0).ceil() as i32,
            (cy + radius + 1.0).ceil() as i32,
        );
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dy = py as f32 + 0.5 - cy;
                let dist = (dx * dx + dy * dy).sqrt() - radius;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    pub fn circle_ring(&mut self, cx: f32, cy: f32, radius: f32, thickness: f32, color: Color) {
        let (x0, y0, x1, y1) = self.clipped_bounds(
            (cx - radius - 1.0).floor() as i32,
            (cy - radius - 1.0).floor() as i32,
            (cx + radius + 1.0).ceil() as i32,
            (cy + radius + 1.0).ceil() as i32,
        );
        for py in y0..y1 {
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                let dy = py as f32 + 0.5 - cy;
                let outer = (0.5 - ((dx * dx + dy * dy).sqrt() - radius)).clamp(0.0, 1.0);
                let inner = (0.5 - ((dx * dx + dy * dy).sqrt() - (radius - thickness)))
                    .clamp(0.0, 1.0);
                let cov = (outer - inner).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(px, py, color, cov);
                }
            }
        }
    }

    pub fn to_x11_bytes(&self, premultiplied_argb: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len());
        for px in self.pixels.chunks_exact(4) {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            if premultiplied_argb {
                let pm = |c: u8| ((c as u16 * a as u16 + 127) / 255) as u8;
                out.extend_from_slice(&[pm(b), pm(g), pm(r), a]);
            } else {
                out.extend_from_slice(&[b, g, r, 0]);
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug)]
pub enum FontKind {
    Regular,
    Bold,
    MonoBold,
}

#[derive(Clone, Copy, Debug)]
pub struct TextSize {
    pub width: f32,
    pub height: f32,
}

pub struct Fonts {
    regular: FontVec,
    bold: FontVec,
    mono_bold: FontVec,
}

fn find_font_file(names: &[&str]) -> Option<std::path::PathBuf> {
    let roots = ["/usr/share/fonts", "/usr/local/share/fonts"];
    let mut dirs: Vec<std::path::PathBuf> = roots.iter().map(std::path::PathBuf::from).collect();
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(std::path::Path::new(&home).join(".local/share/fonts"));
        dirs.push(std::path::Path::new(&home).join(".fonts"));
    }
    let mut found: Vec<std::path::PathBuf> = Vec::new();
    while let Some(dir) = dirs.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if names.iter().any(|wanted| wanted.eq_ignore_ascii_case(name)) {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found.into_iter().next()
}

fn load_named_font(names: &[&str]) -> Option<FontVec> {
    let path = find_font_file(names)?;
    let data = std::fs::read(path).ok()?;
    FontVec::try_from_vec(data).ok()
}

fn load_from_file(paths: &[&str]) -> Option<FontVec> {
    for path in paths {
        if let Ok(data) = std::fs::read(path) {
            if let Ok(font) = FontVec::try_from_vec(data) {
                return Some(font);
            }
        }
    }
    None
}

impl Fonts {
    pub fn load() -> Option<Arc<Fonts>> {
        let regular = load_from_file(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ])
        .or_else(|| load_named_font(&[
            "DejaVuSans.ttf", "NotoSans-Regular.ttf", "LiberationSans-Regular.ttf",
            "Ubuntu-R.ttf", "FreeSans.ttf", "DejaVuSans-Bold.ttf",
        ]))
        .or_else(|| load_named_font(&["DejaVuSans.ttf", "NotoSans-Regular.ttf"]))?;
        let bold = load_from_file(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ])
        .or_else(|| load_named_font(&[
            "DejaVuSans-Bold.ttf", "NotoSans-Bold.ttf", "LiberationSans-Bold.ttf",
            "Ubuntu-B.ttf", "FreeSansBold.ttf",
        ]))
        .or_else(|| load_from_file(&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]))
        .or_else(|| load_named_font(&["DejaVuSans.ttf"]))?;
        let mono_bold = load_from_file(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        ])
        .or_else(|| load_named_font(&[
            "DejaVuSansMono-Bold.ttf", "NotoSansMono-Bold.ttf", "LiberationMono-Bold.ttf",
            "UbuntuMono-B.ttf", "FreeMonoBold.ttf",
        ]))
        .or_else(|| load_from_file(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]))
        .or_else(|| load_named_font(&["DejaVuSans-Bold.ttf", "DejaVuSansMono.ttf"]))?;
        Some(Arc::new(Fonts { regular, bold, mono_bold }))
    }

    fn font(&self, kind: FontKind) -> &FontVec {
        match kind {
            FontKind::Regular => &self.regular,
            FontKind::Bold => &self.bold,
            FontKind::MonoBold => &self.mono_bold,
        }
    }

    pub fn measure(&self, kind: FontKind, text: &str, px: f32) -> TextSize {
        let font = self.font(kind);
        let scaled = font.as_scaled(PxScale::from(px));
        let mut width = 0.0f32;
        for ch in text.chars() {
            width += scaled.h_advance(font.glyph_id(ch));
        }
        let ascent = scaled.ascent();
        let descent = scaled.descent();
        TextSize {
            width,
            height: ascent - descent,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &self,
        canvas: &mut Canvas,
        kind: FontKind,
        text: &str,
        x: i32,
        top: i32,
        px: f32,
        color: Color,
    ) {
        let font = self.font(kind);
        let scale = PxScale::from(px);
        let scaled = font.as_scaled(scale);
        if let Some((cx, cy, cw, ch)) = canvas.clip {
            let mut width = 0.0f32;
            for ch_ in text.chars() {
                width += scaled.h_advance(font.glyph_id(ch_));
            }
            let height = scaled.ascent() - scaled.descent();
            if x + width.ceil() as i32 <= cx
                || x >= cx.saturating_add(cw)
                || top + height.ceil() as i32 <= cy
                || top >= cy.saturating_add(ch)
            {
                return;
            }
        }
        let ascent = scaled.ascent();
        let baseline = top as f32 + ascent;
        let mut pen_x = x as f32;
        for ch in text.chars() {
            if ch == '\n' {
                continue;
            }
            let glyph_id = font.glyph_id(ch);
            let advance = scaled.h_advance(glyph_id);
            let glyph = glyph_id.with_scale(px);
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let gx0 = pen_x + bounds.min.x;
                let gy0 = baseline + bounds.min.y;
                outlined.draw(|gx, gy, coverage| {
                    if coverage > 0.0 {
                        canvas.blend(
                            gx0.round() as i32 + gx as i32,
                            gy0.round() as i32 + gy as i32,
                            color,
                            coverage,
                        );
                    }
                });
            }
            pen_x += advance;
        }
    }

    pub fn draw_text_centered_v(
        &self,
        canvas: &mut Canvas,
        kind: FontKind,
        text: &str,
        x: i32,
        box_y: i32,
        box_h: i32,
        px: f32,
        color: Color,
    ) {
        let size = self.measure(kind, text, px);
        let top = box_y + ((box_h as f32 - size.height) / 2.0).round() as i32;
        self.draw_text(canvas, kind, text, x, top, px, color);
    }

    pub fn draw_text_clipped(
        &self,
        canvas: &mut Canvas,
        kind: FontKind,
        text: &str,
        x: i32,
        top: i32,
        max_width: i32,
        px: f32,
        color: Color,
    ) {
        if self.measure(kind, text, px).width <= max_width as f32 {
            self.draw_text(canvas, kind, text, x, top, px, color);
            return;
        }
        let mut truncated = String::new();
        let ellipsis = "…";
        let ell_w = self.measure(kind, ellipsis, px).width;
        let mut width = 0.0;
        for ch in text.chars() {
            let ch_w = self.measure(kind, &ch.to_string(), px).width;
            if width + ch_w + ell_w > max_width as f32 {
                break;
            }
            truncated.push(ch);
            width += ch_w;
        }
        truncated.push_str(ellipsis);
        self.draw_text(canvas, kind, &truncated, x, top, px, color);
    }
}

