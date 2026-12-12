//! The full-song lyrics window: a port of the C# LyricsWindow and LyricsPageView.
//!
//! A blurred, slowly drifting copy of the cover behind everything, the player on the left, and the lyrics on
//! the right, each line following the one above it a little late, the current one filling word by word.
use super::gfx::{self, Gfx, Surface, bitmap_props, color, rect, with_alpha};
use super::strip::GFX;
use super::{Row, app};
use crate::core::models::{LineAlign, LyricLine, LyricWord, Timing};
use crate::core::presets::{Motion, motion};
use crate::core::settings::{AppSettings, LyricsBackground};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

type C = D2D1_COLOR_F;

fn scale(hwnd: HWND) -> f32 { unsafe { GetDpiForWindow(hwnd).max(96) as f32 / 96.0 } }
fn fade(c: C, o: f32) -> C { with_alpha(c, o.clamp(0.0, 1.0)) }
fn brush(ctx: &ID2D1DeviceContext, c: C) -> Result<ID2D1Brush> { unsafe { Ok(ctx.CreateSolidColorBrush(&c, None)?.cast()?) } }

const FAMILY: &str = "Segoe UI Variable Display";

// ------------------------------------------------------------------ text (LyricsPageView.Text)
struct Word { rows: Vec<D2D_RECT_F>, start: i64, end: i64, width: f32 }

struct Text {
    layout: IDWriteTextLayout,
    glow_w: f32,
    /// Fill and glow tessellations, made the first time the line is drawn.
    height: f32,
    words: Vec<Word>,
}

struct Block {
    line: Option<usize>,
    brk: (i64, i64),
    top: f32,
    height: f32,
    y: f32,
    scale: f32,
    opacity: f32,
    main: Option<Text>,
    sub: Option<Text>,
    backing: Option<Text>,
    trans: Option<Text>,
}

fn joined(line: &LyricLine) -> (String, Vec<(u32, u32)>) {
    let mut s = String::new();
    let mut ranges = Vec::new();
    let mut at = 0u32;
    for w in &line.words {
        if !s.is_empty() && !w.joined { s.push(' '); at += 1; }
        let len = w.text.encode_utf16().count() as u32;
        ranges.push((at, len));
        at += len;
        s.push_str(&w.text);
    }
    (s, ranges)
}

fn plain(text: &str) -> LyricLine {
    LyricLine { words: text.split(' ').filter(|p| !p.is_empty()).map(|p| LyricWord { text: p.into(), start: 0, end: 0, joined: false }).collect(), ..Default::default() }
}

#[allow(clippy::too_many_arguments)]
fn build_text(g: &Gfx, ctx1: &ID2D1DeviceContext1, round: &ID2D1StrokeStyle, line: &LyricLine, size: f32, bold: bool, max_w: f32, trailing: bool, glow: f64, font: f32, tol: f32) -> Result<Text> {
    let (s, ranges) = joined(line);
    let f = g.format(FAMILY, size, bold)?;
    let l = g.layout(&s, &f, max_w.max(50.0), true)?;
    unsafe {
        l.SetTextAlignment(if trailing { DWRITE_TEXT_ALIGNMENT_TRAILING } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
        l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * 1.18, size * 1.18 * 0.8)?;
    }
    let m = gfx::metrics(&l);
    let mut words = Vec::new();
    for (i, &(st, len)) in ranges.iter().enumerate() {
        // One rectangle per row: a wrapped word sits on two.
        let mut rows: Vec<D2D_RECT_F> = Vec::new();
        for r in gfx::range_rects(&l, st, len) {
            match rows.iter_mut().find(|x| (x.top - r.top).abs() < 2.0) {
                Some(x) => { x.left = x.left.min(r.left); x.right = x.right.max(r.right); x.bottom = x.bottom.max(r.bottom); }
                None => rows.push(r),
            }
        }
        rows.sort_by(|a, b| a.top.total_cmp(&b.top));
        let width = rows.iter().map(|r| r.right - r.left).sum();
        words.push(Word { rows, start: line.words[i].start, end: line.sung_end(i), width });
    }
    let _ = (ctx1, round, tol);
    Ok(Text { layout: l, glow_w: if glow > 0.0 { font * 0.2 } else { 0.0 }, height: m.height, words })
}

// ------------------------------------------------------------------ the window
const TOOLS: [u16; 7] = [0xE8E7, 0xE8E8, 0xE8C8, 0xE8FD, 0xE718, 0xE89F, 0xE713];
const PLAYER: [u16; 3] = [0xE892, 0xE769, 0xE893];

#[derive(Clone, Copy, PartialEq)]
enum Hit { None, Tool(usize), Player(usize), Track, Line(usize) }

struct Win {
    hwnd: HWND,
    surf: Surface,
    round: ID2D1StrokeStyle,
    wic: Option<IWICImagingFactory>,
    visible: bool,
    settled: bool,
    // lyrics
    rows: Rc<Vec<Row>>,
    synced: bool,
    duration: i64,
    version: u64,
    empty: Option<String>,
    credit: String,
    blocks: Vec<Block>,
    layout_key: (u32, u32, u32),
    font: f32,
    scroll: f32,
    user_scroll: f32,
    user_until: Option<Instant>,
    hover: Option<usize>,
    active: i64,
    snap: bool,
    last: Instant,
    // cover and backdrop
    caption: String,
    cover_version: u64,
    cover: Option<ID2D1Bitmap1>,
    blurred: Option<(ID2D1Bitmap1, u32, u32)>,
    drift: f64,
    // chrome
    panel_hidden: bool,
    tools: f32,
    tools_goal: f32,
    moved_at: Instant,
    hit: Hit,
    pressed: Hit,
}

thread_local! { static WIN: RefCell<Option<Win>> = const { RefCell::new(None) }; }

pub fn is_open() -> bool { WIN.with(|w| w.borrow().as_ref().is_some_and(|w| w.visible)) }

/// Frames are needed while the song plays (the backdrop drifts) or something is still moving.
pub fn wants_frames() -> bool { WIN.with(|w| w.borrow().as_ref().is_some_and(|w| w.visible && !w.settled)) || (is_open() && app().lyric_time().1) }

