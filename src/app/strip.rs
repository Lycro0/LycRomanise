//! The see-through karaoke strip on the desktop: a port of the C# KaraokeView and OverlayWindow.
//!
//! Text is turned into glyph outlines once per line and size, and their tessellations are cached, so a frame
//! only fills cached shapes: the outline is a real round-joined pen, the sweep has the same soft edge, and the
//! words lift and glow the way the WPF version draws them.
use super::gfx::{self, Gfx, Surface, color, rect, with_alpha};
use super::{Row, app};
use crate::core::models::{LineAlign, LyricLine, LyricWord, Timing};
use crate::core::settings::{AppSettings, StripAlign, StripStyle};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

type C = D2D1_COLOR_F;

// ------------------------------------------------------------------ style (KaraokeStyle)
#[derive(Clone, PartialEq)]
struct Style {
    layout: StripStyle,
    lift: f32,
    word_glow: bool,
    unsung: C, sung: C, next: C, outline: C, sub: C,
    family: String,
    bold: bool,
    size: f32,
    outline_w: f32,
    show_next: bool, show_trans: bool, show_backing: bool, smooth: bool,
    align: StripAlign,
}

fn ok(v: f64, d: f64) -> f64 { if v.is_finite() { v } else { d } }

fn style_for(s: &AppSettings) -> Style {
    Style {
        layout: s.strip_style,
        lift: ok(s.word_lift, 0.0).clamp(0.0, 20.0) as f32,
        word_glow: s.word_glow,
        unsung: color(&s.unsung_color), sung: color(&s.sung_color), next: color(&s.next_line_color),
        outline: color(&s.outline_color), sub: color(&s.sub_color),
        family: if s.font_family.trim().is_empty() { "Segoe UI".into() } else { s.font_family.clone() },
        bold: s.bold,
        size: ok(s.font_size, 34.0).clamp(12.0, 120.0) as f32,
        outline_w: ok(s.outline_width, 3.0).clamp(0.0, 10.0) as f32,
        show_next: s.show_next_line && s.strip_style != StripStyle::Minimal,
        show_trans: s.show_translation,
        show_backing: s.show_backing_vocals,
        smooth: s.smooth_sweep,
        align: s.align,
    }
}

fn line_h(size: f32) -> f32 { size * 1.32 }

impl Style {
    fn main(&self) -> f32 { self.size }
    fn sub_size(&self) -> f32 { self.size * 0.58 }
    fn trans(&self) -> f32 { self.size * 0.5 }
    fn next_size(&self) -> f32 { self.size * if self.layout == StripStyle::Classic { 0.76 } else { 0.6 } }
    fn backing(&self) -> f32 { self.size * 0.5 }

    fn desired_height(&self) -> f32 {
        if self.layout == StripStyle::Classic {
            let mut c = 18.0 + line_h(self.main()) * 2.0 + line_h(self.next_size()) * 1.2;
            if self.show_backing { c += line_h(self.backing()) * 0.6; }
            if self.show_trans { c += line_h(self.trans()); }
            return (c + line_h(self.sub_size())).ceil();
        }
        if self.layout == StripStyle::Minimal {
            return (24.0 + line_h(self.main()) * 2.0 + line_h(self.sub_size()) * 2.0 + if self.show_trans { line_h(self.trans()) } else { 0.0 }).ceil();
        }
        let mut h = 18.0 + line_h(self.main()) * 2.0 + line_h(self.sub_size()) * 2.0;
        if self.show_backing { h += line_h(self.backing()); }
        if self.show_trans { h += line_h(self.trans()); }
        if self.show_next { h += line_h(self.next_size()) + 6.0; }
        (h + 14.0).ceil()
    }
}

fn fade(c: C, opacity: f32) -> C { with_alpha(c, opacity.clamp(0.0, 1.0)) }

// ------------------------------------------------------------------ layout (RowLayout)
/// One row of a line, drawn once into bitmaps: the outlined unsung text, the sung fill, and its glow.
struct RowLayout {
    base: Option<ID2D1Bitmap1>,
    sung: Option<ID2D1Bitmap1>,
    glow: Option<ID2D1Bitmap1>,
    pad: f32,
    width: f32,
    height: f32,
    words: Vec<(f32, f32, i64, i64)>,
}

/// A word's slice of the row: cut halfway across the gaps, so no glyph is clipped.
fn word_band(row: &RowLayout, i: usize, size: f32) -> (f32, f32) {
    let (x0, x1, _, _) = row.words[i];
    let left = if i == 0 { -size } else { (row.words[i - 1].1 + x0) / 2.0 };
    let right = if i == row.words.len() - 1 { row.width + size } else { (x1 + row.words[i + 1].0) / 2.0 };
    (left, right)
}

fn sweep_x(row: &RowLayout, t: i64) -> f32 {
    if row.words.is_empty() { return 0.0; }
    if t <= row.words[0].2 { return row.words[0].0; }
    for &(x0, x1, start, end) in &row.words {
        if t < start { return x0; }
        if t < end { return x0 + (x1 - x0) * (t - start) as f32 / (end - start).max(1) as f32; }
    }
    row.width
}

/// Earliest clock time at which the drawing will change; i64::MIN means every frame.
fn quiet_until(line: Option<&LyricLine>, t: i64, mut until: i64) -> i64 {
    let Some(line) = line else { return until };
    if until == i64::MIN { return until; }
    for w in &line.words {
        if w.start <= t && t < w.end { return i64::MIN; }
        if w.start > t { until = until.min(w.start); }
    }
    until
}

fn plain_line(text: &str) -> LyricLine {
    let words = text.split(' ').filter(|p| !p.is_empty()).map(|p| LyricWord { text: p.into(), start: 0, end: 0, joined: false }).collect();
    LyricLine { words, ..Default::default() }
}

fn ease(x: f64) -> f64 { 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3) }

fn row_end(r: &Row) -> i64 { r.main.end.max(r.backing.as_ref().map(|b| b.end).unwrap_or(0)) }

struct Dc<'a> {
    g: &'a Gfx,
    ctx: &'a ID2D1DeviceContext,
    bake: &'a ID2D1DeviceContext,
    base: Matrix3x2,
    sc: f32,
}

/// Draws a text layout once into a bitmap `pad` DIPs larger on every side, at the strip's pixel scale.
fn bake(dc: &Dc, l: &IDWriteTextLayout, w: f32, h: f32, pad: f32, draw: &dyn Fn(&ID2D1DeviceContext, &IDWriteTextLayout) -> Result<()>) -> Result<ID2D1Bitmap1> {
    unsafe {
        let px = D2D_SIZE_U { width: ((w + pad * 2.0) * dc.sc).ceil().max(1.0) as u32, height: ((h + pad * 2.0) * dc.sc).ceil().max(1.0) as u32 };
        let bmp = dc.bake.CreateBitmap(px, None, 0, &gfx::bitmap_props(false))?;
        dc.bake.SetTarget(&bmp);
        dc.bake.BeginDraw();
        dc.bake.Clear(Some(&C::default()));
        dc.bake.SetTransform(&(Matrix3x2::translation(pad, pad) * Matrix3x2::scale(dc.sc, dc.sc)));
        let r = draw(dc.bake, l);
        dc.bake.EndDraw(None, None)?;
        dc.bake.SetTarget(None);
        r?;
        Ok(bmp)
    }
}

