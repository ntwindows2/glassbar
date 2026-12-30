//! Drawing. The compositor owns everything that moves; Direct2D only paints pictures into its surfaces.
//! All coordinates are in units of 1/96 inch; one root visual scales them to the monitor.

use windows::core::{implement, w, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue, Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, HMODULE, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3};
use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::Graphics::Direct2D::{IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING};
use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows_numerics::{Matrix3x2, Vector2, Vector3};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
impl Rect {
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

/// Red, green, blue in 0..255 and alpha in 0..1.
pub type Rgba = (u8, u8, u8, f32);
fn d2c(c: Rgba) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c.0 as f32 / 255., g: c.1 as f32 / 255., b: c.2 as f32 / 255., a: c.3 } }
fn uic(c: Rgba) -> Color { Color { A: (c.3 * 255.) as u8, R: c.0, G: c.1, B: c.2 } }

pub fn ms(n: u64) -> TimeSpan { std::time::Duration::from_millis(n).into() }

#[derive(Clone, Copy, PartialEq)]
pub enum Align { Left, Center, Right }

/// How a change of place travels: at once, a quick follow of the pointer, or a springy arrival.
#[derive(Clone, Copy, PartialEq)]
pub enum Go { Jump, Follow, Spring, Leave }

#[derive(Clone, Copy, PartialEq)]
pub enum Stir { Rest, Turn, Glow }

pub struct Gfx {
    pub c: Compositor,
    pub scale: f32,
    pub calm: bool,
    dev: CompositionGraphicsDevice,
    dw: IDWriteFactory,
    bmp: ID2D1DeviceContext,
    d2d: ID2D1Device,
    d3d: ID3D11Device,
    painted: std::cell::Cell<u32>,
    follow: CompositionEasingFunction,
    spring: CompositionEasingFunction,
    _queue: windows::System::DispatcherQueueController,
}

