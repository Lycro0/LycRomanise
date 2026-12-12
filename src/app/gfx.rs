//! Direct2D on a D3D11 device, drawn into flip-model swap chains (DirectComposition for the see-through strip).
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{HSTRING, Interface, Result, w};

pub struct Gfx {
    pub factory: ID2D1Factory1,
    pub dwrite: IDWriteFactory,
    pub d3d: ID3D11Device,
    pub dxgi: IDXGIDevice,
    pub device: ID2D1Device,
    pub dxgi_factory: IDXGIFactory2,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let mut d3d = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            if D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).is_err() {
                // Software rendering for machines without a usable GPU driver.
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None)?;
            }
            let d3d = d3d.unwrap();
            let dxgi: IDXGIDevice = d3d.cast()?;
            // Two queued frames, so a busy GPU (a game) does not stall the UI thread in Present,
            // and a raised GPU priority so the lyrics are drawn ahead of the game's work.
            if let Ok(d1) = dxgi.cast::<IDXGIDevice1>() { let _ = d1.SetMaximumFrameLatency(2); }
            let pr = dxgi.SetGPUThreadPriority(7);
            if pr.is_err() { let _ = dxgi.SetGPUThreadPriority(2); }
            crate::core::infra::log(&format!("gpu priority 7: {pr:?}"));
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&dxgi)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let dxgi_factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            Ok(Gfx { factory, dwrite, d3d, dxgi, device, dxgi_factory })
        }
    }

    pub fn format(&self, family: &str, size: f32, bold: bool) -> Result<IDWriteTextFormat> {
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_SEMI_BOLD };
            let f = self.dwrite.CreateTextFormat(&HSTRING::from(family), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size.max(4.0), w!("en-us"))?;
            Ok(f)
        }
    }

    pub fn layout(&self, text: &str, format: &IDWriteTextFormat, max_w: f32, wrap: bool) -> Result<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let l = self.dwrite.CreateTextLayout(&wide, format, max_w.max(1.0), 10_000.0)?;
            if !wrap { l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?; }
            Ok(l)
        }
    }
}

pub fn metrics(l: &IDWriteTextLayout) -> DWRITE_TEXT_METRICS { let mut m = DWRITE_TEXT_METRICS::default(); unsafe { let _ = l.GetMetrics(&mut m); } m }

/// The boxes a run of UTF-16 text covers in a layout, one per visual line.
pub fn range_rects(l: &IDWriteTextLayout, start: u32, len: u32) -> Vec<D2D_RECT_F> {
    unsafe {
        let mut count = 0u32;
        let _ = l.HitTestTextRange(start, len, 0.0, 0.0, None, &mut count);
        if count == 0 { return Vec::new(); }
        let mut m = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        if l.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut m), &mut count).is_err() { return Vec::new(); }
        m.iter().take(count as usize).map(|h| D2D_RECT_F { left: h.left, top: h.top, right: h.left + h.width, bottom: h.top + h.height }).collect()
    }
}

pub fn color(hex: &str) -> D2D1_COLOR_F {
    let h = hex.trim().trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0xFFFFFF);
    let (a, rgb) = match h.len() { 8 => ((v >> 24) as f32 / 255.0, v & 0xFFFFFF), _ => (1.0, v) };
    D2D1_COLOR_F { r: ((rgb >> 16) & 255) as f32 / 255.0, g: ((rgb >> 8) & 255) as f32 / 255.0, b: (rgb & 255) as f32 / 255.0, a }
}

pub fn with_alpha(mut c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F { c.a *= a; c }

pub fn bitmap_props(target_only: bool) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: if target_only { D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW } else { D2D1_BITMAP_OPTIONS_TARGET },
        colorContext: ManuallyDrop::new(None),
    }
}

pub struct Surface {
    pub ctx: ID2D1DeviceContext,
    chain: IDXGISwapChain1,
    pub w: u32,
    pub h: u32,
    _comp: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
}

impl Surface {
    /// `see_through` gives a per-pixel alpha surface through DirectComposition; otherwise an opaque window surface.
    pub fn new(g: &Gfx, hwnd: HWND, w: u32, h: u32, see_through: bool) -> Result<Surface> {
        unsafe {
            let (w, h) = (w.max(1), h.max(1));
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 3,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: if see_through { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                ..Default::default()
            };
            let (chain, comp) = if see_through {
                let chain = g.dxgi_factory.CreateSwapChainForComposition(&g.d3d, &desc, None)?;
                let dev: IDCompositionDevice = DCompositionCreateDevice(&g.dxgi)?;
                let target = dev.CreateTargetForHwnd(hwnd, true)?;
                let vis = dev.CreateVisual()?;
                vis.SetContent(&chain)?;
                target.SetRoot(&vis)?;
                dev.Commit()?;
                (chain, Some((dev, target, vis)))
            } else {
                (g.dxgi_factory.CreateSwapChainForHwnd(&g.d3d, hwnd, &desc, None, None)?, None)
            };
            let ctx = g.device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let s = Surface { ctx, chain, w, h, _comp: comp };
            s.bind()?;
            Ok(s)
        }
    }