/// A soft copy of a baked bitmap, for the glow behind sung words.
fn blur(dc: &Dc, src: &ID2D1Bitmap1, sigma: f32) -> Result<ID2D1Bitmap1> {
    unsafe {
        let px = src.GetPixelSize();
        let bmp = dc.bake.CreateBitmap(px, None, 0, &gfx::bitmap_props(false))?;
        let fx = dc.bake.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        fx.SetInput(0, src, true);
        let _ = fx.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes());
        dc.bake.SetTarget(&bmp);
        dc.bake.BeginDraw();
        dc.bake.Clear(Some(&C::default()));
        dc.bake.SetTransform(&Matrix3x2::identity());
        dc.bake.DrawImage(&fx.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.bake.EndDraw(None, None)?;
        dc.bake.SetTarget(None);
        Ok(bmp)
    }
}

/// The lyric drawing: the state and caches of KaraokeView.
struct View {
    st: Style,
    lines: Rc<Vec<Row>>,
    synced: bool,
    duration: i64,
    has_duet: bool,
    title_card: Option<String>,
    title_at: Instant,
    shown: i64,
    from: i64,
    transition_at: Instant,
    rows: HashMap<String, Rc<Vec<RowLayout>>>,
    formats: HashMap<u32, IDWriteTextFormat>,
    extra: Matrix3x2,
    vw: f32,
    vh: f32,
}

const TRANSITION_MS: f64 = 320.0;

impl View {
    fn new(st: Style) -> View {
        View {
            st, lines: Rc::new(Vec::new()), synced: true, duration: 0, has_duet: false, title_card: None, title_at: Instant::now(),
            shown: -2, from: -2, transition_at: Instant::now(), rows: HashMap::new(), formats: HashMap::new(),
            extra: Matrix3x2::identity(), vw: 800.0, vh: 100.0,
        }
    }

    fn set_lyrics(&mut self, lines: Rc<Vec<Row>>, synced: bool, duration: i64) {
        self.has_duet = lines.iter().any(|l| l.main.align == LineAlign::Trailing);
        self.lines = lines;
        self.synced = synced;
        self.duration = duration;
        self.shown = -2;
        self.from = -2;
        self.rows.clear();
    }

    fn show_title_card(&mut self, text: Option<String>) { self.title_card = text; self.title_at = Instant::now(); }

    fn format(&mut self, dc: &Dc, size: f32) -> Result<IDWriteTextFormat> {
        if let Some(f) = self.formats.get(&size.to_bits()) { return Ok(f.clone()); }
        if self.formats.len() > 64 { self.formats.clear(); }
        let f = dc.g.format(&self.st.family, size, self.st.bold)?;
        self.formats.insert(size.to_bits(), f.clone());
        Ok(f)
    }

    fn text_layout(&mut self, dc: &Dc, text: &str, size: f32) -> Result<IDWriteTextLayout> {
        let f = self.format(dc, size)?;
        dc.g.layout(text, &f, 100_000.0, false)
    }

    fn layout(&mut self, dc: &Dc, line: &LyricLine, size: f32, max_w: f32, max_rows: usize, colours: (C, C)) -> Result<Rc<Vec<RowLayout>>> {
        let t0 = Instant::now();
        let r = self.layout_inner(dc, line, size, max_w, max_rows, colours);
        if std::env::var_os("LYC_TRACE").is_some() && t0.elapsed().as_millis() > 2 { crate::core::infra::log(&format!("layout {}ms", t0.elapsed().as_millis())); }
        r
    }