impl Gfx {
    /// The pictures are small and rarely change, so the software rasteriser is enough and keeps memory low.
    pub fn new() -> Result<Gfx> { Gfx::with([D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE]) }
    /// For a window full of pictures that are scrolled.
    pub fn fast() -> Result<Gfx> { Gfx::with([D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP]) }
    fn with(kinds: [D3D_DRIVER_TYPE; 2]) -> Result<Gfx> {
        unsafe {
            let _queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE })?;
            let c = Compositor::new()?;
            let mut d3d = None;
            let mut last = Ok(());
            for kind in kinds {
                last = D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
                if last.is_ok() { break }
            }
            last?;
            let d3d: ID3D11Device = d3d.unwrap();
            let dxgi: IDXGIDevice = d3d.cast()?;
            let fac: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d: ID2D1Device = fac.CreateDevice(&dxgi)?.cast()?;
            let bmp = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dev = c.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
            let dw = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let v = |x, y| Vector2 { X: x, Y: y };
            let follow = c.CreateCubicBezierEasingFunction(v(0.2, 0.8), v(0.2, 1.0))?.cast()?;
            let spring = c.CreateCubicBezierEasingFunction(v(0.3, 1.32), v(0.45, 1.0))?.cast()?;
            Ok(Gfx { c, scale: 1., calm: false, dev, dw, bmp, d2d, d3d, painted: Default::default(), follow, spring, _queue })
        }
    }

    /// Give back what painting has left behind. Left alone, it is kept for a next time that never comes.
    pub fn tidy(&self) {
        if self.painted.replace(0) == 0 { return }
        unsafe {
            self.d2d.ClearResources(0);
            if let Ok(c) = self.d3d.GetImmediateContext() { c.ClearState(); c.Flush() }
            if let Ok(d) = self.d3d.cast::<IDXGIDevice3>() { d.Trim() }
        }
    }
    pub fn attach(&self, hwnd: HWND) -> Result<(DesktopWindowTarget, ContainerVisual)> {
        let t = unsafe { self.c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let root = self.c.CreateContainerVisual()?;
        t.SetRoot(&root)?;
        Ok((t, root))
    }

    fn ease(&self, go: Go) -> (&CompositionEasingFunction, TimeSpan) {
        if go == Go::Leave { (&self.follow, ms(260)) } else if go == Go::Spring && !self.calm { (&self.spring, ms(420)) } else if go == Go::Spring { (&self.follow, ms(220)) } else { (&self.follow, ms(110)) }
    }
    pub fn v3(&self, o: &CompositionObject, prop: &str, x: f32, y: f32, z: f32, go: Go) -> Result<()> {
        let a = self.c.CreateVector3KeyFrameAnimation()?;
        let (e, d) = self.ease(go);
        a.InsertKeyFrameWithEasingFunction(1., Vector3 { X: x, Y: y, Z: z }, e)?;
        a.SetDuration(if go == Go::Jump { ms(1) } else { d })?;
        o.StartAnimation(&HSTRING::from(prop), &a)
    }
    pub fn v2(&self, o: &CompositionObject, prop: &str, x: f32, y: f32, go: Go) -> Result<()> {
        let a = self.c.CreateVector2KeyFrameAnimation()?;
        let (e, d) = self.ease(go);
        a.InsertKeyFrameWithEasingFunction(1., Vector2 { X: x, Y: y }, e)?;
        a.SetDuration(if go == Go::Jump { ms(1) } else { d })?;
        o.StartAnimation(&HSTRING::from(prop), &a)
    }
    pub fn fade(&self, v: &Visual, to: f32, dur: u64, delay: u64) -> Result<()> {
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1., to)?;
        a.SetDuration(ms(dur.max(1)))?;
        if delay > 0 { a.SetDelayTime(ms(delay))? }
        v.StartAnimation(&HSTRING::from("Opacity"), &a)
    }
    /// A little jump, for an icon that was clicked.
    pub fn hop(&self, v: &Visual) -> Result<()> {
        if self.calm { return Ok(()) }
        let a = self.c.CreateVector3KeyFrameAnimation()?;
        for (t, y) in [(0.35, -14.), (0.68, 0.), (0.84, -4.), (1., 0.)] {
            a.InsertKeyFrameWithEasingFunction(t, Vector3 { X: 0., Y: y, Z: 0. }, &self.follow)?;
        }
        a.SetDuration(ms(560))?;
        v.StartAnimation(&HSTRING::from("Offset"), &a)
    }
    /// Something that has just come springs up from small.
    pub fn pop(&self, v: &Visual, from: f32) -> Result<()> {
        if self.calm { return Ok(()) }
        let a = self.c.CreateVector3KeyFrameAnimation()?;
        for (t, s) in [(0., from), (0.45, 1.14), (0.74, 0.96), (1., 1.)] { a.InsertKeyFrameWithEasingFunction(t, Vector3 { X: s, Y: s, Z: 1. }, &self.follow)? }
        a.SetDuration(ms(540))?;
        v.StartAnimation(&HSTRING::from("Scale"), &a)
    }
    /// Words that take the place of others come in from a little below.
    pub fn arrive(&self, v: &Visual) -> Result<()> {
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        for (t, o) in [(0., 0.), (1., 1.)] { a.InsertKeyFrame(t, o)? }
        a.SetDuration(ms(220))?;
        v.StartAnimation(&HSTRING::from("Opacity"), &a)?;
        if self.calm { return Ok(()) }
        let a = self.c.CreateVector3KeyFrameAnimation()?;
        for (t, y) in [(0., 9.), (1., 0.)] { a.InsertKeyFrameWithEasingFunction(t, Vector3 { X: 0., Y: y, Z: 0. }, &self.follow)? }
        a.SetDuration(ms(340))?;
        v.StartAnimation(&HSTRING::from("Offset"), &a)
    }
    /// A light that comes once and goes again.
    pub fn flash(&self, v: &Visual) -> Result<()> {
        if self.calm { return Ok(()) }
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        for (t, o) in [(0., 0.), (0.16, 0.95), (0.4, 0.7), (1., 0.)] { a.InsertKeyFrame(t, o)? }
        a.SetDuration(ms(1700))?;
        v.StartAnimation(&HSTRING::from("Opacity"), &a)
    }
    /// The ring around a click.
    #[cfg(feature = "stage")]
    pub fn ripple(&self, v: &Visual) -> Result<()> {
        let (a, o) = (self.c.CreateVector3KeyFrameAnimation()?, self.c.CreateScalarKeyFrameAnimation()?);
        for (t, s) in [(0., 0.35), (1., 1.1)] { a.InsertKeyFrameWithEasingFunction(t, Vector3 { X: s, Y: s, Z: 1. }, &self.follow)? }
        for (t, s) in [(0., 0.9), (0.35, 0.8), (1., 0.)] { o.InsertKeyFrame(t, s)? }
        a.SetDuration(ms(420))?;
        o.SetDuration(ms(420))?;
        v.StartAnimation(&HSTRING::from("Scale"), &a)?;
        v.StartAnimation(&HSTRING::from("Opacity"), &o)
    }
    /// Glass that fills a whole window. Its edges and its shadow are those of the window.
    pub fn pane(&self, k: &Skin) -> Result<ContainerVisual> {
        let all = self.c.CreateContainerVisual()?;
        let full = |v: &SpriteVisual| v.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. });
        all.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        if k.live { let b = self.c.CreateSpriteVisual()?; full(&b)?; b.SetBrush(&vivid(&self.c)?)?; all.Children()?.InsertAtTop(&b)? }
        let t = self.plain(k.tint)?;
        full(&t)?;
        all.Children()?.InsertAtTop(&t)?;
        Ok(all)
    }
    pub fn plain(&self, c: Rgba) -> Result<SpriteVisual> { let s = self.c.CreateSpriteVisual()?; s.SetBrush(&self.c.CreateColorBrushWithColor(uic(c))?)?; Ok(s) }
    /// Another colour for the small moving parts.
    pub fn dye(&self, s: &SpriteVisual, c: Rgba) -> Result<()> { s.SetBrush(&self.c.CreateColorBrushWithColor(uic(c))?) }
    /// The mark that says where typing goes.
    pub fn caret(&self, color: Rgba) -> Result<SpriteVisual> {
        let s = self.c.CreateSpriteVisual()?;
        s.SetBrush(&self.c.CreateColorBrushWithColor(uic(color))?)?;
        s.SetSize(Vector2 { X: 2., Y: 20. })?;
        Ok(s)
    }
    /// What never ends only runs while it can be seen, or Windows would draw frames for nothing.
    pub fn blink(&self, s: &SpriteVisual, on: bool) -> Result<()> {
        s.StopAnimation(&HSTRING::from("Opacity"))?;
        s.SetOpacity(1.)?;
        if !on || self.calm { return Ok(()) }
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        for (t, o) in [(0., 1.), (0.5, 1.), (0.6, 0.), (0.9, 0.), (1., 1.)] { a.InsertKeyFrame(t, o)? }
        a.SetDuration(ms(1100))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        s.StartAnimation(&HSTRING::from("Opacity"), &a)
    }
    /// A mark that turns, or one that calls for attention by glowing, or one that rests.
    pub fn stir(&self, v: &SpriteVisual, how: Stir) -> Result<()> {
        let (turn, glow) = (HSTRING::from("RotationAngleInDegrees"), HSTRING::from("Opacity"));
        v.StopAnimation(&turn)?;
        v.StopAnimation(&glow)?;
        v.SetRotationAngleInDegrees(0.)?;
        v.SetOpacity(1.)?;
        if how == Stir::Rest || self.calm { return Ok(()) }
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        let flat = self.c.CreateLinearEasingFunction()?;
        for (t, x) in if how == Stir::Turn { [(0., 0.), (0.5, 180.), (1., 360.)] } else { [(0., 1.), (0.5, 0.35), (1., 1.)] } { a.InsertKeyFrameWithEasingFunction(t, x, &flat)? }
        a.SetDuration(ms(if how == Stir::Turn { 1100 } else { 1500 }))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(if how == Stir::Turn { &turn } else { &glow }, &a)
    }
    /// Bars that swing for as long as they are shown, without waking this program.
    pub fn wave(&self, color: Rgba) -> Result<ContainerVisual> {
        let box_ = self.c.CreateContainerVisual()?;
        for i in 0..5 {
            let s = self.c.CreateSpriteVisual()?;
            s.SetBrush(&self.c.CreateColorBrushWithColor(uic(color))?)?;
            s.SetSize(Vector2 { X: 3., Y: 24. })?;
            s.SetCenterPoint(Vector3 { X: 1.5, Y: 12., Z: 0. })?;
            s.SetOffset(Vector3 { X: i as f32 * 6., Y: 0., Z: 0. })?;
            s.SetScale(Vector3 { X: 1., Y: 0.6, Z: 1. })?;
            box_.Children()?.InsertAtTop(&s)?;
        }
        box_.SetIsVisible(false)?;
        Ok(box_)
    }
    /// `by_ear`: the bars wait for what is heard, instead of moving by themselves.
    pub fn swing(&self, wave: &ContainerVisual, on: bool, by_ear: bool) -> Result<()> {
        wave.SetIsVisible(on)?;
        for (i, s) in wave.Children()?.into_iter().enumerate() {
            s.StopAnimation(&HSTRING::from("Scale"))?;
            if by_ear { s.SetScale(Vector3 { X: 1., Y: LOW, Z: 1. })?; continue }
            s.SetScale(Vector3 { X: 1., Y: 0.6, Z: 1. })?;
            if !on || self.calm { continue }
            let a = self.c.CreateVector3KeyFrameAnimation()?;
            let lo = [0.3, 0.55, 0.25, 0.7, 0.4][i];
            for (t, y) in [(0., lo), (0.3, 1.), (0.55, lo * 0.8), (0.8, 0.85), (1., lo)] { a.InsertKeyFrame(t, Vector3 { X: 1., Y: y, Z: 1. })? }
            a.SetDuration(ms([900, 1100, 800, 1000, 1200][i]))?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            s.StartAnimation(&HSTRING::from("Scale"), &a)?;
        }
        Ok(())
    }

    /// The bars, and the glow around them, as high as they were just heard to be.
    pub fn beat(&self, wave: &ContainerVisual, glow: Option<&SpriteVisual>, v: &[f32]) -> Result<()> {
        // A little longer than the time until the next numbers, so that one movement runs into the other.
        for (s, v) in wave.Children()?.into_iter().zip(v) {
            let a = self.c.CreateVector3KeyFrameAnimation()?;
            a.InsertKeyFrame(1., Vector3 { X: 1., Y: LOW + (1. - LOW) * v, Z: 1. })?;
            a.SetDuration(ms(45))?;
            s.StartAnimation(&HSTRING::from("Scale"), &a)?;
        }
        if let Some(g) = glow { self.fade(&g.cast()?, v[0].max(v[1] * 0.8).max(v[2] * 0.7) * 0.95, 45, 0)? }
        Ok(())
    }

    fn layout(&self, s: &str, font: PCWSTR, size: f32, bold: bool, w: f32, h: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let f = self.dw.CreateTextFormat(font, None, if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &self.dw.CreateEllipsisTrimmingSign(&f)?)?;
            let t: Vec<u16> = s.encode_utf16().collect();
            self.dw.CreateTextLayout(&t, &f, w, h)
        }
    }
    pub fn measure(&self, s: &str, size: f32, bold: bool) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        match self.layout(s, TEXT, size, bold, 4000., 100.) {
            Ok(l) => { let _ = unsafe { l.GetMetrics(&mut m) }; m.widthIncludingTrailingWhitespace.ceil() + 1. }
            Err(_) => 0.,
        }
    }
    /// Premultiplied BGRA pixels, top row first.
    pub fn bitmap(&self, px: &[u8], w: u32, h: u32) -> Result<ID2D1Bitmap> {
        let p = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96., dpiY: 96. };
        unsafe { ID2D1RenderTarget::CreateBitmap(&self.bmp, D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as _), w * 4, &p) }
    }
}