pub fn settings_changed() {
    let s = app().settings.read().unwrap().clone();
    let hwnd = WIN.with(|w| w.borrow_mut().as_mut().map(|w| { w.layout_key = (0, 0, 0); w.version = u64::MAX; w.font = s.lyrics_font_size as f32; w.hwnd }));
    if let Some(h) = hwnd {
        unsafe { let _ = SetWindowPos(h, Some(if s.lyrics_always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
}

pub fn toggle() {
    let hwnd = WIN.with(|w| w.borrow().as_ref().filter(|w| w.visible).map(|w| w.hwnd));
    match hwnd {
        Some(h) => unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); },
        None => open(),
    }
}

pub fn open() {
    let exists = WIN.with(|w| w.borrow().is_some());
    if !exists && let Err(e) = create() { crate::core::infra::log(&format!("lyrics window: {e}")); return; }
    let hwnd = WIN.with(|w| w.borrow_mut().as_mut().map(|w| { w.visible = true; w.settled = false; w.snap = true; w.moved_at = Instant::now(); w.hwnd }));
    // Showing sends WM_SIZE straight back into the window procedure, so nothing may be borrowed here.
    if let Some(hwnd) = hwnd {
        let max = app().settings.read().unwrap().lyrics_maximized;
        unsafe {
            let _ = ShowWindow(hwnd, if max { SW_SHOWMAXIMIZED } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        }
    }
    super::strip::tick();
}

fn create() -> Result<()> {
    unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("LycRomaniseLyrics"),
            hCursor: LoadCursorW(None, IDC_ARROW)?, hIcon: super::tray::icon(), ..Default::default()
        };
        RegisterClassW(&class);
        let s = app().settings.read().unwrap().clone();
        let ex = if s.lyrics_always_on_top { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) };
        let hwnd = CreateWindowExW(ex, w!("LycRomaniseLyrics"), w!("Lyrics - LycRomanise"), WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT, CW_USEDEFAULT, 1180, 760, None, None, Some(inst.into()), None)?;
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        let sc = scale(hwnd);
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        let (w, h) = (((s.lyrics_width as f32 * sc) as i32).min(ww), ((s.lyrics_height as f32 * sc) as i32).min(wh));
        match (s.lyrics_left, s.lyrics_top) {
            (Some(l), Some(t)) => { let _ = SetWindowPos(hwnd, None, (l as f32 * sc) as i32, (t as f32 * sc) as i32, w, h, SWP_NOZORDER); }
            _ => { let _ = SetWindowPos(hwnd, None, work.left + (ww - w) / 2, work.top + (wh - h) / 2, w, h, SWP_NOZORDER); }
        }
        fit_to_monitor(hwnd);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (surf, round) = GFX.with(|g| -> Result<_> {
            let g = g.borrow();
            let g = g.as_ref().unwrap();
            let round: ID2D1StrokeStyle = ID2D1Factory::CreateStrokeStyle(&g.factory, &D2D1_STROKE_STYLE_PROPERTIES { lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() }, None)?;
            Ok((Surface::new(g, hwnd, rc.right as u32, rc.bottom as u32, false)?, round))
        })?;
        let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
        WIN.with(|wn| *wn.borrow_mut() = Some(Win {
            hwnd, surf, round, wic, visible: false, settled: false,
            rows: Rc::new(Vec::new()), synced: true, duration: 0, version: u64::MAX, empty: None, credit: String::new(),
            blocks: Vec::new(), layout_key: (0, 0, 0), font: s.lyrics_font_size.clamp(18.0, 80.0) as f32, scroll: 0.0, user_scroll: 0.0,
            user_until: None, hover: None, active: -1, snap: true, last: Instant::now(),
            caption: String::new(), cover_version: u64::MAX, cover: None, blurred: None, drift: 0.0,
            panel_hidden: s.lyrics_panel_hidden, tools: 1.0, tools_goal: 1.0, moved_at: Instant::now(), hit: Hit::None, pressed: Hit::None,
        }));
        Ok(())
    }
}