    fn bind(&self) -> Result<()> {
        unsafe {
            let surf: IDXGISurface = self.chain.GetBuffer(0)?;
            let bmp = self.ctx.CreateBitmapFromDxgiSurface(&surf, Some(&bitmap_props(true)))?;
            self.ctx.SetTarget(&bmp);
            Ok(())
        }
    }

    /// Rebind the swap-chain bitmap after Direct2D reports D2DERR_RECREATE_TARGET.
    /// Display changes and graphics-driver resets can invalidate this bitmap while
    /// leaving the D3D device and swap chain usable.
    pub fn recover_target(&self) -> Result<()> {
        unsafe { self.ctx.SetTarget(None); }
        self.bind()
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.w, self.h) { return Ok(()); }
        unsafe {
            self.ctx.SetTarget(None);
            self.chain.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.w = w;
        self.h = h;
        self.bind()
    }

    pub fn present(&self) { unsafe { let _ = self.chain.Present(0, DXGI_PRESENT(0)); } }

    /// An offscreen bitmap the same size as the surface, for drawing things once and reusing them every frame.
    pub fn layer(&self) -> Result<ID2D1Bitmap1> {
        unsafe { self.ctx.CreateBitmap(D2D_SIZE_U { width: self.w, height: self.h }, None, 0, &bitmap_props(false)) }
    }

    pub fn brush(&self, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> { unsafe { self.ctx.CreateSolidColorBrush(&c, None) } }
}

pub fn target_was_lost(error: &windows::core::Error) -> bool {
    error.code().0 == 0x8899_000C_u32 as i32
}

pub fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F { D2D_RECT_F { left: l, top: t, right: r, bottom: b } }
pub fn pt(x: f32, y: f32) -> windows_numerics::Vector2 { windows_numerics::Vector2 { X: x, Y: y } }

// ---------------------------------------------------------------- text as geometry
use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{BOOL, implement};

/// Collects a layout's glyph outlines, the way WPF's FormattedText.BuildGeometry does, so text can be stroked
/// with a real pen (outline, glow) and drawn from cached tessellations.
#[implement(IDWriteTextRenderer)]
struct Outlines { factory: ID2D1Factory1, out: Rc<RefCell<Vec<Option<ID2D1Geometry>>>> }

impl IDWritePixelSnapping_Impl for Outlines_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> { Ok(true.into()) }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, t: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe { *t = DWRITE_MATRIX { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 0.0, dy: 0.0 }; }
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> { Ok(1.0) }
}

impl IDWriteTextRenderer_Impl for Outlines_Impl {
    fn DrawGlyphRun(&self, _: *const core::ffi::c_void, x: f32, y: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, _: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: windows::core::Ref<windows::core::IUnknown>) -> Result<()> {
        unsafe {
            let run = &*run;
            let Some(face) = run.fontFace.as_ref() else { return Ok(()) };
            if run.glyphCount == 0 { return Ok(()); }
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            let simple: ID2D1SimplifiedGeometrySink = sink.cast()?;
            let adv = (!run.glyphAdvances.is_null()).then_some(run.glyphAdvances);
            let off = (!run.glyphOffsets.is_null()).then_some(run.glyphOffsets);
            face.GetGlyphRunOutline(run.fontEmSize, run.glyphIndices, adv, off, run.glyphCount, run.isSideways.as_bool(), run.bidiLevel & 1 == 1, &simple)?;
            sink.Close()?;
            let moved = self.factory.CreateTransformedGeometry(&path, &windows_numerics::Matrix3x2::translation(x, y))?;
            self.out.borrow_mut().push(Some(moved.cast()?));
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: windows::core::Ref<windows::core::IUnknown>) -> Result<()> { Ok(()) }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: windows::core::Ref<windows::core::IUnknown>) -> Result<()> { Ok(()) }
    fn DrawInlineObject(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: windows::core::Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: windows::core::Ref<windows::core::IUnknown>) -> Result<()> { Ok(()) }
}

/// The glyph outlines of a layout drawn at (0, 0), or None for blank text.
pub fn text_geometry(g: &Gfx, l: &IDWriteTextLayout) -> Result<Option<ID2D1Geometry>> {
    let out = Rc::new(RefCell::new(Vec::new()));
    let r: IDWriteTextRenderer = Outlines { factory: g.factory.clone(), out: out.clone() }.into();
    unsafe { l.Draw(None, &r, 0.0, 0.0)?; }
    let parts = out.borrow();
    if parts.is_empty() { return Ok(None); }
    let group = unsafe { g.factory.CreateGeometryGroup(D2D1_FILL_MODE_WINDING, &parts)? };
    Ok(Some(group.cast()?))
}