/// A bar at rest: a dot.
const LOW: f32 = 0.17;
const TEXT: PCWSTR = w!("Segoe UI Variable Text");
const ICONS: PCWSTR = w!("Segoe Fluent Icons");

/// A painted picture on a visual of its own.
pub struct Layer { pub v: SpriteVisual, surf: Option<CompositionDrawingSurface>, size: (i32, i32), brush: CompositionSurfaceBrush }

impl Layer {
    pub fn new(g: &Gfx) -> Result<Layer> {
        let v = g.c.CreateSpriteVisual()?;
        let brush = g.c.CreateSurfaceBrush()?;
        brush.SetStretch(CompositionStretch::Fill)?;
        v.SetBrush(&brush)?;
        Ok(Layer { v, surf: None, size: (0, 0), brush })
    }
    pub fn paint(&mut self, g: &Gfx, w: f32, h: f32, f: impl FnOnce(&Paint)) -> Result<()> {
        let (pw, ph) = ((w * g.scale).ceil().max(1.) as i32, (h * g.scale).ceil().max(1.) as i32);
        if self.surf.is_none() {
            let s = g.dev.CreateDrawingSurface(Size { Width: pw as f32, Height: ph as f32 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
            self.brush.SetSurface(&s)?;
            self.surf = Some(s);
        }
        let s: ICompositionDrawingSurfaceInterop = self.surf.as_ref().unwrap().cast()?;
        unsafe {
            // A new size means new memory, so it is only asked for when it is one.
            if self.size != (pw, ph) { s.Resize(SIZE { cx: pw, cy: ph })?; self.size = (pw, ph) }
            let mut at = POINT::default();
            let ctx: ID2D1DeviceContext = s.BeginDraw(None, &mut at)?;
            ctx.SetDpi(96., 96.);
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            ctx.SetTransform(&Matrix3x2 { M11: g.scale, M12: 0., M21: 0., M22: g.scale, M31: at.x as f32, M32: at.y as f32 });
            ctx.Clear(None);
            f(&Paint { ctx: &ctx, g });
            s.EndDraw()?;
        }
        g.painted.set(g.painted.get() + 1);
        if g.painted.get() >= 150 { g.tidy() }
        self.v.SetSize(Vector2 { X: pw as f32 / g.scale, Y: ph as f32 / g.scale })
    }
}

pub struct Paint<'a> { ctx: &'a ID2D1DeviceContext, g: &'a Gfx }

impl Paint<'_> {
    fn brush(&self, c: Rgba) -> Option<ID2D1SolidColorBrush> { unsafe { self.ctx.CreateSolidColorBrush(&d2c(c), None).ok() } }
    pub fn fill(&self, r: Rect, radius: f32, c: Rgba) {
        if let Some(b) = self.brush(c) { unsafe { self.ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b) } }
    }
    pub fn outline(&self, r: Rect, radius: f32, wid: f32, c: Rgba) {
        if let Some(b) = self.brush(c) { unsafe { self.ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b, wid, None) } }
    }
    fn draw(&self, s: &str, font: PCWSTR, r: Rect, size: f32, bold: bool, c: Rgba, al: Align) {
        let (Ok(l), Some(b)) = (self.g.layout(s, font, size, bold, r.w.max(0.), r.h), self.brush(c)) else { return };
        unsafe {
            let _ = l.SetTextAlignment(match al { Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING, Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER, Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING });
            self.ctx.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
    }
    pub fn text(&self, s: &str, r: Rect, size: f32, bold: bool, c: Rgba, al: Align) { self.draw(s, TEXT, r, size, bold, c, al) }
    /// Words over as many lines as fit, from the top, centred.
    pub fn para(&self, s: &str, r: Rect, size: f32, c: Rgba) {
        let (Ok(l), Some(b)) = (self.g.layout(s, TEXT, size, false, r.w, r.h), self.brush(c)) else { return };
        unsafe {
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            self.ctx.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    pub fn icon(&self, ch: char, r: Rect, size: f32, c: Rgba) { self.draw(&ch.to_string(), ICONS, r, size, false, c, Align::Center) }
    pub fn width(&self, s: &str, size: f32, bold: bool) -> f32 { self.g.measure(s, size, bold) }
    /// Everything that `f` paints is seen only in part.
    pub fn fade(&self, part: f32, f: impl FnOnce()) {
        if part >= 1. { return f() }
        unsafe { self.ctx.PushLayer(&D2D1_LAYER_PARAMETERS1 { contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 }, maskTransform: Matrix3x2::identity(), opacity: part, ..Default::default() }, None) }
        f();
        unsafe { self.ctx.PopLayer() }
    }
    /// Nothing is painted outside of this until `free`.
    pub fn clip(&self, r: Rect) { unsafe { self.ctx.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) } }
    pub fn free(&self) { unsafe { self.ctx.PopAxisAlignedClip() } }
    /// Words over at most `most` lines, from the top, centred. What is too long loses its middle, so that its end can still be read.
    pub fn lines(&self, s: &str, r: Rect, size: f32, most: u32, c: Rgba) {
        let lay = |t: &str| -> Option<(IDWriteTextLayout, u32)> { unsafe {
            let l = self.g.layout(t, TEXT, size, false, r.w, r.h).ok()?;
            // A long word without a space is broken where it has to be.
            l.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).ok()?;
            let _ = l.SetTrimming(&DWRITE_TRIMMING::default(), None);
            let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            Some((l, m.lineCount))
        } };
        let Some(b) = self.brush(c) else { return };
        let Some((mut l, n)) = lay(s) else { return };
        if n > most {
            let t: Vec<char> = s.chars().collect();
            let end: String = t[t.len().saturating_sub(7)..].iter().collect();
            let (mut lo, mut hi) = (1, t.len());
            while lo < hi { let m = (lo + hi).div_ceil(2); let w: String = t[..m].iter().chain(&['…']).collect::<String>() + &end; if lay(&w).is_some_and(|x| x.1 <= most) { lo = m } else { hi = m - 1 } }
            if let Some(x) = lay(&(t[..lo].iter().chain(&['…']).collect::<String>() + &end)) { l = x.0 }
        }
        unsafe { self.ctx.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, &b, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }
    /// A text as it stands in a file.
    pub fn page(&self, s: &str, r: Rect, size: f32, c: Rgba) {
        let (Ok(l), Some(b)) = (self.g.layout(s, w!("Consolas"), size, false, r.w, r.h), self.brush(c)) else { return };
        unsafe { let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR); self.ctx.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP) }
    }
    /// A picture inside of a rectangle, whole, in the middle of it. Returns where it is.
    pub fn whole(&self, b: &ID2D1Bitmap, r: Rect, radius: f32, grow: bool) -> Rect {
        let z = unsafe { b.GetSize() };
        let k = (r.w / z.width).min(r.h / z.height).min(if grow { f32::MAX } else { 1. / self.g.scale });
        let (w, h) = (z.width * k, z.height * k);
        let at = rect(r.x + (r.w - w) / 2., r.y + (r.h - h) / 2., w, h);
        if radius > 0. { self.cover(b, at, radius) } else { self.image(b, at) }
        at
    }
    /// A ring that is filled clockwise from the top.
    pub fn ring(&self, cx: f32, cy: f32, rad: f32, wid: f32, part: f32, back: Rgba, front: Rgba) {
        let (Some(b), Some(f)) = (self.brush(back), self.brush(front)) else { return };
        unsafe {
            self.ctx.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: rad, radiusY: rad }, &b, wid, None);
            let a = part.clamp(0.005, 0.999) * std::f32::consts::TAU;
            let _ = (|| -> Result<()> {
                let fac = self.ctx.GetFactory()?;
                let p = fac.CreatePathGeometry()?;
                let s = p.Open()?;
                s.BeginFigure(Vector2 { X: cx, Y: cy - rad }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddArc(&D2D1_ARC_SEGMENT { point: Vector2 { X: cx + rad * a.sin(), Y: cy - rad * a.cos() }, size: D2D_SIZE_F { width: rad, height: rad }, rotationAngle: 0.,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: if part > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL } });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.Close()?;
                let st = fac.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() }, None)?;
                self.ctx.DrawGeometry(&p, &f, wid, &st);
                Ok(())
            })();
        }
    }
    /// A picture that fills a rounded square; what is too much on two sides is left out.
    pub fn cover(&self, b: &ID2D1Bitmap, r: Rect, radius: f32) {
        unsafe {
            let z = b.GetSize();
            let k = (r.w / z.width).max(r.h / z.height);
            let m = Matrix3x2 { M11: k, M12: 0., M21: 0., M22: k, M31: r.x + (r.w - z.width * k) / 2., M32: r.y + (r.h - z.height * k) / 2. };
            let Ok(q) = ID2D1RenderTarget::CreateBitmapBrush(self.ctx, b, None, Some(&D2D1_BRUSH_PROPERTIES { opacity: 1., transform: m })) else { return };
            self.ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &q);
        }
    }
    pub fn image(&self, b: &ID2D1Bitmap, r: Rect) {
        unsafe { self.ctx.DrawBitmap(b, Some(&r.d2d()), 1., D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) }
    }
}