/// A saved place on a monitor that is gone would open off screen, and a big monitor's size would hang off a small one.
fn fit_to_monitor(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let mut mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let off = mon.is_invalid();
        if off { mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST); }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        if !GetMonitorInfoW(mon, &mut mi).as_bool() || GetWindowRect(hwnd, &mut r).is_err() { return; }
        let wk = mi.rcWork;
        let ww = (r.right - r.left).min(wk.right - wk.left);
        let wh = (r.bottom - r.top).min(wk.bottom - wk.top);
        let x = if off { wk.left + (wk.right - wk.left - ww) / 2 } else { r.left.clamp(wk.left, wk.right - ww) };
        let y = if off { wk.top + (wk.bottom - wk.top - wh) / 2 } else { r.top.clamp(wk.top, wk.bottom - wh) };
        let _ = SetWindowPos(hwnd, None, x, y, ww, wh, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

// Sizes of the left panel, all in DIPs.
struct Panel { x: f32, y: f32, size: f32, title_y: f32, artist_y: f32, track_y: f32, times_y: f32, buttons_y: f32, credit_y: f32 }

impl Win {
    fn dips(&self) -> (f32, f32) { let sc = scale(self.hwnd); (self.surf.w as f32 / sc, self.surf.h as f32 / sc) }

    fn narrow(&self) -> bool { self.dips().0 < 900.0 || self.panel_hidden }

    fn left_w(&self) -> f32 { if self.narrow() { 0.0 } else { self.dips().0 * 0.41 } }

    fn page(&self) -> (f32, f32) { let (w, _) = self.dips(); let l = self.left_w(); (l, w - l - 10.0) }

    fn pad(&self) -> f32 { (self.page().1 * 0.06).max(28.0) }

    fn panel(&self) -> Panel {
        let (_, h) = self.dips();
        let lw = self.left_w();
        let size = (h * 0.42).clamp(220.0, 420.0);
        let content = size + 26.0 + 32.0 + 2.0 + 24.0 + 18.0 + 6.0 + 6.0 + 16.0 + 12.0 + 64.0 + if self.credit.is_empty() { 0.0 } else { 18.0 + 15.0 };
        let x = 40.0 + ((lw - 60.0) - size).max(0.0) / 2.0;
        let y = 30.0 + ((h - 60.0) - content).max(0.0) / 2.0;
        let title_y = y + size + 26.0;
        let artist_y = title_y + 32.0 + 2.0;
        let track_y = artist_y + 24.0 + 18.0;
        let times_y = track_y + 6.0 + 6.0;
        let buttons_y = times_y + 16.0 + 12.0;
        Panel { x, y, size, title_y, artist_y, track_y, times_y, buttons_y, credit_y: buttons_y + 64.0 + 18.0 }
    }

    /// Player buttons' centres and radii, left to right.
    fn player_buttons(&self, p: &Panel) -> [(f32, f32, f32); 3] {
        let cx = p.x + p.size / 2.0;
        let cy = p.buttons_y + 32.0;
        [(cx - 34.0 - 16.0 - 26.0, cy, 26.0), (cx, cy, 32.0), (cx + 34.0 + 16.0 + 26.0, cy, 26.0)]
    }

    fn tool_x(&self, i: usize) -> f32 { self.dips().0 - 18.0 - 7.0 * 36.0 + 18.0 + i as f32 * 36.0 }

    fn hit_test(&self, x: f32, y: f32) -> Hit {
        if self.tools > 0.05 {
            for i in 0..7 { if (x - self.tool_x(i)).powi(2) + (y - 29.0).powi(2) <= 225.0 { return Hit::Tool(i); } }
        }
        if !self.narrow() {
            let p = self.panel();
            for (i, (cx, cy, r)) in self.player_buttons(&p).into_iter().enumerate() {
                if (x - cx).powi(2) + (y - cy).powi(2) <= r * r { return Hit::Player(i); }
            }
            if x >= p.x && x <= p.x + p.size && y >= p.track_y - 6.0 && y <= p.track_y + 12.0 { return Hit::Track; }
        }
        let (px, pw) = self.page();
        if x >= px && x <= px + pw && let Some(i) = self.hit_block(y) { return Hit::Line(i); }
        Hit::None
    }

    fn hit_block(&self, y: f32) -> Option<usize> {
        self.blocks.iter().position(|b| b.line.is_some() && y >= b.y - self.font * 0.3 && y <= b.y + b.height + self.font * 0.3)
    }

    fn set_lyrics(&mut self, rows: Rc<Vec<Row>>, synced: bool, duration: i64, empty: Option<String>) {
        self.rows = rows;
        self.synced = synced;
        self.duration = duration;
        self.empty = empty;
        self.blocks.clear();
        self.layout_key = (0, 0, 0);
        self.active = -1;
        self.user_until = None;
        self.snap = true;
    }

    fn layout(&mut self, g: &Gfx, ctx1: &ID2D1DeviceContext1, s: &AppSettings) -> Result<()> {
        let (_, pw) = self.page();
        let key = (pw.to_bits(), self.font.to_bits(), scale(self.hwnd).to_bits());
        if key == self.layout_key && !self.blocks.is_empty() { return Ok(()); }
        self.layout_key = key;
        let width = pw - self.pad() * 2.0;
        let f = self.font;
        let gap = f * 0.95;
        let m = motion(s.lyrics_motion);
        let tol = 0.25 / scale(self.hwnd);
        let mut blocks = Vec::new();
        let mut y = 0.0;
        let rows = self.rows.clone();
        let show_backing = s.show_backing_vocals;
        for (i, l) in rows.iter().enumerate() {
            // A long instrumental gap before the line gets its own row of dots.
            let prev_end = if i == 0 { 0 } else { end_of(&rows[i - 1]) };
            if self.synced && l.main.start - prev_end > 6000 && (i > 0 || l.main.start > 6000) {
                blocks.push(Block { line: None, brk: (prev_end, l.main.start), top: y, height: f * 1.1, y: 0.0, scale: 0.96, opacity: 0.35, main: None, sub: None, backing: None, trans: None });
                y += f * 1.1 + gap;
            }
            let tr = l.main.align == LineAlign::Trailing;
            let bt = |line: &LyricLine, size: f32, bold: bool| build_text(g, ctx1, &self.round, line, size, bold, width, tr, m.glow, f, tol);
            let main = bt(&l.main, f, true)?;
            let mut h = main.height;
            let sub = l.sub.as_ref().map(|x| bt(x, f * 0.52, false)).transpose()?;
            if let Some(t) = &sub { h += t.height + f * 0.12; }
            let backing = l.backing.as_ref().filter(|_| show_backing).map(|x| bt(x, f * 0.62, false)).transpose()?;
            if let Some(t) = &backing { h += t.height + f * 0.12; }
            let trans = l.translation.as_ref().filter(|t| !t.is_empty()).map(|x| bt(&plain(x), f * 0.5, false)).transpose()?;
            if let Some(t) = &trans { h += t.height + f * 0.12; }
            blocks.push(Block { line: Some(i), brk: (0, 0), top: y, height: h, y: 0.0, scale: 0.96, opacity: 0.35, main: Some(main), sub, backing, trans });
            y += h + gap;
        }
        // Blocks that survive a re-layout (a resize) keep their animation state.
        if blocks.len() == self.blocks.len() {
            for (n, o) in blocks.iter_mut().zip(&self.blocks) { n.y = o.y + (n.top - o.top); n.opacity = o.opacity; n.scale = o.scale; }
        } else {
            for b in &mut blocks { b.y = b.top - self.scroll; }
        }
        self.blocks = blocks;
        Ok(())
    }

    fn active_block(&self, t: i64) -> i64 {
        if !self.synced { return -1; }
        let mut idx = -1;
        for (i, b) in self.blocks.iter().enumerate() {
            let start = match b.line { Some(l) => self.rows[l].main.start, None => b.brk.0 + 400 };
            if start <= t { idx = i as i64; } else { break; }
        }
        idx
    }

    fn load_cover(&mut self, bytes: Option<&[u8]>) {
        self.cover = None;
        self.blurred = None;
        let (Some(bytes), Some(wic)) = (bytes, &self.wic) else { return };
        let r = (|| -> Result<ID2D1Bitmap1> {
            unsafe {
                let stream = wic.CreateStream()?;
                stream.InitializeFromMemory(bytes)?;
                let dec = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
                let frame = dec.GetFrame(0)?;
                let conv = wic.CreateFormatConverter()?;
                conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
                self.surf.ctx.CreateBitmapFromWicBitmap(&conv, None)
            }
        })();
        match r { Ok(b) => self.cover = Some(b), Err(e) => crate::core::infra::log(&format!("cover: {e}")) }
    }

    /// The cover, filling the window and blurred, at a third of its size: drawn once, then only moved.
    fn backdrop(&mut self) -> Result<Option<ID2D1Bitmap1>> {
        let Some(cover) = self.cover.clone() else { return Ok(None) };
        let (w, h) = ((self.surf.w as f32 * 0.35).max(8.0) as u32, (self.surf.h as f32 * 0.35).max(8.0) as u32);
        if let Some((b, bw, bh)) = &self.blurred && (*bw as f32 - w as f32).abs() < w as f32 * 0.2 && (*bh as f32 - h as f32).abs() < h as f32 * 0.2 { return Ok(Some(b.clone())); }
        let ctx = &self.surf.ctx;
        unsafe {
            let size = D2D_SIZE_U { width: w, height: h };
            let small = ctx.CreateBitmap(size, None, 0, &bitmap_props(false))?;
            let out = ctx.CreateBitmap(size, None, 0, &bitmap_props(false))?;
            let target = ctx.GetTarget()?;
            ctx.SetTarget(&small);
            ctx.BeginDraw();
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.Clear(Some(&C::default()));
            ctx.DrawBitmap(&cover, Some(&fill_rect(&cover, w as f32, h as f32)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            ctx.EndDraw(None, None)?;
            let fx = ctx.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            fx.SetInput(0, &small, true);
            fx.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(110.0f32 / 3.0 * 0.35).to_le_bytes())?;
            fx.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_BORDER_MODE_HARD.0.to_le_bytes())?;
            ctx.SetTarget(&out);
            ctx.BeginDraw();
            ctx.Clear(Some(&C::default()));
            ctx.DrawImage(&fx.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            ctx.EndDraw(None, None)?;
            ctx.SetTarget(&target);
            self.blurred = Some((out.clone(), w, h));
            Ok(Some(out))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(&mut self, g: &Gfx, t: i64, playing: bool, s: &AppSettings, track: Option<&super::media::Track>, position: i64) -> Result<()> {
        let sc = scale(self.hwnd);
        let (w, h) = self.dips();
        let ctx = self.surf.ctx.clone();
        let ctx1: ID2D1DeviceContext1 = ctx.cast()?;
        let m = motion(s.lyrics_motion);
        let now = Instant::now();
        let mut dt = now.duration_since(self.last).as_secs_f32().clamp(0.0, 0.1);
        self.last = now;
        let black = s.lyrics_background == LyricsBackground::Black;
        if playing && !black { self.drift += dt as f64; }
        // Buttons fade out after three seconds without the mouse moving.
        let idle = s.lyrics_auto_hide_tools && now.duration_since(self.moved_at) > Duration::from_secs(3) && !matches!(self.hit, Hit::Tool(_));
        self.tools_goal = if idle { 0.0 } else { 1.0 };
        let step = dt * 1000.0 / if self.tools_goal > self.tools { 150.0 } else { 600.0 };
        self.tools = if self.tools < self.tools_goal { (self.tools + step).min(1.0) } else { (self.tools - step).max(0.0) };
        let backdrop = if black { None } else { self.backdrop()? };
        if !self.rows.is_empty() { self.layout(g, &ctx1, s)?; }
        let (px, pw) = self.page();
        let mut moving = self.tools != self.tools_goal;

        unsafe {
            ctx.BeginDraw();
            let base = Matrix3x2::scale(sc, sc);
            ctx.SetTransform(&base);
            ctx.Clear(Some(&color("#0B0B10")));
            // ---- background
            if black {
                ctx.FillRectangle(&rect(0.0, 0.0, w, h), &brush(&ctx, color("#050506"))?);
            } else {
                if let Some(b) = &backdrop {
                    let tri = |period: f64, a: f64, b: f64| { let ph = (self.drift / period) % 2.0; let p = if ph <= 1.0 { ph } else { 2.0 - ph }; a + (b - a) * (1.0 - (std::f64::consts::PI * p).cos()) / 2.0 };
                    let k = tri(28.0, 1.5, 1.75) as f32;
                    let angle = tri(40.0, -6.0, 6.0) as f32;
                    let c = Vector2 { X: w / 2.0, Y: h / 2.0 };
                    ctx.SetTransform(&(Matrix3x2::scale_around(k, k, c) * Matrix3x2::rotation_around(angle, c) * base));
                    ctx.DrawBitmap(b, Some(&rect(0.0, 0.0, w, h)), 0.85, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                    ctx.SetTransform(&base);
                } else {
                    let g1 = gradient(&ctx, &[(0.0, "#FF3B1F4F"), (0.55, "#FF7A1F4F"), (1.0, "#FF2A1830")], (0.0, 0.0), (w, h))?;
                    ctx.FillRectangle(&rect(0.0, 0.0, w, h), &g1);
                }
                let g2 = gradient(&ctx, &[(0.0, "#8C000000"), (1.0, "#B8000000")], (0.0, 0.0), (0.0, h))?;
                ctx.FillRectangle(&rect(0.0, 0.0, w, h), &g2);
            }

            // ---- the player
            if !self.narrow() { self.draw_panel(g, &ctx, s, track, position, playing)?; }

            // ---- the lyrics page, faded at the top and bottom
            let mask = gradient(&ctx, &[(0.0, "#00000000"), (0.1, "#FF000000"), (0.86, "#FF000000"), (1.0, "#00000000")], (0.0, 0.0), (0.0, h))?;
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: rect(px, 0.0, px + pw, h),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(Some(mask)),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            ctx.PushLayer(&params, None);
            let mut params = params;
            ctx.PushAxisAlignedClip(&rect(px, 0.0, px + pw, h), D2D1_ANTIALIAS_MODE_ALIASED);
            if self.rows.is_empty() {
                if let Some(e) = &self.empty {
                    let f = g.format(FAMILY, self.font * 0.8, true)?;
                    let l = g.layout(e, &f, pw - self.pad() * 2.0, true)?;
                    ctx.DrawTextLayout(gfx::pt(px + self.pad(), h * 0.38), &l, &brush(&ctx, color("#5AFFFFFF"))?, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            } else {
                moving |= self.draw_page(&ctx, &ctx1, base, t, &m, &mut dt);
            }
            ctx.PopAxisAlignedClip();
            ctx.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);

            // ---- tool buttons, top right
            if self.tools > 0.01 {
                let f = icon_format(g, 13.0)?;
                let pin = if s.lyrics_always_on_top { 1.0 } else { 0.6 };
                for (i, glyph) in TOOLS.iter().enumerate() {
                    let a = self.tools * if i == 4 { pin } else { 1.0 };
                    let fill = if self.pressed == Hit::Tool(i) && self.hit == Hit::Tool(i) { "#FFE5263B" } else if self.hit == Hit::Tool(i) { "#CC3A3A44" } else { "#99202024" };
                    let e = D2D1_ELLIPSE { point: gfx::pt(self.tool_x(i), 29.0), radiusX: 14.5, radiusY: 14.5 };
                    ctx.FillEllipse(&e, &brush(&ctx, fade(color(fill), a))?);
                    ctx.DrawEllipse(&e, &brush(&ctx, fade(color("#40FFFFFF"), a))?, 1.0, None);
                    let x = self.tool_x(i);
                    ctx.DrawText(&[*glyph], &f, &rect(x - 15.0, 14.0, x + 15.0, 44.0), &brush(&ctx, fade(color("#FFFFFFFF"), a))?, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
            ctx.EndDraw(None, None)?;
        }
        self.surf.present();
        self.settled = !moving;
        Ok(())
    }

    fn draw_panel(&self, g: &Gfx, ctx: &ID2D1DeviceContext, s: &AppSettings, track: Option<&super::media::Track>, position: i64, playing: bool) -> Result<()> {
        let p = self.panel();
        let sc = scale(self.hwnd);
        let _ = s;
        unsafe {
            let card = D2D1_ROUNDED_RECT { rect: rect(p.x, p.y, p.x + p.size, p.y + p.size), radiusX: 14.0, radiusY: 14.0 };
            // Soft shadow under the cover card (blur 40, 10 down, 45 %).
            for i in 0..12 {
                let k = i as f32 / 12.0;
                let grow = 20.0 * (1.0 - k);
                let r = D2D1_ROUNDED_RECT { rect: rect(p.x - grow, p.y + 10.0 - grow, p.x + p.size + grow, p.y + p.size + 10.0 + grow), radiusX: 14.0 + grow, radiusY: 14.0 + grow };
                ctx.FillRoundedRectangle(&r, &brush(ctx, with_alpha(color("#000000"), 0.45 / 12.0 * (0.3 + k)))?);
            }
            ctx.FillRoundedRectangle(&card, &brush(ctx, color("#33FFFFFF"))?);
            let ico = icon_format(g, 80.0)?;
            ctx.DrawText(&[0xE8D6], &ico, &card.rect, &brush(ctx, color("#55FFFFFF"))?, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            if let Some(c) = &self.cover {
                let bb = ctx.CreateBitmapBrush(c, None, None)?;
                let z = c.GetPixelSize();
                let (cw, ch) = (z.width as f32, z.height as f32);
                let k = (p.size / cw).max(p.size / ch);
                let (ox, oy) = (p.x + (p.size - cw * k) / 2.0, p.y + (p.size - ch * k) / 2.0);
                bb.SetTransform(&(Matrix3x2::scale(k, k) * Matrix3x2::translation(ox, oy)));
                bb.SetInterpolationMode1(D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
                ctx.FillRoundedRectangle(&card, &bb);
            }
            let _ = sc;
            let (title, artist) = match track { Some(t) => (t.title.as_str(), t.artist.as_str()), None => ("Nothing playing", "Play a song in Spotify or another player") };
            let text = |s: &str, size: f32, bold: bool, wrap: bool, x: f32, y: f32, wd: f32, c: &str, right: bool| -> Result<()> {
                let f = g.dwrite.CreateTextFormat(w!("Segoe UI"), None, if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL }, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
                if right { f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?; }
                let l = g.layout(s, &f, wd, wrap)?;
                if !wrap {
                    let sign = g.dwrite.CreateEllipsisTrimmingSign(&f)?;
                    l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
                }
                ctx.DrawTextLayout(gfx::pt(x, y), &l, &brush(ctx, color(c))?, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                Ok(())
            };
            text(title, 24.0, true, false, p.x, p.title_y, p.size, "#FFFFFFFF", false)?;
            text(artist, 18.0, false, false, p.x, p.artist_y, p.size, "#B3FFFFFF", false)?;
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(p.x, p.track_y, p.x + p.size, p.track_y + 6.0), radiusX: 3.0, radiusY: 3.0 }, &brush(ctx, color("#40FFFFFF"))?);
            let dur = track.map(|t| t.seconds as i64 * 1000).unwrap_or(0);
            if dur > 0 {
                let f = (position as f32 / dur as f32).clamp(0.0, 1.0);
                if f > 0.0 { ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(p.x, p.track_y, p.x + p.size * f, p.track_y + 6.0), radiusX: 3.0, radiusY: 3.0 }, &brush(ctx, color("#E6FFFFFF"))?); }
                text(&clock(position), 12.0, false, false, p.x, p.times_y, p.size, "#99FFFFFF", false)?;
                text(&format!("-{}", clock(dur - position)), 12.0, false, false, p.x, p.times_y, p.size, "#99FFFFFF", true)?;
            }
            for (i, (cx, cy, r)) in self.player_buttons(&p).into_iter().enumerate() {
                if self.hit == Hit::Player(i) {
                    let c = if self.pressed == Hit::Player(i) { "#40FFFFFF" } else { "#26FFFFFF" };
                    ctx.FillEllipse(&D2D1_ELLIPSE { point: gfx::pt(cx, cy), radiusX: r, radiusY: r }, &brush(ctx, color(c))?);
                }
                let glyph = if i == 1 { if playing { 0xE769 } else { 0xE768 } } else { PLAYER[i] };
                let f = icon_format(g, if i == 1 { 30.0 } else { 22.0 })?;
                ctx.DrawText(&[glyph], &f, &rect(cx - r, cy - r, cx + r, cy + r), &brush(ctx, color("#FFFFFFFF"))?, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            if !self.credit.is_empty() { text(&self.credit, 11.0, false, true, p.x, p.credit_y, p.size, "#80FFFFFF", false)?; }
        }
        Ok(())
    }

    /// Moves and draws every block; returns whether anything is still moving.
    fn draw_page(&mut self, ctx: &ID2D1DeviceContext, ctx1: &ID2D1DeviceContext1, base: Matrix3x2, t: i64, m: &Motion, dt: &mut f32) -> bool {
        let (_, h) = self.dips();
        let (px, pw) = self.page();
        self.active = self.active_block(t);
        let now = Instant::now();
        let user = self.user_until.is_some_and(|u| now < u);
        let anchor = h * 0.32;
        let target = if user { self.user_scroll } else if self.active >= 0 { self.blocks[self.active as usize].top - anchor } else { -anchor };
        if self.snap && h > 0.0 {
            // First frame for these lyrics: start where the song is, with every line already in place.
            self.scroll = target;
            for b in &mut self.blocks { b.y = b.top - self.scroll; }
            self.snap = false;
            *dt = 1.0;
        }
        let dt = *dt as f64;
        self.scroll += (target - self.scroll) * (1.0 - (-dt * m.scroll).exp()) as f32;
        let mut moving = (target - self.scroll).abs() > 0.5;
        let pad = self.pad();
        let f = self.font;
        // Every line beyond the eighth neighbour uses the same stagger.
        let k = (1.0 - (-dt * 10.0).exp()) as f32;
        let steps: [f32; 9] = if user {
            // The wheel target already eases through self.scroll.
            [(1.0 - (-dt * 36.0).exp()) as f32; 9]
        } else {
            std::array::from_fn(|d| {
                let rate = m.scroll * 0.83 / (1.0 + d as f64 * m.stagger);
                (1.0 - (-dt * rate).exp()) as f32
            })
        };
        for i in 0..self.blocks.len() {
            let dist = if self.active < 0 { 0 } else { i.abs_diff(self.active as usize) };
            let scroll = self.scroll;
            let b = &mut self.blocks[i];
            let goal_y = b.top - scroll;
            b.y += (goal_y - b.y) * steps[dist.min(8)];
            let is_active = i as i64 == self.active;
            let goal_o = if !self.synced { 0.85 } else if is_active { 1.0 } else if self.hover == Some(i) { 0.75 } else if user { 0.6 } else { m.dim as f32 };
            let goal_s = if is_active || !self.synced { 1.0 } else { 0.965 };
            b.opacity += (goal_o - b.opacity) * k;
            b.scale += (goal_s - b.scale) * k;
            moving |= (goal_y - b.y).abs() > 0.5 || (goal_o - b.opacity).abs() > 0.004 || (goal_s - b.scale).abs() > 0.0005;
            if b.y + b.height < -f * 2.0 || b.y > h + f { continue; }
            let trailing = b.line.is_some_and(|l| self.rows[l].main.align == LineAlign::Trailing);
            let origin_x = if trailing { pw - pad } else { pad };
            let xf = Matrix3x2::scale_around(b.scale, b.scale, Vector2 { X: origin_x, Y: b.y }) * Matrix3x2::translation(px, 0.0) * base;
            let _ = self.draw_block(ctx, ctx1, i, is_active, t, m, xf, pad);
        }
        moving
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_block(&self, ctx: &ID2D1DeviceContext, ctx1: &ID2D1DeviceContext1, i: usize, active: bool, t: i64, m: &Motion, xf: Matrix3x2, pad: f32) -> Result<()> {
        let b = &self.blocks[i];
        let o = b.opacity;
        let f = self.font;
        let dim = fade(color("#5AFFFFFF"), o);
        let bright = fade(color("#FFFFFFFF"), o);
        let sub_dim = fade(color("#48FFFFFF"), o);
        if b.line.is_none() {
            // Dots for an instrumental break.
            let span = (b.brk.1 - b.brk.0).max(1) as f32;
            let prog = ((t - b.brk.0) as f32 / span).clamp(0.0, 1.0);
            let live = t >= b.brk.0 && t < b.brk.1;
            let r = f * 0.17;
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.as_millis() % 86_400_000) as f64 / 1000.0).unwrap_or(0.0);
            let breathe = if live { 1.0 + 0.15 * (secs * std::f64::consts::PI * 1.5).sin() as f32 } else { 1.0 };
            unsafe {
                ctx.SetTransform(&xf);
                for k in 0..3 {
                    let fill = if live { (prog * 3.0 - k as f32).clamp(0.0, 1.0) } else { 0.0 };
                    let c = C { r: 1.0, g: 1.0, b: 1.0, a: (90.0 + 165.0 * fill) / 255.0 * o };
                    let e = D2D1_ELLIPSE { point: gfx::pt(pad + r + k as f32 * r * 3.2, b.y + f * 0.55), radiusX: r * breathe, radiusY: r * breathe };
                    ctx.FillEllipse(&e, &brush(ctx, c)?);
                }
            }
            return Ok(());
        }
        let mut y = b.y;
        let gap = f * 0.12;
        if let Some(tx) = &b.main { y += self.draw_text(ctx, ctx1, tx, xf, pad, y, active, t, dim, bright, m, o)?; }
        if let Some(tx) = &b.sub { y += gap + self.draw_text(ctx, ctx1, tx, xf, pad, y + gap, active, t, sub_dim, bright, m, o)?; }
        if let Some(tx) = &b.backing { y += gap + self.draw_text(ctx, ctx1, tx, xf, pad, y + gap, active, t, sub_dim, bright, m, o)?; }
        if let Some(tx) = &b.trans && app().settings.read().unwrap().show_translation { self.draw_text(ctx, ctx1, tx, xf, pad, y + gap, false, t, sub_dim, sub_dim, m, o)?; }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(&self, ctx: &ID2D1DeviceContext, ctx1: &ID2D1DeviceContext1, text: &Text, xf: Matrix3x2, x: f32, y: f32, active: bool, t: i64, dim: C, bright: C, m: &Motion, o: f32) -> Result<f32> {
        let at = |dy: f32| unsafe { ctx.SetTransform(&(Matrix3x2::translation(x, y - dy) * xf)); };
        // Text is drawn straight from its layout (DirectWrite caches the glyphs); the glow is soft copies around it.
        let fill_with = |b: &ID2D1Brush| unsafe { ctx.DrawTextLayout(gfx::pt(0.0, 0.0), &text.layout, b, D2D1_DRAW_TEXT_OPTIONS_NONE) };
        let glow_with = |b: &ID2D1Brush| unsafe {
            let r = text.glow_w * 0.5;
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                ctx.DrawTextLayout(gfx::pt(r * a.cos(), r * a.sin()), &text.layout, b, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        };
        let text_glow = (text.glow_w > 0.0).then_some(());
        let _ = ctx1;
        unsafe {
            at(0.0);
            if !active || !self.synced {
                fill_with(&brush(ctx, if active || !self.synced { bright } else { dim })?);
            } else if m.lift > 0.0 || m.glow > 0.0 {
                let lift = m.lift as f32 * self.font / 36.0;
                let glow_c = C { r: 1.0, g: 1.0, b: 1.0, a: (40.0 * m.glow as f32).clamp(0.0, 255.0) / 255.0 * o };
                let n = text.words.len();
                for (i, wd) in text.words.iter().enumerate() {
                    let f = if t <= wd.start { 0.0 } else if t >= wd.end { 1.0 } else { (t - wd.start) as f32 / (wd.end - wd.start).max(1) as f32 };
                    let rise = lift * (1.0 - (1.0 - f).powi(3));
                    at(rise);
                    let filled = f * wd.width;
                    let mut before = 0.0;
                    for (ri, r) in wd.rows.iter().enumerate() {
                        let rw = r.right - r.left;
                        let fr = if rw <= 0.0 { if f >= 1.0 { 1.0 } else { 0.0 } } else { ((filled - before) / rw).clamp(0.0, 1.0) };
                        before += rw;
                        // This word's own slice of the row: halfway into the gaps beside it.
                        let left = if i == 0 || ri > 0 { r.left - self.font } else { neighbour_mid(&text.words[i - 1], r, true) };
                        let right = if i + 1 >= n || ri + 1 < wd.rows.len() { r.right + self.font } else { neighbour_mid(&text.words[i + 1], r, false) };
                        // A neighbour that sits further along than the gap (a joined syllable) still bounds this slice.
                        let right = text.words.get(i + 1).and_then(|nx| nx.rows.iter().find(|o| o.top <= (r.top + r.bottom) / 2.0 && (r.top + r.bottom) / 2.0 <= o.bottom && o.left >= r.left)).map_or(right, |o| right.min(o.left.max(r.right)));
                        ctx.PushAxisAlignedClip(&rect(left, r.top - self.font * 0.15, right, r.bottom + self.font * 0.1), D2D1_ANTIALIAS_MODE_ALIASED);
                        if f < 1.0 { fill_with(&brush(ctx, dim)?); }
                        if fr >= 1.0 {
                            if text_glow.is_some() { glow_with(&brush(ctx, with_a(glow_c, 0.35))?); }
                            fill_with(&brush(ctx, bright)?);
                        } else if fr > 0.0 {
                            let (a, b) = edge(r, fr);
                            if text_glow.is_some() { glow_with(&grad(ctx, with_a(glow_c, 0.35), a, b)?); }
                            fill_with(&grad(ctx, bright, a, b)?);
                        }
                        ctx.PopAxisAlignedClip();
                    }
                }
            } else {
                fill_with(&brush(ctx, dim)?);
                for wd in &text.words {
                    if t <= wd.start { continue; }
                    let f = if t >= wd.end { 1.0 } else { (t - wd.start) as f32 / (wd.end - wd.start).max(1) as f32 };
                    let filled = f * wd.width;
                    let mut before = 0.0;
                    for r in &wd.rows {
                        let rw = r.right - r.left;
                        let fr = if rw <= 0.0 { if f >= 1.0 { 1.0 } else { 0.0 } } else { ((filled - before) / rw).clamp(0.0, 1.0) };
                        before += rw;
                        if fr <= 0.0 { continue; }
                        ctx.PushAxisAlignedClip(&rect(r.left - 2.0, r.top - 4.0, r.right + 2.0, r.bottom + 4.0), D2D1_ANTIALIAS_MODE_ALIASED);
                        let b = if fr >= 1.0 { brush(ctx, bright)? } else { let (a, b) = edge(r, fr); grad(ctx, bright, a, b)? };
                        fill_with(&b);
                        ctx.PopAxisAlignedClip();
                    }
                }
            }
        }
        Ok(text.height)
    }
}

/// Where a word's slice of the row meets its neighbour's on the same row.
fn neighbour_mid(other: &Word, r: &D2D_RECT_F, before: bool) -> f32 {
    // Same row: the rects overlap vertically (their tops can differ a few pixels with mixed fonts).
    let mid = (r.top + r.bottom) / 2.0;
    let same = other.rows.iter().find(|o| o.top <= mid && mid <= o.bottom);
    // Never reach past the neighbour itself, or this word's colour would paint over the next words.
    match (same, before) {
        (Some(o), true) => (o.right + r.left) / 2.0,
        (Some(o), false) => (r.right + o.left) / 2.0,
        (None, true) => r.left - (r.bottom - r.top) * 0.3,
        (None, false) => r.right + (r.bottom - r.top) * 0.3,
    }
}

/// The soft edge of a partly sung row (opaque until a, gone by b).
fn edge(r: &D2D_RECT_F, f: f32) -> (f32, f32) {
    let w = r.right - r.left;
    let e = 14.0f32.min(w * 0.4);
    // The soft edge trails the sweep point, so the sweep runs to right + e: the last letter is
    // fully lit by the time the word ends instead of snapping from half lit.
    let p = r.left + (w + e) * f;
    (p - e, p + 0.1)
}

fn grad(ctx: &ID2D1DeviceContext, c: C, a: f32, b: f32) -> Result<ID2D1Brush> {
    unsafe {
        let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: c }, D2D1_GRADIENT_STOP { position: 1.0, color: with_alpha(c, 0.0) }];
        let coll = ctx.CreateGradientStopCollection(&stops, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: gfx::pt(a, 0.0), endPoint: gfx::pt(b.max(a + 0.01), 0.0) };
        Ok(ctx.CreateLinearGradientBrush(&props, None, &coll)?.cast()?)
    }
}

fn gradient(ctx: &ID2D1DeviceContext, stops: &[(f32, &str)], from: (f32, f32), to: (f32, f32)) -> Result<ID2D1Brush> {
    unsafe {
        let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(p, c)| D2D1_GRADIENT_STOP { position: p, color: color(c) }).collect();
        let coll = ctx.CreateGradientStopCollection(&st, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: gfx::pt(from.0, from.1), endPoint: gfx::pt(to.0, to.1) };
        Ok(ctx.CreateLinearGradientBrush(&props, None, &coll)?.cast()?)
    }
}

fn icon_format(g: &Gfx, size: f32) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = g.dwrite.CreateTextFormat(w!("Segoe Fluent Icons"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        Ok(f)
    }
}

/// UniformToFill: the rectangle a bitmap is drawn into so it covers w x h.
fn fill_rect(b: &ID2D1Bitmap1, w: f32, h: f32) -> D2D_RECT_F {
    let z = unsafe { b.GetPixelSize() };
    let (bw, bh) = (z.width.max(1) as f32, z.height.max(1) as f32);
    let k = (w / bw).max(h / bh);
    let (dw, dh) = (bw * k, bh * k);
    rect((w - dw) / 2.0, (h - dh) / 2.0, (w + dw) / 2.0, (h + dh) / 2.0)
}

fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn end_of(r: &Row) -> i64 { r.main.end.max(r.backing.as_ref().map(|b| b.end).unwrap_or(0)) }

pub fn tick() {
    let a = app();
    let s = a.settings.read().unwrap().clone();
    let (t, playing) = a.lyric_time();
    let (track, cover, cover_version, position) = {
        let n = a.media.lock().unwrap();
        (n.track.clone(), n.cover.clone(), n.cover_version, n.position_ms())
    };
    WIN.with(|wn| {
        let mut wn = wn.borrow_mut();
        let Some(w) = wn.as_mut() else { return };
        if !w.visible { return; }
        let title = match &track { Some(tr) => format!("{} \u{B7} {} - Lyrics", tr.title, tr.artist), None => "Lyrics - LycRomanise".into() };
        if title != w.caption {
            unsafe { let _ = SetWindowTextW(w.hwnd, &HSTRING::from(title.as_str())); }
            w.caption = title;
        }
        if cover_version != w.cover_version {
            w.cover_version = cover_version;
            w.load_cover(cover.as_deref().map(|v| v.as_slice()));
        }
        let update = a.shown.lock().unwrap().change_since(w.version, |r| {
            (r.timing, r.instrumental && r.lines.is_empty(), r.lines.is_empty(), r.provider.clone(), r.credit_required)
        });
        if let Some((version, rows, loading, result)) = update {
            w.version = version;
            crate::core::infra::log(&format!("lyrics window: v{version} loading={loading} rows={}", rows.len()));
            let empty = if track.is_none() { Some("Play a song to see its lyrics here.".to_string()) }
                else if loading || result.is_none() && rows.is_empty() && loading { Some("Looking for lyrics\u{2026}".into()) }
                else { match &result {
                    None => Some("No lyrics found for this song. Use \"Choose lyrics\" at the top right to try every source, or import a file.".into()),
                    Some((_, true, _, _, _)) => Some("\u{266A}  Instrumental".into()),
                    Some((_, _, true, _, _)) => Some("No lyrics found for this song. Use \"Choose lyrics\" at the top right to try every source, or import a file.".into()),
                    _ => None,
                } };
            w.credit = match &result {
                Some((timing, _, false, provider, required)) if s.show_source_credit() || *required =>
                    format!("Lyrics: {provider}{}", match timing { Timing::Word => " \u{B7} word synced", Timing::Line => " \u{B7} line synced", Timing::None => " \u{B7} not synced" }),
                _ => String::new(),
            };
            let synced = result.as_ref().is_none_or(|r| r.0 != Timing::None);
            let dur = track.as_ref().map(|tr| tr.seconds as i64 * 1000).unwrap_or(0);
            w.set_lyrics(Rc::new(rows), synced, dur, empty);
        }
        let q = std::time::Instant::now();
        let r = GFX.with(|g| w.frame(g.borrow().as_ref().unwrap(), t, playing, &s, track.as_ref(), position));
        if std::env::var_os("LYC_TRACE").is_some() { crate::core::infra::log(&format!("lyrics frame={}", q.elapsed().as_micros())); }
        if let Err(e) = r {
            crate::core::infra::log(&format!("lyrics draw: {e}"));
            if gfx::target_was_lost(&e) {
                match w.surf.recover_target() {
                    Ok(()) => {
                        w.blurred = None;
                        w.cover = None;
                        w.cover_version = u64::MAX;
                        w.settled = false;
                        crate::core::infra::log("lyrics render target recovered");
                    }
                    Err(recover) => crate::core::infra::log(&format!("lyrics target recovery: {recover}")),
                }
            }
        }
    });
}

fn save_place(hwnd: HWND) {
    unsafe {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = GetWindowPlacement(hwnd, &mut wp);
        let r = wp.rcNormalPosition;
        let sc = scale(hwnd) as f64;
        let font = WIN.with(|w| w.borrow().as_ref().map(|w| w.font));
        let mut s = app().settings.write().unwrap();
        s.lyrics_left = Some(r.left as f64 / sc);
        s.lyrics_top = Some(r.top as f64 / sc);
        s.lyrics_width = (r.right - r.left) as f64 / sc;
        s.lyrics_height = (r.bottom - r.top) as f64 / sc;
        if wp.showCmd != SW_SHOWMINIMIZED.0 as u32 { s.lyrics_maximized = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32; }
        if let Some(f) = font { s.lyrics_font_size = f as f64; }
        s.save();
    }
}

fn set_font(delta: f32) {
    WIN.with(|w| if let Some(w) = w.borrow_mut().as_mut() { w.font = (w.font + delta).clamp(18.0, 80.0); w.layout_key = (0, 0, 0); w.settled = false; });
    let h = WIN.with(|w| w.borrow().as_ref().map(|w| w.hwnd));
    if let Some(h) = h { save_place(h); }
    super::strip::tick();
}

fn copy_lyrics(hwnd: HWND) {
    let a = app();
    let lines: Vec<String> = a.shown.lock().unwrap().result.as_ref().map(|r| r.lines.iter().map(|l| l.text()).collect()).unwrap_or_default();
    if lines.is_empty() { return; }
    let head = a.media.lock().unwrap().track.as_ref().map(|t| format!("{} - {}\n\n", t.artist, t.title)).unwrap_or_default();
    clipboard(Some(hwnd), &format!("{head}{}", lines.join("\n")));
}

/// Puts text on the clipboard.
pub fn clipboard(hwnd: Option<HWND>, text: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let text: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(hwnd).is_err() { return; }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(mem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn toggle_panel() {
    let hidden = WIN.with(|w| w.borrow_mut().as_mut().map(|w| { w.panel_hidden = !w.panel_hidden; w.layout_key = (0, 0, 0); w.settled = false; w.panel_hidden }));
    if let Some(h) = hidden { let mut s = app().settings.write().unwrap(); s.lyrics_panel_hidden = h; s.save(); }
    super::strip::tick();
}

fn toggle_pin(hwnd: HWND) {
    let on = { let mut s = app().settings.write().unwrap(); s.lyrics_always_on_top = !s.lyrics_always_on_top; s.save(); s.lyrics_always_on_top };
    unsafe { let _ = SetWindowPos(hwnd, Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    super::strip::tick();
}

fn click(hwnd: HWND, hit: Hit, x: f32) {
    match hit {
        Hit::Tool(0) => set_font(-3.0),
        Hit::Tool(1) => set_font(3.0),
        Hit::Tool(2) => copy_lyrics(hwnd),
        Hit::Tool(3) => super::picker::open(),
        Hit::Tool(4) => toggle_pin(hwnd),
        Hit::Tool(5) => toggle_panel(),
        Hit::Tool(6) => super::settings_ui::open(),
        Hit::Player(0) => super::media::skip(false),
        Hit::Player(1) => super::media::toggle_play(),
        Hit::Player(2) => super::media::skip(true),
        Hit::Track => {
            let dur = app().media.lock().unwrap().track.as_ref().map(|t| t.seconds as i64 * 1000).unwrap_or(0);
            let px = WIN.with(|w| w.borrow().as_ref().map(|w| { let p = w.panel(); (x - p.x) / p.size }));
            if dur > 0 && let Some(f) = px { super::media::seek((dur as f32 * f.clamp(0.0, 1.0)) as i64); }
        }
        Hit::Line(i) => {
            let start = WIN.with(|w| w.borrow().as_ref().and_then(|w| if w.synced { w.blocks.get(i).and_then(|b| b.line).map(|l| w.rows[l].main.start) } else { None }));
            if let Some(ms) = start {
                let offset = app().lyric_time().0 - app().media.lock().unwrap().position_ms();
                super::media::seek((ms - offset).max(0));
                WIN.with(|w| if let Some(w) = w.borrow_mut().as_mut() { w.user_until = None; w.settled = false; });
            }
        }
        _ => {}
    }
}

fn mouse(hwnd: HWND, lp: LPARAM) -> (f32, f32) {
    let sc = scale(hwnd);
    ((lp.0 & 0xFFFF) as u16 as i16 as f32 / sc, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as f32 / sc)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let sc = scale(hwnd);
            let mi = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            mi.ptMinTrackSize = POINT { x: (520.0 * sc) as i32, y: (420.0 * sc) as i32 };
            LRESULT(0)
        }
        WM_SIZE => {
            let (w, h) = ((lp.0 & 0xFFFF) as u32, ((lp.0 >> 16) & 0xFFFF) as u32);
            WIN.with(|wn| if let Some(win) = wn.borrow_mut().as_mut() { let _ = win.surf.resize(w, h); win.settled = false; });
            tick();
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = Default::default();
            unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps); let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps); }
            tick();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let (x, y) = mouse(hwnd, lp);
            let mut tme = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT { cbSize: std::mem::size_of::<windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>() as u32, dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme); }
            WIN.with(|wn| if let Some(w) = wn.borrow_mut().as_mut() {
                w.moved_at = Instant::now();
                w.hit = w.hit_test(x, y);
                w.hover = if let Hit::Line(i) = w.hit { Some(i) } else { None };
                w.settled = false;
            });
            super::strip::tick();
            LRESULT(0)
        }
        0x02A3 /* WM_MOUSELEAVE */ => {
            WIN.with(|wn| if let Some(w) = wn.borrow_mut().as_mut() { w.hit = Hit::None; w.hover = None; w.settled = false; });
            super::strip::tick();
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lp.0 & 0xFFFF) as u32 == HTCLIENT {
                let (hit, hidden, synced) = WIN.with(|w| w.borrow().as_ref().map(|w| (w.hit, w.tools < 0.01, w.synced))).unwrap_or((Hit::None, false, true));
                let hand = matches!(hit, Hit::Tool(_) | Hit::Player(_) | Hit::Track) || (matches!(hit, Hit::Line(_)) && synced);
                unsafe {
                    if hand { SetCursor(LoadCursorW(None, IDC_HAND).ok()); }
                    else if hidden { SetCursor(None); }
                    else { SetCursor(LoadCursorW(None, IDC_ARROW).ok()); }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as f32;
            WIN.with(|wn| if let Some(w) = wn.borrow_mut().as_mut() {
                let now = Instant::now();
                if w.user_until.is_none_or(|u| u < now) { w.user_scroll = w.scroll; }
                w.user_scroll -= delta * 0.9;
                let h = w.dips().1;
                let max = w.blocks.last().map(|b| b.top + b.height - h * 0.3).unwrap_or(0.0);
                w.user_scroll = w.user_scroll.clamp(-h * 0.3, max.max(0.0));
                w.user_until = Some(now + Duration::from_secs(if w.synced { 4 } else { 3600 }));
                w.settled = false;
            });
            super::strip::tick();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse(hwnd, lp);
            WIN.with(|wn| if let Some(w) = wn.borrow_mut().as_mut() { w.hit = w.hit_test(x, y); w.pressed = w.hit; w.settled = false; });
            unsafe { SetCapture(hwnd); }
            super::strip::tick();
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe { let _ = ReleaseCapture(); }
            let (x, y) = mouse(hwnd, lp);
            let (hit, pressed) = WIN.with(|wn| wn.borrow_mut().as_mut().map(|w| { let h = w.hit_test(x, y); let p = std::mem::replace(&mut w.pressed, Hit::None); w.settled = false; (h, p) })).unwrap_or((Hit::None, Hit::None));
            if hit == pressed { click(hwnd, hit, x); }
            super::strip::tick();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            match wp.0 as u16 {
                0x1B => unsafe {
                    if IsZoomed(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_RESTORE); } else { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                },
                0x20 => super::media::toggle_play(),
                0x53 if !ctrl => super::settings_ui::open(),
                0x7A => unsafe { let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); },
                0xBB | 0x6B if ctrl => set_font(2.0),
                0xBD | 0x6D if ctrl => set_font(-2.0),
                _ => {}
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => { save_place(hwnd); LRESULT(0) }
        WM_CLOSE => {
            save_place(hwnd);
            unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
            WIN.with(|wn| if let Some(win) = wn.borrow_mut().as_mut() { win.visible = false; });
            super::strip::tick();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn with_a(mut c: C, k: f32) -> C { c.a *= k; c }