    fn layout_inner(&mut self, dc: &Dc, line: &LyricLine, size: f32, max_w: f32, max_rows: usize, (unsung, sung): (C, C)) -> Result<Rc<Vec<RowLayout>>> {
        let words = &line.words;
        let joined = |from: usize, to: usize| {
            let mut s = String::new();
            for i in from..to { if i > from && !words[i].joined { s.push(' '); } s.push_str(&words[i].text); }
            s
        };
        let all = joined(0, words.len());
        let hex = |c: C| format!("{:.3},{:.3},{:.3},{:.3}", c.r, c.g, c.b, c.a);
        let key = format!("{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}", all, line.start, size.to_bits(), max_w.to_bits(), max_rows, hex(unsung), hex(sung));
        if let Some(r) = self.rows.get(&key) { return Ok(r.clone()); }
        if self.rows.len() > 256 { self.rows.clear(); }
        let pen_size = size;
        let mut size = size;
        let width = |v: &mut View, text: &str, size: f32| -> Result<f32> { Ok(gfx::metrics(&v.text_layout(dc, text, size)?).widthIncludingTrailingWhitespace) };
        let mut full = if words.is_empty() { 0.0 } else { width(self, &all, size)? };
        // More rows than the strip can show: shrink until it fits in them (down to 55 %), so no words are lost.
        let rows_f = max_rows as f32;
        if full > max_w * rows_f * 0.92 {
            let k = (max_w * rows_f * 0.9 / full).max(0.55);
            size *= k;
            full *= k;
        }
        if full > max_w && full * 0.8 <= max_w { size *= max_w / full; full = max_w; }
        let mut breaks: Vec<(usize, usize)> = Vec::new();
        if words.is_empty() {
        } else if full <= max_w || words.len() <= 1 {
            breaks.push((0, words.len()));
        } else {
            // Balanced: aim for rows of about equal width, breaking only between words.
            let rows = (full / max_w).ceil() as usize;
            let target = full / rows as f32;
            let mut from = 0;
            while from < words.len() {
                let mut to = from + 1;
                while to < words.len() {
                    if words[to].joined { to += 1; continue; }
                    let w = width(self, &joined(from, to + 1), size)?;
                    if w > max_w || (w > target * 1.08 && breaks.len() < rows - 1) { break; }
                    to += 1;
                }
                while to < words.len() && words[to].joined { to += 1; }
                breaks.push((from, to));
                from = to;
            }
        }
        let st = self.st.clone();
        let mut out = Vec::with_capacity(breaks.len());
        for &(from, to) in &breaks {
            let text = joined(from, to);
            let l = self.text_layout(dc, &text, size)?;
            let m = gfx::metrics(&l);
            let row_w = m.widthIncludingTrailingWhitespace;
            let outline = if st.outline_w > 0.0 { st.outline_w * pen_size / st.main() } else { 0.0 };
            let pad = (outline + 2.0).max(pen_size * 0.3);
            let mut row = RowLayout { base: None, sung: None, glow: None, pad, width: row_w, height: m.height, words: Vec::new() };
            let mut pos = 0u32;
            for i in from..to {
                if i > from && !words[i].joined { pos += 1; }
                let len = words[i].text.encode_utf16().count() as u32;
                let (x0, x1) = gfx::range_rects(&l, pos, len).first().map(|r| (r.left, r.right)).unwrap_or((0.0, row_w));
                row.words.push((x0, x1, words[i].start, line.sung_end(i)));
                pos += len;
            }
            let tr = Instant::now();
            if !text.trim().is_empty() {
                let (h, oc) = (m.height, st.outline);
                // The outline is the text drawn in rings around itself, then the fill on top.
                row.base = Some(bake(dc, &l, row_w, h, pad, &|c, l| unsafe {
                    if outline > 0.0 {
                        let b = c.CreateSolidColorBrush(&oc, None)?;
                        let steps = if outline * dc.sc > 4.0 { 24 } else if outline * dc.sc > 2.0 { 16 } else { 8 };
                        for r in [outline, outline * 0.6] {
                            for k in 0..steps {
                                let a = k as f32 * std::f32::consts::TAU / steps as f32;
                                c.DrawTextLayout(gfx::pt(r * a.cos(), r * a.sin()), l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE);
                            }
                        }
                    }
                    c.DrawTextLayout(gfx::pt(0.0, 0.0), l, &c.CreateSolidColorBrush(&unsung, None)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    Ok(())
                })?);
                if unsung != sung || st.word_glow {
                    let s = bake(dc, &l, row_w, h, pad, &|c, l| unsafe {
                        c.DrawTextLayout(gfx::pt(0.0, 0.0), l, &c.CreateSolidColorBrush(&sung, None)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
                        Ok(())
                    })?;
                    if st.word_glow { row.glow = Some(blur(dc, &s, pen_size * 0.09 * dc.sc)?); }
                    row.sung = Some(s);
                }
            }
            if std::env::var_os("LYC_TRACE").is_some() { crate::core::infra::log(&format!("row bake={}us chars={}", tr.elapsed().as_micros(), text.len())); }
            out.push(row);
        }
        let r = Rc::new(out);
        self.rows.insert(key, r.clone());
        Ok(r)
    }

    fn xform(&self, dc: &Dc, x: f32, y: f32) { unsafe { dc.ctx.SetTransform(&(Matrix3x2::translation(x, y) * self.extra * dc.base)); } }

    fn row_x(&self, width: f32, align: LineAlign) -> f32 {
        let pad = 16.0;
        let avail = self.vw - pad * 2.0;
        let center = self.st.align == StripAlign::Center;
        if align == LineAlign::Trailing && center { return pad + (avail - width).max(0.0) * if self.has_duet { 0.86 } else { 0.5 }; }
        if align == LineAlign::Trailing { return pad + (avail - width).max(0.0); }
        let x = match self.st.align {
            StripAlign::Left => pad,
            StripAlign::Right => pad + (avail - width).max(0.0),
            StripAlign::Center => pad + (avail - width) / 2.0,
        };
        x - if center && self.has_duet && align == LineAlign::Leading { (avail - width).max(0.0) * 0.36 } else { 0.0 }
    }

    fn solid(dc: &Dc, c: C) -> Result<ID2D1Brush> { unsafe { Ok(dc.ctx.CreateSolidColorBrush(&c, None)?.cast()?) } }

    /// Opaque up to `a`, fading out by `b` (the WPF opacity mask), as a brush of one colour.
    fn grad(dc: &Dc, c: C, a: f32, b: f32) -> Result<ID2D1Brush> {
        unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: c }, D2D1_GRADIENT_STOP { position: 1.0, color: with_alpha(c, 0.0) }];
            let coll = dc.ctx.CreateGradientStopCollection(&stops, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT)?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: gfx::pt(a, 0.0), endPoint: gfx::pt(b.max(a + 0.01), 0.0) };
            Ok(dc.ctx.CreateLinearGradientBrush(&props, None, &coll)?.cast()?)
        }
    }

    fn paint(dc: &Dc, row: &RowLayout, b: &Option<ID2D1Bitmap1>, opacity: f32) {
        let Some(b) = b else { return };
        let p = row.pad;
        unsafe { dc.ctx.DrawBitmap(b, Some(&rect(-p, -p, row.width + p, row.height + p)), opacity, D2D1_INTERPOLATION_MODE_LINEAR, None, None); }
    }

    /// A bitmap seen through a brush's alpha, for the soft sweep edge.
    fn paint_soft(dc: &Dc, row: &RowLayout, b: &Option<ID2D1Bitmap1>, mask: ID2D1Brush) {
        if b.is_none() { return; }
        unsafe {
            let mut params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: rect(-1e6, -1e6, 1e6, 1e6),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(Some(mask)),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.ctx.PushLayer(&params, None);
            Self::paint(dc, row, b, 1.0);
            dc.ctx.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn swept(&mut self, dc: &Dc, line: &LyricLine, size: f32, y: f32, t: i64, align: LineAlign, unsung: C, sung: C, opacity: f32, sweep: bool, max_rows: usize) -> Result<f32> {
        let rows = self.layout(dc, line, size, self.vw - 32.0, max_rows, (unsung, sung))?;
        let mut used = 0.0;
        let st = self.st.clone();
        for row in rows.iter().take(max_rows) {
            let x = self.row_x(row.width, align);
            self.xform(dc, x, y + used);
            if sweep && (st.lift > 0.0 || st.word_glow) {
                self.lifted(dc, row, size, t, opacity, x, y + used)?;
                used += line_h(size);
                continue;
            }
            Self::paint(dc, row, &row.base, opacity);
            if sweep {
                let sx = sweep_x(row, t);
                if sx > 0.0 {
                    let soft = if st.smooth { (size * 0.35).max(6.0) } else { 0.5 };
                    if sx >= row.width { Self::paint(dc, row, &row.sung, opacity); }
                    else { Self::paint_soft(dc, row, &row.sung, Self::grad(dc, fade(C { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, opacity), sx - soft, sx + 0.01)?); }
                }
            }
            used += line_h(size);
        }
        Ok(used)
    }

    #[allow(clippy::too_many_arguments)]
    fn lifted(&mut self, dc: &Dc, row: &RowLayout, size: f32, t: i64, opacity: f32, x: f32, y: f32) -> Result<()> {
        let st = &self.st;
        let soft = if st.smooth { (size * 0.35).max(6.0) } else { 0.5 };
        let lift = st.lift * size / st.main();
        let white = C { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        let glow_a = 0.8;
        for i in 0..row.words.len() {
            let (x0, x1, start, end) = row.words[i];
            let f = if t <= start { 0.0 } else if t >= end { 1.0 } else { (t - start) as f32 / (end - start).max(1) as f32 };
            let rise = lift * (1.0 - (1.0 - f).powi(3));
            let (left, right) = word_band(row, i, size);
            self.xform(dc, x, y);
            unsafe { dc.ctx.PushAxisAlignedClip(&rect(left, -size, right, row.height + size), D2D1_ANTIALIAS_MODE_ALIASED); }
            self.xform(dc, x, y - rise);
            if f >= 1.0 {
                // Finished: solid, so the end of the last letter and its glow are not left unsung.
                if st.word_glow { Self::paint(dc, row, &row.glow, glow_a * opacity); }
                Self::paint(dc, row, &row.base, opacity);
                Self::paint(dc, row, &row.sung, opacity);
            } else {
                Self::paint(dc, row, &row.base, opacity);
                if f > 0.0 {
                    // The soft edge trails the sweep point, so this word's sweep runs to x1 + soft.
                    let se = x0 + (x1 + soft - x0) * f;
                    if st.word_glow { Self::paint_soft(dc, row, &row.glow, Self::grad(dc, fade(white, glow_a * opacity), se - soft, se + 0.01)?); }
                    Self::paint_soft(dc, row, &row.sung, Self::grad(dc, fade(white, opacity), se - soft, se + 0.01)?);
                }
            }
            unsafe { dc.ctx.PopAxisAlignedClip(); }
        }
        self.xform(dc, x, y);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn plain(&mut self, dc: &Dc, text: &str, size: f32, y: f32, c: C, opacity: f32, align: LineAlign, max_rows: usize) -> Result<f32> {
        self.swept(dc, &plain_line(text), size, y, 0, align, c, c, opacity, false, max_rows)
    }

    fn index_at(&self, t: i64) -> i64 {
        let n = self.lines.len() as i64;
        if !self.synced {
            if n == 0 || self.duration <= 0 { return 0; }
            return (t * n / self.duration).clamp(0, n - 1);
        }
        let mut idx = -1;
        for (i, l) in self.lines.iter().enumerate() { if l.main.start <= t { idx = i as i64; } else { break; } }
        idx
    }

    /// Draws one frame and returns the clock time before which nothing changes (i64::MIN: every frame).
    fn frame(&mut self, dc: &Dc, t: i64) -> Result<i64> {
        let mut until = i64::MAX;
        let top = 10.0;
        let st = self.st.clone();
        let age = self.title_at.elapsed().as_secs_f64();
        let lines = self.lines.clone();
        // The title card times out on the wall clock and the unsynced view moves through lines by time.
        if (self.title_card.is_some() && age < 7.5) || !self.synced { until = i64::MIN; }
        let title_showing = self.title_card.is_some() && age < 7.0 && (lines.is_empty() || !self.synced || t < lines[0].main.start - 300);
        let card = self.title_card.clone().unwrap_or_default();
        if lines.is_empty() {
            if title_showing { self.plain(dc, &card, st.main() * 0.8, top + line_h(st.main()) * 0.3, st.unsung, 1.0, LineAlign::Leading, 2)?; }
            return Ok(until);
        }
        let idx = self.index_at(t);
        if idx != self.shown {
            self.from = self.shown;
            self.shown = idx;
            self.transition_at = Instant::now();
        }
        let p = ease(self.transition_at.elapsed().as_secs_f64() * 1000.0 / TRANSITION_MS) as f32;
        if p < 1.0 || idx < 0 { until = i64::MIN; }
        else if until != i64::MIN {
            let c = &lines[idx as usize];
            let n = lines.get(idx as usize + 1);
            let break_view = t > row_end(c) + 1200 && n.is_none_or(|n| n.main.start - t > 2200);
            if break_view && n.is_some() { until = i64::MIN; }
            else {
                if let Some(n) = n {
                    until = until.min(n.main.start);
                    if n.main.start - 2200 > t { until = until.min(n.main.start - 2200); }
                }
                if row_end(c) + 1201 > t { until = until.min(row_end(c) + 1201); }
                until = quiet_until(Some(&c.main), t, until);
                until = quiet_until(c.sub.as_ref(), t, until);
                until = quiet_until(c.backing.as_ref(), t, until);
            }
        }

        if idx < 0 {
            if title_showing { self.plain(dc, &card, st.main() * 0.8, top + line_h(st.main()) * 0.3, st.unsung, 1.0, LineAlign::Leading, 2)?; }
            else { self.countdown(dc, top + line_h(st.main()) * 0.5, t, 0, lines[0].main.start)?; }
            if st.show_next { self.next(dc, 0, 1.0)?; }
            return Ok(until);
        }
        let i = idx as usize;
        let cur = &lines[i];
        let next = lines.get(i + 1);
        let in_break = t > row_end(cur) + 1200 && next.is_none_or(|n| n.main.start - t > 2200);
        if st.layout == StripStyle::Classic && self.synced && !in_break {
            self.classic(dc, top, t, i, p)?;
            return Ok(until);
        }
        // A long instrumental break after the line: dots that fill as the next line comes.
        if self.synced && in_break {
            if let Some(n) = next { self.countdown(dc, top + line_h(st.main()) * 0.5, t, row_end(cur), n.main.start)?; }
            else { self.plain(dc, "\u{266A}", st.main(), top, st.unsung, 0.8, LineAlign::Leading, 1)?; }
            if next.is_some() && st.show_next { self.next(dc, i + 1, 1.0)?; }
            return Ok(until);
        }
        let slide = (1.0 - p) * line_h(st.main()) * 0.6;
        if p < 1.0 && self.from >= 0 && (self.from as usize) < lines.len() && self.from != idx {
            // Gone by 45 % of the way, so it never sits on top of the new line.
            let leave = (p / 0.45).clamp(0.0, 1.0);
            let old = &lines[self.from as usize];
            // Drawn fully sung: an overlapping last syllable would otherwise leave mid-sweep.
            self.block(dc, old, top - leave * line_h(st.main()) * 1.2, t.max(row_end(old)), (1.0 - leave).powi(2))?;
        }
        let op = if p < 1.0 { ((p - 0.2) / 0.8).clamp(0.0, 1.0) } else { 1.0 };
        if op > 0.0 { self.block(dc, cur, top + slide, t, op)?; }
        if st.show_next && next.is_some() { self.next(dc, i + 1, p)?; }
        if !self.synced { let vh = self.vh; self.plain(dc, "Unsynced lyrics", st.trans() * 0.85, vh - line_h(st.trans()), st.sub, 0.55, LineAlign::Leading, 1)?; }
        Ok(until)
    }

    fn block(&mut self, dc: &Dc, line: &Row, y: f32, t: i64, opacity: f32) -> Result<f32> {
        let st = self.st.clone();
        let al = line.main.align;
        let mut used = self.swept(dc, &line.main, st.main(), y, t, al, st.unsung, st.sung, opacity, self.synced, 2)?;
        if let Some(sub) = &line.sub { used += self.swept(dc, sub, st.sub_size(), y + used, t, al, fade(st.sub, 0.85), st.sung, opacity, self.synced, 2)?; }
        if st.show_backing && let Some(b) = &line.backing {
            used += self.swept(dc, b, st.backing(), y + used, t, al, fade(st.sub, 0.7), fade(st.sung, 0.85), opacity, self.synced, 1)?;
        }
        if st.show_trans && let Some(tr) = line.translation.as_ref().filter(|t| !t.is_empty()) {
            used += self.plain(dc, tr, st.trans(), y + used, fade(st.sub, 0.8), opacity, al, 1)?;
        }
        Ok(used)
    }

    fn classic(&mut self, dc: &Dc, top: f32, t: i64, idx: usize, p: f32) -> Result<()> {
        let st = self.st.clone();
        let lines = self.lines.clone();
        let cur = &lines[idx];
        let next = lines.get(idx + 1);
        let vw = self.vw;
        let cur_height = |v: &mut View, l: &Row| -> Result<f32> {
            let mut h = if v.layout(dc, &l.main, st.main(), vw - 32.0, 2, (st.unsung, st.sung))?.len() > 1 { line_h(st.main()) * 2.0 } else { line_h(st.main()) };
            if l.sub.is_some() { h += line_h(st.sub_size()); }
            if st.show_backing && l.backing.is_some() { h += line_h(st.backing()); }
            if st.show_trans && l.translation.as_ref().is_some_and(|t| !t.is_empty()) { h += line_h(st.trans()); }
            Ok(h)
        };
        let next_y = top + cur_height(self, cur)? + 2.0;
        if p < 1.0 && self.from >= 0 && (self.from as usize) < lines.len() && self.from == idx as i64 - 1 {
            let leave = (p / 0.5).clamp(0.0, 1.0);
            let old = &lines[self.from as usize];
            self.block(dc, old, top - leave * line_h(st.main()) * 0.8, t.max(row_end(old)), (1.0 - leave).powi(2))?;
            let from_y = top + cur_height(self, old)? + 2.0;
            let y = from_y + (top - from_y) * p;
            let s = st.next_size() / st.main() + (1.0 - st.next_size() / st.main()) * p;
            self.extra = Matrix3x2::scale_around(s, s, Vector2 { X: vw / 2.0, Y: y });
            self.block(dc, cur, y, t, 1.0)?;
            self.extra = Matrix3x2::identity();
            if st.show_next && let Some(n) = next {
                self.swept(dc, &n.main, st.next_size(), next_y + (1.0 - p) * line_h(st.next_size()) * 0.5, 0, n.main.align, st.next, st.next, p, false, 1)?;
            }
            return Ok(());
        }
        if p < 1.0 { self.block(dc, cur, top + (1.0 - p) * line_h(st.main()) * 0.4, t, (p * 1.5).clamp(0.0, 1.0))?; }
        else { self.block(dc, cur, top, t, 1.0)?; }
        if st.show_next && let Some(n) = next {
            self.swept(dc, &n.main, st.next_size(), next_y, 0, n.main.align, st.next, st.next, 1.0, false, 1)?;
        }
        Ok(())
    }

    fn next(&mut self, dc: &Dc, index: usize, appear: f32) -> Result<()> {
        if self.st.layout == StripStyle::Minimal { return Ok(()); }
        let lines = self.lines.clone();
        let n = &lines[index];
        let ns = self.st.next_size();
        let y = self.vh - line_h(ns) - 8.0;
        let c = self.st.next;
        self.swept(dc, &n.main, ns, y, 0, n.main.align, c, c, 0.55 * appear, false, 1)?;
        Ok(())
    }

    fn countdown(&mut self, dc: &Dc, y: f32, t: i64, from: i64, to: i64) -> Result<()> {
        let st = &self.st;
        let span = (to - from).max(1) as f32;
        let prog = ((t - from) as f32 / span).clamp(0.0, 1.0);
        let r = st.main() * 0.16;
        let gap = r * 3.2;
        let cx = self.vw / 2.0 - gap;
        // Breathing, the way Apple Music's dots do.
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_millis() % 86_400_000) as f64).unwrap_or(0.0);
        let breathe = (1.0 + 0.12 * (ms / 1000.0 * std::f64::consts::PI * 1.6).sin()) as f32;
        self.xform(dc, 0.0, 0.0);
        for i in 0..3 {
            let f = (prog * 3.0 - i as f32).clamp(0.0, 1.0);
            let c = C { r: st.unsung.r + (st.sung.r - st.unsung.r) * f, g: st.unsung.g + (st.sung.g - st.unsung.g) * f, b: st.unsung.b + (st.sung.b - st.unsung.b) * f, a: 1.0 };
            let e = D2D1_ELLIPSE { point: gfx::pt(cx + gap * i as f32, y + st.main() * 0.4), radiusX: r * breathe, radiusY: r * breathe };
            unsafe {
                dc.ctx.FillEllipse(&e, &Self::solid(dc, fade(c, 0.45 + 0.55 * f))?);
                if st.outline_w > 0.0 { dc.ctx.DrawEllipse(&e, &Self::solid(dc, st.outline)?, st.outline_w, None); }
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ the window (OverlayWindow)
const BUTTONS: [(u16, &str); 6] = [(0xE8BC, "lyrics"), (0xE8FD, "sources"), (0xE76B, "earlier"), (0xE76C, "later"), (0xE713, "settings"), (0xE72E, "lock")];

pub struct Strip {
    pub hwnd: HWND,
    surf: Surface,
    content: Option<ID2D1Bitmap1>,
    shadow: Option<ID2D1Effect>,
    bake: ID2D1DeviceContext,
    icons: Option<IDWriteTextFormat>,
    view: View,
    sc: f32,
    song: String,
    version: u64,
    pub visible: bool,
    fade: f32,
    hovering: bool,
    controls: f32,
    hot: Option<usize>,
    pressed: Option<usize>,
    last: Instant,
    timer_ms: u32,
}

thread_local! { pub static STRIP: RefCell<Option<Strip>> = const { RefCell::new(None) }; }
thread_local! { pub static GFX: RefCell<Option<Gfx>> = const { RefCell::new(None) }; }

fn scale(hwnd: HWND) -> f32 { unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 } }

/// The window's size in pixels: the strip width, and the view's height plus its margin and border.
fn size_px(s: &AppSettings, sc: f32) -> (i32, i32) {
    let w = (s.strip_width.clamp(300.0, 4000.0) as f32 * sc).round() as i32;
    let h = ((style_for(s).desired_height() + 10.0) * sc).round() as i32;
    (w, h)
}

pub fn create(g: &Gfx) -> Result<HWND> {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("LycRomaniseStrip"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&class);
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, w!("LycRomaniseStrip"), w!("LycRomanise"), WS_POPUP, 0, 0, 900, 120, None, None, Some(inst.into()), None)?;
        // 1 ms timer resolution, so the 16 ms frame timer really fires every 16 ms.
        let _ = windows::Win32::Media::timeBeginPeriod(1);
        let sc = scale(hwnd);
        let s = app().settings.read().unwrap().clone();
        let (x, y, w, h) = place(&s, sc);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        let surf = Surface::new(g, hwnd, w as u32, h as u32, true)?;
        let bake = g.device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        bake.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let icons = g.dwrite.CreateTextFormat(w!("Segoe Fluent Icons"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 13.0, w!("en-us"))?;
        let _ = icons.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = icons.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let shadow = surf.ctx.CreateEffect(&CLSID_D2D1Shadow).ok();
        STRIP.with(|st| *st.borrow_mut() = Some(Strip {
            hwnd, surf, content: None, shadow, bake, icons: Some(icons), view: View::new(style_for(&s)), sc,
            song: String::new(), version: u64::MAX, visible: false, fade: 0.0, hovering: false, controls: 0.0, hot: None, pressed: None,
            last: Instant::now(), timer_ms: 0,
        }));
        apply_lock(hwnd, s.locked);
        Ok(hwnd)
    }
}

/// Centered near the top of the work area, as the C# strip opens, unless it was moved.
fn place(s: &AppSettings, sc: f32) -> (i32, i32, i32, i32) {
    let (w, h) = size_px(s, sc);
    let mut work = RECT::default();
    unsafe { let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    let (vx, vy, vw, vh) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
    let saved = match (s.left, s.top) {
        (Some(l), Some(t)) => {
            let (x, y) = ((l as f32 * sc) as i32, (t as f32 * sc) as i32);
            let on = x > vx - (200.0 * sc) as i32 && x < vx + vw - (50.0 * sc) as i32 && y > vy - (50.0 * sc) as i32 && y < vy + vh - (50.0 * sc) as i32;
            on.then_some((x, y))
        }
        _ => None,
    };
    let (x, y) = saved.unwrap_or(((work.left + work.right - w) / 2, work.top + ((work.bottom - work.top) as f32 * 0.12) as i32));
    (x, y, w, h)
}

pub fn apply_lock(hwnd: HWND, locked: bool) {
    let taskbar = app().settings.read().unwrap().show_in_taskbar;
    unsafe {
        let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 | WS_EX_NOACTIVATE.0;
        let click_through = (WS_EX_TRANSPARENT | WS_EX_LAYERED).0;
        ex = if locked { ex | click_through } else { ex & !click_through };
        ex = if taskbar { (ex & !WS_EX_TOOLWINDOW.0) | WS_EX_APPWINDOW.0 } else { (ex | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0 };
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);
        if locked { let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA); }
    }
    STRIP.with(|st| if let Some(s) = st.borrow_mut().as_mut() { if locked { s.hovering = false; s.hot = None; } });
    tick();
}

fn visible_buttons(s: &AppSettings) -> usize { if s.hide_lock_icon { 5 } else { 6 } }

/// The button under a point in DIPs, counted from the left of the row.
fn button_at(w_dip: f32, n: usize, x: f32, y: f32) -> Option<usize> {
    if !(6.0..36.0).contains(&y) { return None; }
    let left = w_dip - 10.0 - n as f32 * 36.0;
    let i = ((x - left) / 36.0).floor();
    if i < 0.0 || i as usize >= n { return None; }
    let cx = left + i * 36.0 + 18.0;
    ((x - cx).powi(2) + (y - 21.0).powi(2) <= 225.0).then_some(i as usize)
}

impl Strip {
    fn draw(&mut self, g: &Gfx, t: i64, s: &AppSettings) -> Result<i64> {
        let sc = self.sc;
        let (w, h) = (self.surf.w, self.surf.h);
        if self.content.as_ref().is_none_or(|c| unsafe { let z = c.GetPixelSize(); (z.width, z.height) != (w, h) }) {
            self.content = Some(self.surf.layer()?);
        }
        let content = self.content.clone().unwrap();
        let ctx = self.surf.ctx.clone();
        let bake = self.bake.clone();
        self.view.vw = w as f32 / sc - 2.0;
        self.view.vh = h as f32 / sc - 10.0;
        let dc = Dc { g, ctx: &ctx, bake: &bake, base: Matrix3x2::translation(1.0, 5.0) * Matrix3x2::scale(sc, sc), sc };
        let until;
        unsafe {
            let target = ctx.GetTarget()?;
            ctx.SetTarget(&content);
            ctx.BeginDraw();
            ctx.Clear(Some(&C::default()));
            let q0 = Instant::now();
            until = self.view.frame(&dc, t);
            let q1 = q0.elapsed().as_micros();
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.EndDraw(None, None)?;
            let q2 = q0.elapsed().as_micros();
            if std::env::var_os("LYC_TRACE").is_some() { crate::core::infra::log(&format!("parts frame={q1} end1={q2}")); }
            ctx.SetTarget(&target);

            ctx.BeginDraw();
            ctx.Clear(Some(&C::default()));
            ctx.SetTransform(&Matrix3x2::scale(sc, sc));
            let (wd, hd) = (w as f32 / sc, h as f32 / sc);
            let _ = (wd, hd);
            ctx.SetTransform(&Matrix3x2::identity());
            // Ease the visible alpha while keeping the animation clock linear on reversal.
            let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
            let alpha = smooth(self.fade);
            if s.glow && std::env::var_os("LYC_NOSHADOW").is_none() && let Some(fx) = &self.shadow {
                fx.SetInput(0, &content, true);
                let sd = (14.0f32 / 3.0 * sc).to_le_bytes();
                let _ = fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sd);
                let o = color(&s.outline_color);
                let v = [o.r, o.g, o.b, 0.55 * alpha].map(f32::to_le_bytes);
                let _ = fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, v.as_flattened());
                ctx.DrawImage(&fx.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
            ctx.DrawBitmap(&content, None, alpha, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            if self.controls > 0.01 && let Some(f) = &self.icons {
                ctx.SetTransform(&Matrix3x2::scale(sc, sc));
                let n = visible_buttons(s);
                let left = wd - 10.0 - n as f32 * 36.0;
                let a = smooth(self.controls) * alpha;
                let border = ctx.CreateSolidColorBrush(&fade(color("#40FFFFFF"), a), None)?;
                let ink = ctx.CreateSolidColorBrush(&fade(color("#FFFFFFFF"), a), None)?;
                for i in 0..n {
                    let cx = left + i as f32 * 36.0 + 18.0;
                    let fill = if self.pressed == Some(i) && self.hot == Some(i) { "#FFE5263B" } else if self.hot == Some(i) { "#CC3A3A44" } else { "#99202024" };
                    let e = D2D1_ELLIPSE { point: gfx::pt(cx, 21.0), radiusX: 14.5, radiusY: 14.5 };
                    ctx.FillEllipse(&e, &ctx.CreateSolidColorBrush(&fade(color(fill), a), None)?);
                    ctx.DrawEllipse(&e, &border, 1.0, None);
                    let glyph = [BUTTONS[i].0];
                    ctx.DrawText(&glyph, f, &rect(cx - 15.0, 6.0, cx + 15.0, 36.0), &ink, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
                ctx.SetTransform(&Matrix3x2::identity());
            }
            ctx.EndDraw(None, None)?;
        }
        let q3 = Instant::now();
        self.surf.present();
        if std::env::var_os("LYC_TRACE").is_some() { crate::core::infra::log(&format!("parts present={}", q3.elapsed().as_micros())); }
        until
    }

    fn resize(&mut self, s: &AppSettings) {
        let (w, h) = size_px(s, self.sc);
        if (w as u32, h as u32) != (self.surf.w, self.surf.h) {
            unsafe { let _ = SetWindowPos(self.hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); }
            if let Err(e) = self.surf.resize(w as u32, h as u32) { crate::core::infra::log(&format!("strip resize: {e}")); }
        }
    }
}

/// One step of the strip: follow the song and lyrics, draw a frame, and set the timer for the next one.
pub fn tick() {
    let a = app();
    let s = a.settings.read().unwrap().clone();
    let (t, playing) = a.lyric_time();
    let track = a.media.lock().unwrap().track.clone();
    let lyrics_open = super::lyrics_window::is_open();
    if lyrics_open { super::lyrics_window::tick(); }
    STRIP.with(|st| {
        let mut st = st.borrow_mut();
        let Some(strip) = st.as_mut() else { return };
        let dt = strip.last.elapsed().as_secs_f32() * 1000.0;
        strip.last = Instant::now();
        let want = track.is_some() && !s.hide_desktop_strip && !(s.hide_when_paused && !playing) && !(s.hide_strip_with_lyrics_window && lyrics_open);
        if want && !strip.visible {
            strip.visible = true;
            unsafe { let _ = ShowWindow(strip.hwnd, SW_SHOWNOACTIVATE); }
        } else if !want && strip.visible {
            strip.visible = false;
        }
        // The strip fades in and out over 250 ms, and the hover buttons over 160 ms.
        let target = if strip.visible { 1.0 } else { 0.0 };
        strip.fade = if strip.fade < target { (strip.fade + dt / 250.0).min(target) } else { (strip.fade - dt / 250.0).max(target) };
        if !strip.visible && strip.fade <= 0.0 {
            unsafe { let _ = ShowWindow(strip.hwnd, SW_HIDE); }
            set_timer(strip, 0);
            return;
        }
        let ctl = if !s.locked && strip.hovering { 1.0 } else { 0.0 };
        strip.controls = if strip.controls < ctl { (strip.controls + dt / 160.0).min(ctl) } else { (strip.controls - dt / 160.0).max(ctl) };

        let sc = scale(strip.hwnd);
        let style = style_for(&s);
        if sc != strip.sc || style != strip.view.st {
            strip.sc = sc;
            strip.view.st = style;
            strip.view.rows.clear();
            strip.view.formats.clear();
            strip.resize(&s);
        }
        // A new song shows its title card, the way BeginTrack does; the lyrics arrive later.
        let key = track.as_ref().map(|tr| crate::core::normalize::song_key(&tr.artist, &tr.title)).unwrap_or_default();
        let name = track.as_ref().map(|tr| format!("{} - {}", tr.artist, tr.title)).unwrap_or_default();
        if key != strip.song {
            strip.song = key;
            strip.view.set_lyrics(Rc::new(Vec::new()), true, 0);
            strip.view.show_title_card(s.show_title_card.then(|| name.clone()));
        }
        let update = a.shown.lock().unwrap().change_since(strip.version, |r| {
            (r.timing != Timing::None, r.instrumental && r.lines.is_empty())
        });
        if let Some((version, rows, loading, result)) = update {
            strip.version = version;
            let dur = track.as_ref().map(|tr| tr.seconds as i64 * 1000).unwrap_or(0);
            if loading {
                strip.view.set_lyrics(Rc::new(Vec::new()), true, dur);
            } else {
                strip.view.set_lyrics(Rc::new(rows), result.is_none_or(|r| r.0), dur);
                match result {
                    None if s.show_title_card => strip.view.show_title_card(Some(format!("{name}  \u{B7}  no lyrics found"))),
                    Some((_, true)) => strip.view.show_title_card(Some(format!("{name}  \u{B7}  instrumental"))),
                    _ => {}
                }
            }
        }
        let t_draw = Instant::now();
        let mut recovered = false;
        let until = match GFX.with(|g| strip.draw(g.borrow().as_ref().unwrap(), t, &s)) {
            Ok(u) => u,
            Err(e) => {
                crate::core::infra::log(&format!("strip draw: {e}"));
                if gfx::target_was_lost(&e) {
                    match strip.surf.recover_target() {
                        Ok(()) => {
                            recovered = true;
                            strip.content = None;
                            strip.shadow = unsafe { strip.surf.ctx.CreateEffect(&CLSID_D2D1Shadow).ok() };
                            crate::core::infra::log("strip render target recovered");
                        }
                        Err(recover) => crate::core::infra::log(&format!("strip target recovery: {recover}")),
                    }
                }
                i64::MAX
            }
        };
        let animating = strip.fade != target || strip.controls != ctl;
        let delay = if animating || (playing && until == i64::MIN) { 10 }
            else if recovered { 100 }
            else if !playing { 0 }
            else if until == i64::MAX { 1000 }
            else { (until - t).clamp(16, 1000) as u32 };
        if std::env::var_os("LYC_TRACE").is_some() { crate::core::infra::log(&format!("tick t={t} draw={}us until={until} delay={delay} playing={playing} lines={}", t_draw.elapsed().as_micros(), strip.view.lines.len())); }
        set_timer(strip, delay);
    });
}

fn set_timer(strip: &mut Strip, ms: u32) {
    let ms = if super::lyrics_window::is_open() && super::lyrics_window::wants_frames() { if ms == 0 { 10 } else { ms.min(10) } } else { ms };
    if ms == strip.timer_ms { return; }
    strip.timer_ms = ms;
    unsafe {
        if ms == 0 { let _ = KillTimer(Some(strip.hwnd), 1); } else { SetTimer(Some(strip.hwnd), 1, ms, None); }
    }
}

fn save_position(hwnd: HWND) {
    let mut r = RECT::default();
    unsafe { let _ = GetWindowRect(hwnd, &mut r); }
    let sc = scale(hwnd) as f64;
    let mut s = app().settings.write().unwrap();
    s.left = Some(r.left as f64 / sc);
    s.top = Some(r.top as f64 / sc);
    s.save();
}

/// Ctrl + wheel moves this song's lyrics 0.1 s.
fn nudge(ms: i32) {
    let Some(tr) = app().media.lock().unwrap().track.clone() else { return };
    let key = crate::core::normalize::song_key(&tr.artist, &tr.title);
    let mut s = app().settings.write().unwrap();
    let cur = s.song_offsets.get(&key).copied().unwrap_or(0);
    let next = cur + ms;
    if next == 0 { s.song_offsets.remove(&key); } else { s.song_offsets.insert(key, next); }
    s.save();
}

/// The cursor in DIPs inside the strip.
fn cursor_dip(hwnd: HWND) -> (f32, f32) {
    let mut p = POINT::default();
    unsafe { let _ = GetCursorPos(&mut p); let _ = ScreenToClient(hwnd, &mut p); }
    let sc = scale(hwnd);
    (p.x as f32 / sc, p.y as f32 / sc)
}

fn hot_button(hwnd: HWND) -> Option<usize> {
    let s = app().settings.read().unwrap();
    if s.locked { return None; }
    let n = visible_buttons(&s);
    drop(s);
    let shown = STRIP.with(|st| st.borrow().as_ref().map(|x| (x.hovering, x.surf.w as f32 / x.sc)));
    let Some((true, w)) = shown else { return None };
    let (x, y) = cursor_dip(hwnd);
    button_at(w, n, x, y)
}

fn press(hwnd: HWND, i: usize) {
    match BUTTONS[i].1 {
        "lyrics" => super::lyrics_window::open(),
        "sources" => super::picker::open(),
        "earlier" => super::tray::run(hwnd, super::tray::EARLIER),
        "later" => super::tray::run(hwnd, super::tray::LATER),
        "settings" => super::settings_ui::open(),
        "lock" => if !app().settings.read().unwrap().locked { super::tray::run(hwnd, super::tray::LOCK) },
        _ => {}
    }
}

fn set_hover(hwnd: HWND, on: bool, nc: bool) {
    if on {
        let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE }, hwndTrack: hwnd, dwHoverTime: 0 };
        unsafe { let _ = TrackMouseEvent(&mut tme); }
    }
    let changed = STRIP.with(|st| st.borrow_mut().as_mut().map(|x| { let c = x.hovering != on; x.hovering = on; if !on { x.hot = None; x.pressed = None; } c }).unwrap_or(false));
    let hot = if on { hot_button(hwnd) } else { None };
    let hot_changed = STRIP.with(|st| st.borrow_mut().as_mut().map(|x| { let c = x.hot != hot; x.hot = hot; c }).unwrap_or(false));
    if changed || hot_changed { tick(); }
}

fn inside(hwnd: HWND) -> bool {
    let mut p = POINT::default();
    let mut r = RECT::default();
    unsafe { let _ = GetCursorPos(&mut p); let _ = GetWindowRect(hwnd, &mut r); }
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => { super::system::on_hotkey(hwnd, wp.0 as i32); LRESULT(0) }
        WM_TIMER => { tick(); LRESULT(0) }
        WM_NCHITTEST => LRESULT(if hot_button(hwnd).is_some() { HTCLIENT } else { HTCAPTION } as isize),
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT { unsafe { SetCursor(LoadCursorW(None, IDC_HAND).ok()); } return LRESULT(1); }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_NCMOUSEMOVE => { set_hover(hwnd, true, true); LRESULT(0) }
        WM_MOUSEMOVE => { set_hover(hwnd, true, false); LRESULT(0) }
        WM_NCMOUSELEAVE | 0x02A3 => { set_hover(hwnd, inside(hwnd), msg == WM_NCMOUSELEAVE); LRESULT(0) }
        WM_LBUTTONDOWN => {
            let hot = hot_button(hwnd);
            STRIP.with(|st| if let Some(x) = st.borrow_mut().as_mut() { x.pressed = hot; x.hot = hot; });
            unsafe { SetCapture(hwnd); }
            tick();
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe { let _ = ReleaseCapture(); }
            let hot = hot_button(hwnd);
            let pressed = STRIP.with(|st| st.borrow_mut().as_mut().and_then(|x| x.pressed.take()));
            tick();
            if let (Some(p), Some(h)) = (pressed, hot) && p == h { press(hwnd, p); }
            LRESULT(0)
        }
        WM_NCLBUTTONDBLCLK => { super::lyrics_window::open(); LRESULT(0) }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
            if wp.0 & 0x0008 != 0 { nudge(if delta > 0 { 100 } else { -100 }); tick(); }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => { save_position(hwnd); LRESULT(0) }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCRBUTTONUP | WM_RBUTTONUP => { super::tray::menu(hwnd); LRESULT(0) }
        WM_DPICHANGED => {
            let r = unsafe { &*(lp.0 as *const RECT) };
            let s = app().settings.read().unwrap().clone();
            let (w, h) = size_px(&s, (wp.0 & 0xFFFF) as f32 / 96.0);
            unsafe { let _ = SetWindowPos(hwnd, None, r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE); }
            STRIP.with(|st| if let Some(st) = st.borrow_mut().as_mut() { let _ = st.surf.resize(w as u32, h as u32); });
            tick();
            LRESULT(0)
        }
        super::WM_MEDIA => { app().media_changed(); tick(); LRESULT(0) }
        super::WM_LYRICS => { tick(); LRESULT(0) }
        super::WM_TRAY => { super::tray::on_tray(hwnd, lp); LRESULT(0) }
        super::WM_QUIT_APP => { super::tray::run(hwnd, super::tray::QUIT); LRESULT(0) }
        super::WM_OPEN_LYRICS => { if wp.0 == 1 { super::settings_ui::open(); } else { super::lyrics_window::open(); } LRESULT(0) }
        // The installer closing the app (and any other close) takes the same quick, safe way out.
        WM_DESTROY => { super::tray::remove(hwnd); super::exit_now() }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Settings that change the strip's size, place or look.
pub fn settings_changed() {
    STRIP.with(|st| if let Some(strip) = st.borrow_mut().as_mut() {
        let s = app().settings.read().unwrap().clone();
        let (x, y, w, h) = place(&s, scale(strip.hwnd));
        unsafe { let _ = SetWindowPos(strip.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE); }
        let _ = strip.surf.resize(w as u32, h as u32);
        strip.view.rows.clear();
        strip.view.formats.clear();
    });
    let locked = app().settings.read().unwrap().locked;
    if let Some(h) = STRIP.with(|st| st.borrow().as_ref().map(|s| s.hwnd)) { apply_lock(h, locked); } else { tick(); }
}

#[allow(dead_code)]
fn unused(_: HSTRING) {}