/// How the glass looks right now.
#[derive(Clone, Copy, PartialEq)]
pub struct Skin { pub tint: Rgba, pub live: bool, pub rim: f32, pub sheen: f32, pub shadow: f32 }

/// A piece of glass: shadow, live blur, tint, a sheen from above and a rim that catches the light.
/// Every part takes its size from `root`, so moving that one visual moves all of them together.
pub struct Glass { pub root: ContainerVisual, pub content: ContainerVisual, tint: CompositionColorBrush, geo: [CompositionRoundedRectangleGeometry; 2], at: Rect }

const SH: f32 = 28.;

impl Glass {
    pub fn new(g: &Gfx, radius: f32, k: &Skin) -> Result<Glass> {
        let c = &g.c;
        let v2 = |x, y| Vector2 { X: x, Y: y };
        let root = c.CreateContainerVisual()?;

        let mut sh = Layer::new(g)?;
        let side = SH * 2. + radius * 2. + 8.;
        sh.paint(g, side, side, |p| {
            // Many faint shapes on top of each other make a soft edge.
            for i in 0..14 {
                let d = i as f32 * 2.;
                let a = k.shadow * 0.0052 * (1. + i as f32 * 0.35);
                p.fill(rect(d, d + 6., side - d * 2., side - d * 2. - 4.), radius + SH - d, (0, 0, 0, a));
            }
        })?;
        let nine = c.CreateNineGridBrush()?;
        let inset = SH + radius + 1.;
        nine.SetInsetsWithValues(inset, inset, inset, inset)?;
        nine.SetInsetScales(1. / g.scale)?;
        nine.SetInsets(inset * g.scale)?;
        nine.SetSource(&sh.brush)?;
        let shadow = c.CreateSpriteVisual()?;
        shadow.SetBrush(&nine)?;
        shadow.SetRelativeSizeAdjustment(v2(1., 1.))?;
        shadow.SetSize(v2(SH * 2., SH * 2.))?;
        shadow.SetOffset(Vector3 { X: -SH, Y: -SH, Z: 0. })?;
        root.Children()?.InsertAtTop(&shadow)?;

        let follow = |inset: f32| -> Result<CompositionRoundedRectangleGeometry> {
            let q = c.CreateRoundedRectangleGeometry()?;
            q.SetCornerRadius(v2(radius - inset, radius - inset))?;
            q.SetOffset(v2(inset, inset))?;
            let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(format!("Vector2(Max(r.Size.X - {0}, 0), Max(r.Size.Y - {0}, 0))", inset * 2.)))?;
            e.SetReferenceParameter(&HSTRING::from("r"), &root)?;
            q.StartAnimation(&HSTRING::from("Size"), &e)?;
            Ok(q)
        };
        let clip = follow(0.)?;
        let body = c.CreateContainerVisual()?;
        body.SetRelativeSizeAdjustment(v2(1., 1.))?;
        body.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        root.Children()?.InsertAtTop(&body)?;

        let full = || -> Result<SpriteVisual> { let s = c.CreateSpriteVisual()?; s.SetRelativeSizeAdjustment(v2(1., 1.))?; Ok(s) };
        let back = full()?;
        back.SetBrush(&vivid(c)?)?;
        back.SetIsVisible(k.live)?;
        let tint = c.CreateColorBrushWithColor(uic(k.tint))?;
        let ts = full()?;
        ts.SetBrush(&tint)?;
        let grad = |stops: &[(f32, f32)]| -> Result<CompositionLinearGradientBrush> {
            let b = c.CreateLinearGradientBrush()?;
            b.SetStartPoint(v2(0., 0.))?;
            b.SetEndPoint(v2(0., 1.))?;
            for (o, a) in stops { b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(*o, uic((255, 255, 255, *a)))?)? }
            Ok(b)
        };
        let sheen = full()?;
        sheen.SetBrush(&grad(&[(0., k.sheen), (0.55, 0.), (1., 0.)])?)?;
        let content = c.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(v2(1., 1.))?;
        for v in [back.cast::<Visual>()?, ts.cast()?, sheen.cast()?, content.cast()?] { body.Children()?.InsertAtTop(&v)? }

        let line = follow(0.5)?;
        let shape = c.CreateSpriteShapeWithGeometry(&line)?;
        shape.SetStrokeThickness(1.)?;
        shape.SetStrokeBrush(&grad(&[(0., k.rim), (0.35, k.rim * 0.28), (0.75, k.rim * 0.2), (1., k.rim * 0.5)])?)?;
        let rim = c.CreateShapeVisual()?;
        rim.SetRelativeSizeAdjustment(v2(1., 1.))?;
        rim.Shapes()?.Append(&shape)?;
        root.Children()?.InsertAtTop(&rim)?;
        Ok(Glass { root, content, tint, geo: [clip, line], at: Rect::default() })
    }
    /// A coloured light around the glass, unseen until it is faded in. It takes the place of the one before.
    pub fn glow(&self, g: &Gfx, radius: f32, c: Rgba, old: Option<SpriteVisual>) -> Result<SpriteVisual> {
        let mut sh = Layer::new(g)?;
        let side = SH * 2. + radius * 2. + 8.;
        sh.paint(g, side, side, |p| {
            for i in 0..18 { let d = SH * (i as f32 / 17.).powf(0.7) - 2.; p.fill(rect(d, d, side - d * 2., side - d * 2.), radius + SH - d, (c.0, c.1, c.2, 0.012 + 0.0022 * (i * i) as f32 / 6.)) }
            p.outline(rect(SH - 0.75, SH - 0.75, side - SH * 2. + 1.5, side - SH * 2. + 1.5), radius + 0.75, 1.5, c);
        })?;
        let nine = g.c.CreateNineGridBrush()?;
        let inset = SH + radius + 1.;
        nine.SetInsetsWithValues(inset, inset, inset, inset)?;
        nine.SetInsetScales(1. / g.scale)?;
        nine.SetInsets(inset * g.scale)?;
        nine.SetSource(&sh.brush)?;
        let v = g.c.CreateSpriteVisual()?;
        v.SetBrush(&nine)?;
        v.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?;
        v.SetSize(Vector2 { X: SH * 2., Y: SH * 2. })?;
        v.SetOffset(Vector3 { X: -SH, Y: -SH, Z: 0. })?;
        v.SetOpacity(0.)?;
        if let Some(o) = old { let _ = self.root.Children()?.Remove(&o); }
        self.root.Children()?.InsertAtBottom(&v)?;
        Ok(v)
    }
    pub fn at(&self) -> Rect { self.at }
    pub fn place(&mut self, g: &Gfx, r: Rect, go: Go) -> Result<()> {
        if r == self.at { return Ok(()) }
        self.at = r;
        g.v3(&self.root.cast()?, "Offset", r.x, r.y, 0., go)?;
        g.v2(&self.root.cast()?, "Size", r.w, r.h, go)
    }
    pub fn tint(&self, g: &Gfx, c: Rgba, slow: bool) -> Result<()> {
        let a = g.c.CreateColorKeyFrameAnimation()?;
        a.InsertKeyFrame(1., uic(c))?;
        a.SetDuration(ms(if slow { 900 } else { 200 }))?;
        self.tint.StartAnimation(&HSTRING::from("Color"), &a)
    }
    pub fn radius(&self, r: f32) -> Result<()> {
        self.geo[0].SetCornerRadius(Vector2 { X: r, Y: r })?;
        self.geo[1].SetCornerRadius(Vector2 { X: r - 0.5, Y: r - 0.5 })
    }
}

/// What is behind, blurred. Plain blur washes colours out, so some life is put back.
fn vivid(c: &Compositor) -> Result<CompositionBrush> {
    let brush = || -> Result<CompositionBrush> {
        let fx: IGraphicsEffect = Saturation(1.6, seen()?).into();
        let b = c.CreateEffectFactory(&fx)?.CreateBrush()?;
        b.SetSourceParameter(&HSTRING::from("back"), &behind(c)?)?;
        b.cast()
    };
    brush().or_else(|_| behind(c)?.cast())
}

/// What the glass lets through: the windows below, or on the stage what is painted there.
fn behind(c: &Compositor) -> Result<CompositionBackdropBrush> { 
    #[cfg(feature = "stage")]
    if crate::stage::painted() { return c.CreateBackdropBrush() }
    c.CreateHostBackdropBrush()
}

/// What the colours are given back to.
fn seen() -> Result<IGraphicsEffectSource> {
    let back = CompositionEffectSourceParameter::Create(&HSTRING::from("back"))?.cast()?;
    #[cfg(feature = "stage")]
    if crate::stage::painted() { return Ok(crate::stage::soft(back)) }
    Ok(back)
}

/// Describes Direct2D's saturation effect to the compositor.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Saturation(f32, IGraphicsEffectSource);
impl IGraphicsEffectSource_Impl for Saturation_Impl {}
impl IGraphicsEffect_Impl for Saturation_Impl {
    fn Name(&self) -> Result<HSTRING> { Ok(HSTRING::from("sat")) }
    fn SetName(&self, _: &HSTRING) -> Result<()> { Ok(()) }
}
impl IGraphicsEffectD2D1Interop_Impl for Saturation_Impl {
    fn GetEffectId(&self) -> Result<GUID> { Ok(CLSID_D2D1Saturation) }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> { Err(E_INVALIDARG.into()) }
    fn GetPropertyCount(&self) -> Result<u32> { Ok(1) }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> { if i == 0 { PropertyValue::CreateSingle(self.0)?.cast() } else { Err(E_BOUNDS.into()) } }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> { if i == 0 { Ok(self.1.clone()) } else { Err(E_BOUNDS.into()) } }
    fn GetSourceCount(&self) -> Result<u32> { Ok(1) }
}
