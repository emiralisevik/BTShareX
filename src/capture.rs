//! Screen capture back-ends.
//! * GDI BitBlt: works everywhere, used for screenshots and as recording fallback.
//! * DXGI Desktop Duplication: GPU copy of only the region needed; very cheap per
//!   frame and reports "no change" for free - ideal for high fps recording.
//! * PrintWindow: captures a window even when covered by other windows.
//! * Transparent window capture: renders the window over white and black backdrops
//!   and solves for alpha (rounded corners / shadows / acrylic come out correct).

use crate::platform::{self, Rect};
use image::RgbaImage;
use parking_lot::Mutex;
use std::ffi::c_void;
use std::sync::Arc;
use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::*;

// ------------------------------------------------------------------ GDI

/// A reusable GDI capture surface (memory DC + top-down 32-bit DIB section).
pub struct GdiSurface {
    mem_dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

unsafe impl Send for GdiSurface {}

impl GdiSurface {
    pub fn new(w: i32, h: i32) -> Result<Self, String> {
        unsafe {
            let screen = GetDC(HWND::default());
            let mem_dc = CreateCompatibleDC(screen);
            if mem_dc.is_invalid() {
                ReleaseDC(HWND::default(), screen);
                return Err("CreateCompatibleDC failed".into());
            }
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0);
            ReleaseDC(HWND::default(), screen);
            let bmp = match bmp {
                Ok(bmp) => bmp,
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    return Err(format!("CreateDIBSection: {e}"));
                }
            };
            let old = SelectObject(mem_dc, bmp);
            Ok(GdiSurface { mem_dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }

    pub fn dc(&self) -> HDC {
        self.mem_dc
    }

    pub fn bgra(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4)
        }
    }

    pub fn bgra_mut(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize * 4)
        }
    }

    /// Copies the screen rectangle starting at (x, y) into the surface.
    pub fn grab_screen(&mut self, x: i32, y: i32) -> bool {
        unsafe {
            let screen = GetDC(HWND::default());
            let ok = BitBlt(self.mem_dc, 0, 0, self.w, self.h, screen, x, y, SRCCOPY | CAPTUREBLT).is_ok();
            ReleaseDC(HWND::default(), screen);
            ok
        }
    }

    pub fn fill(&mut self, bgra: [u8; 4]) {
        for p in self.bgra_mut().chunks_exact_mut(4) {
            p.copy_from_slice(&bgra);
        }
    }

    pub fn to_rgba(&self) -> RgbaImage {
        self.rgba_region(Rect::new(0, 0, self.w, self.h))
    }

    fn rgba_region(&self, region: Rect) -> RgbaImage {
        if region.is_empty() {
            return RgbaImage::default();
        }
        let stride = self.w as usize * 4;
        let x = region.x as usize * 4;
        let row_bytes = region.w as usize * 4;
        let mut rgba = vec![0; row_bytes * region.h as usize];
        let source = self.bgra().chunks_exact(stride).skip(region.y as usize);
        for (src, dst) in source.zip(rgba.chunks_exact_mut(row_bytes)) {
            for (p, out) in src[x..x + row_bytes].chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                out.copy_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        RgbaImage::from_raw(region.w as u32, region.h as u32, rgba).unwrap_or_default()
    }
}

impl Drop for GdiSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(self.bmp);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

/// Draws the current mouse cursor onto a DC whose origin is at screen (ox, oy).
pub fn draw_cursor_gdi(dc: HDC, ox: i32, oy: i32) {
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if GetCursorInfo(&mut ci).is_err() || ci.flags.0 & CURSOR_SHOWING.0 == 0 {
            return;
        }
        let mut ii = ICONINFO::default();
        let icon = HICON(ci.hCursor.0);
        if GetIconInfo(icon, &mut ii).is_err() {
            return;
        }
        let x = ci.ptScreenPos.x - ii.xHotspot as i32 - ox;
        let y = ci.ptScreenPos.y - ii.yHotspot as i32 - oy;
        let _ = DrawIconEx(dc, x, y, icon, 0, 0, 0, HBRUSH::default(), DI_NORMAL);
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor);
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask);
        }
    }
}

/// Captures a screen rectangle (virtual screen coordinates) as RGBA.
pub fn capture_rect(r: Rect, cursor: bool) -> Result<RgbaImage, String> {
    if r.is_empty() {
        return Err("Empty capture area".into());
    }
    let mut s = GdiSurface::new(r.w, r.h)?;
    if !s.grab_screen(r.x, r.y) {
        return Err("BitBlt failed".into());
    }
    if cursor {
        draw_cursor_gdi(s.dc(), r.x, r.y);
    }
    Ok(s.to_rgba())
}

pub fn capture_fullscreen(cursor: bool) -> Result<(RgbaImage, Rect), String> {
    let v = platform::virtual_screen();
    capture_rect(v, cursor).map(|i| (i, v))
}

pub fn capture_monitor(index: usize, cursor: bool) -> Result<RgbaImage, String> {
    let m = platform::monitors().get(index).cloned().ok_or("Monitor not found")?;
    capture_rect(m.rect, cursor)
}

pub fn capture_active_monitor(cursor: bool) -> Result<(RgbaImage, Rect), String> {
    let (x, y) = platform::cursor_pos();
    let m = platform::monitor_at(x, y).ok_or("No monitor")?;
    capture_rect(m.rect, cursor).map(|i| (i, m.rect))
}

/// Captures a window. `hidden_content` uses PrintWindow so covered windows still come out right.
pub fn capture_window(h: isize, client_only: bool, hidden_content: bool, transparent: bool, cursor: bool) -> Result<RgbaImage, String> {
    let rect = if client_only { platform::client_rect(h) } else { platform::window_rect(h) };
    if rect.is_empty() {
        return Err("Window has no visible area".into());
    }
    if transparent && !client_only {
        if let Ok(img) = capture_window_transparent(h, rect) {
            return Ok(img);
        }
    }
    if hidden_content {
        if let Ok(img) = print_window(h, rect, client_only) {
            return Ok(img);
        }
    }
    if platform::foreground_window() != h {
        platform::activate_window(h);
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    capture_rect(rect, cursor)
}

fn print_window(h: isize, rect: Rect, client_only: bool) -> Result<RgbaImage, String> {
    // PrintWindow renders the full window rect incl. invisible borders; crop to the DWM rect.
    let full = unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(platform::hwnd(h), &mut r);
        Rect::from_ltrb(r.left, r.top, r.right, r.bottom)
    };
    if full.is_empty() {
        return Err("empty".into());
    }
    let mut s = GdiSurface::new(full.w, full.h)?;
    s.fill([0, 0, 0, 0]);
    // PW_RENDERFULLCONTENT = 2 (captures DirectComposition / GPU rendered content)
    let ok = unsafe { PrintWindow(platform::hwnd(h), s.dc(), PRINT_WINDOW_FLAGS(2)).as_bool() };
    if !ok {
        return Err("PrintWindow failed".into());
    }
    // all black => PrintWindow unsupported for this window
    if s.bgra().chunks_exact(4).step_by(97).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0) {
        return Err("PrintWindow returned blank".into());
    }
    let _ = client_only;
    let c = rect.intersect(&full);
    Ok(s.rgba_region(Rect::new(c.x - full.x, c.y - full.y, c.w, c.h)))
}

/// Window capture with real alpha: captures over a white and a black backdrop window.
fn capture_window_transparent(h: isize, rect: Rect) -> Result<RgbaImage, String> {
    let pad = 40; // include the drop shadow
    let r = Rect::new(rect.x - pad, rect.y - pad, rect.w + pad * 2, rect.h + pad * 2);
    let mut surface = GdiSurface::new(r.w, r.h)?;
    let backdrop = Backdrop::new(r, platform::hwnd(h))?;
    platform::activate_window(h);
    backdrop.set_color(0x00FF_FFFF);
    std::thread::sleep(std::time::Duration::from_millis(150));
    if !surface.grab_screen(r.x, r.y) {
        return Err("BitBlt failed".into());
    }
    let white = surface.to_rgba();
    backdrop.set_color(0);
    std::thread::sleep(std::time::Duration::from_millis(150));
    if !surface.grab_screen(r.x, r.y) {
        return Err("BitBlt failed".into());
    }
    let mut out = surface.to_rgba();
    drop(surface);
    drop(backdrop);
    let (mut minx, mut miny, mut maxx, mut maxy) = (r.w as u32, r.h as u32, 0u32, 0u32);
    for (x, y, p) in out.enumerate_pixels_mut() {
        let w = white.get_pixel(x, y);
        let b = p.0;
        // alpha = 1 - (white - black) / 255, colour = black / alpha
        let diff = ((w[0] as i32 - b[0] as i32) + (w[1] as i32 - b[1] as i32) + (w[2] as i32 - b[2] as i32)) / 3;
        let a = (255 - diff).clamp(0, 255);
        if a == 0 {
            *p = image::Rgba([0, 0, 0, 0]);
            continue;
        }
        let un = |c: u8| ((c as i32 * 255) / a).clamp(0, 255) as u8;
        *p = image::Rgba([un(b[0]), un(b[1]), un(b[2]), a as u8]);
        if a > 8 {
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
        }
    }
    if maxx <= minx || maxy <= miny {
        return Err("transparent capture failed".into());
    }
    if minx == 0 && miny == 0 && maxx + 1 == out.width() && maxy + 1 == out.height() {
        return Ok(out);
    }
    Ok(image::imageops::crop_imm(&out, minx, miny, maxx - minx + 1, maxy - miny + 1).to_image())
}

/// A plain popup window placed directly behind the target window.
struct Backdrop {
    hwnd: HWND,
}

impl Backdrop {
    fn new(r: Rect, behind: HWND) -> Result<Self, String> {
        unsafe {
            let class = platform::wide("STATIC");
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, windows::core::PCWSTR(class.as_ptr()), windows::core::PCWSTR::null(), WS_POPUP, r.x, r.y, r.w, r.h, HWND::default(), HMENU::default(), None, None)
                .map_err(|e| e.to_string())?;
            let _ = SetWindowPos(hwnd, behind, r.x, r.y, r.w, r.h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            Ok(Backdrop { hwnd })
        }
    }
    fn set_color(&self, rgb: u32) {
        unsafe {
            let dc = GetDC(self.hwnd);
            let brush = CreateSolidBrush(COLORREF(rgb));
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            FillRect(dc, &rc, brush);
            let _ = DeleteObject(brush);
            ReleaseDC(self.hwnd, dc);
            let _ = GdiFlush();
        }
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

// ------------------------------------------------------------------ cursor as RGBA (for DXGI path)

struct CursorImage {
    handle: isize,
    img: Arc<RgbaImage>,
    hot: (i32, i32),
}

static CURSOR_CACHE: Mutex<Option<CursorImage>> = Mutex::new(None);

/// Current cursor bitmap (with alpha) and its screen position of the top-left corner.
fn current_cursor() -> Option<(Arc<RgbaImage>, i32, i32)> {
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if GetCursorInfo(&mut ci).is_err() || ci.flags.0 & CURSOR_SHOWING.0 == 0 {
            return None;
        }
        let handle = ci.hCursor.0 as isize;
        let mut cache = CURSOR_CACHE.lock();
        if cache.as_ref().map(|c| c.handle) != Some(handle) {
            let mut ii = ICONINFO::default();
            let icon = HICON(ci.hCursor.0);
            GetIconInfo(icon, &mut ii).ok()?;
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor);
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask);
            }
            let size = 64;
            let mut white = GdiSurface::new(size, size).ok()?;
            let mut black = GdiSurface::new(size, size).ok()?;
            white.fill([255, 255, 255, 255]);
            black.fill([0, 0, 0, 255]);
            let _ = DrawIconEx(white.dc(), 0, 0, icon, 0, 0, 0, HBRUSH::default(), DI_NORMAL);
            let _ = DrawIconEx(black.dc(), 0, 0, icon, 0, 0, 0, HBRUSH::default(), DI_NORMAL);
            let (wb, bb) = (white.bgra(), black.bgra());
            let mut img = RgbaImage::new(size as u32, size as u32);
            for (i, p) in img.pixels_mut().enumerate() {
                let w = &wb[i * 4..i * 4 + 3];
                let b = &bb[i * 4..i * 4 + 3];
                let diff = ((w[0] as i32 - b[0] as i32) + (w[1] as i32 - b[1] as i32) + (w[2] as i32 - b[2] as i32)) / 3;
                let a = (255 - diff).clamp(0, 255);
                if a == 0 {
                    continue;
                }
                let un = |c: u8| ((c as i32 * 255) / a).clamp(0, 255) as u8;
                *p = image::Rgba([un(b[2]), un(b[1]), un(b[0]), a as u8]);
            }
            *cache = Some(CursorImage { handle, img: Arc::new(img), hot: (ii.xHotspot as i32, ii.yHotspot as i32) });
        }
        let c = cache.as_ref()?;
        Some((c.img.clone(), ci.ptScreenPos.x - c.hot.0, ci.ptScreenPos.y - c.hot.1))
    }
}

/// Alpha-blends the cursor into a BGRA buffer whose top-left is at screen (ox, oy).
fn blend_cursor_bgra(buf: &mut [u8], region: Rect, img: &RgbaImage, cx: i32, cy: i32) {
    for (x, y, p) in img.enumerate_pixels() {
        let a = p[3] as u32;
        if a == 0 {
            continue;
        }
        let (bx, by) = (cx + x as i32 - region.x, cy + y as i32 - region.y);
        if bx < 0 || by < 0 || bx >= region.w || by >= region.h {
            continue;
        }
        let i = (by as usize * region.w as usize + bx as usize) * 4;
        for (k, c) in [p[2], p[1], p[0]].iter().enumerate() {
            buf[i + k] = ((*c as u32 * a + buf[i + k] as u32 * (255 - a)) / 255) as u8;
        }
    }
}

fn force_opaque(buf: &mut [u8]) {
    for p in buf.chunks_exact_mut(4) {
        p[3] = 255;
    }
}

// ------------------------------------------------------------------ DXGI desktop duplication

pub struct DxgiGrabber {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    output: IDXGIOutput1,
    staging: ID3D11Texture2D,
    out_rect: Rect,
    region: Rect,
    clean: Vec<u8>,
    composed: Vec<u8>,
    cursor: Option<(Arc<RgbaImage>, i32, i32)>,
    ready: bool,
}

unsafe impl Send for DxgiGrabber {}

impl DxgiGrabber {
    /// Creates a duplicator for the monitor fully containing `region`.
    pub fn new(region: Rect) -> Result<Self, String> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
            let mut ai = 0;
            while let Ok(adapter) = factory.EnumAdapters1(ai) {
                ai += 1;
                let mut oi = 0;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    oi += 1;
                    let Ok(desc) = output.GetDesc() else { continue };
                    let r = desc.DesktopCoordinates;
                    let or = Rect::from_ltrb(r.left, r.top, r.right, r.bottom);
                    if region.intersect(&or) != region {
                        continue;
                    }
                    let mut device = None;
                    let mut ctx = None;
                    D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).map_err(|e| e.to_string())?;
                    let device = device.ok_or("no device")?;
                    let ctx = ctx.ok_or("no context")?;
                    let output1: IDXGIOutput1 = output.cast().map_err(|e| e.to_string())?;
                    let dup = output1.DuplicateOutput(&device).map_err(|e| format!("DuplicateOutput: {e}"))?;
                    let staging = Self::make_staging(&device, region.w as u32, region.h as u32)?;
                    return Ok(DxgiGrabber {
                        device, ctx, dup, output: output1, staging, out_rect: or, region,
                        clean: vec![0; region.w as usize * region.h as usize * 4],
                        composed: Vec::new(), cursor: None, ready: false,
                    });
                }
            }
            Err("No single monitor contains this region (DXGI)".into())
        }
    }

    fn make_staging(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)).map_err(|e| e.to_string())? };
        tex.ok_or_else(|| "CreateTexture2D failed".into())
    }

    fn recreate(&mut self) -> Result<(), String> {
        unsafe {
            self.dup = self.output.DuplicateOutput(&self.device).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Updates the cursor-free pixels when a new desktop image arrives.
    fn grab_desktop(&mut self, timeout_ms: u32) -> Result<bool, String> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match self.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    self.recreate()?;
                    return Ok(false);
                }
                Err(e) => return Err(format!("AcquireNextFrame: {e}")),
            }
            let result = (|| -> Result<bool, String> {
                if self.ready && info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                    return Ok(false); // only the mouse moved
                }
                let tex: ID3D11Texture2D = res.ok_or("no resource")?.cast().map_err(|e| e.to_string())?;
                let b = D3D11_BOX {
                    left: (self.region.x - self.out_rect.x) as u32,
                    top: (self.region.y - self.out_rect.y) as u32,
                    front: 0,
                    right: (self.region.right() - self.out_rect.x) as u32,
                    bottom: (self.region.bottom() - self.out_rect.y) as u32,
                    back: 1,
                };
                self.ctx.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &tex, 0, Some(&b));
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.ctx.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(|e| e.to_string())?;
                let row = self.region.w as usize * 4;
                let src = mapped.pData as *const u8;
                if mapped.RowPitch as usize == row {
                    let s = std::slice::from_raw_parts(src, self.clean.len());
                    self.clean.copy_from_slice(s);
                } else {
                    for (y, dst) in self.clean.chunks_exact_mut(row).enumerate() {
                        let s = std::slice::from_raw_parts(src.add(y * mapped.RowPitch as usize), row);
                        dst.copy_from_slice(s);
                    }
                }
                self.ctx.Unmap(&self.staging, 0);
                Ok(true)
            })();
            let _ = self.dup.ReleaseFrame();
            result
        }
    }

    fn grab(&mut self, show_cursor: bool, timeout_ms: u32) -> Result<bool, String> {
        let mut changed = self.grab_desktop(timeout_ms)?;
        if !self.ready && !changed {
            // A static desktop may not present a DXGI frame before the first tick.
            let r = self.region;
            let mut initial = GdiSurface::new(r.w, r.h)?;
            if !initial.grab_screen(r.x, r.y) {
                return Err("Initial desktop capture failed".into());
            }
            self.clean.copy_from_slice(initial.bgra());
            changed = true;
        }
        if changed {
            force_opaque(&mut self.clean);
            self.ready = true;
        }
        let cursor = if show_cursor { current_cursor() } else { None }.filter(|(img, x, y)| {
            !self.region.intersect(&Rect::new(*x, *y, img.width() as i32, img.height() as i32)).is_empty()
        });
        let cursor_changed = match (&self.cursor, &cursor) {
            (None, None) => false,
            (Some((previous, px, py)), Some((img, x, y))) => !Arc::ptr_eq(previous, img) || px != x || py != y,
            _ => true,
        };
        if let Some((img, x, y)) = &cursor {
            if changed || self.cursor.is_none() {
                self.composed.clear();
                self.composed.extend_from_slice(&self.clean);
                blend_cursor_bgra(&mut self.composed, self.region, img, *x, *y);
            } else if let Some((previous, px, py)) = self.cursor.as_ref().filter(|_| cursor_changed) {
                // Restore only the old cursor's rows when the desktop pixels are unchanged.
                let old = Rect::new(*px, *py, previous.width() as i32, previous.height() as i32).intersect(&self.region);
                let stride = self.region.w as usize * 4;
                let x0 = (old.x - self.region.x) as usize * 4;
                let x1 = x0 + old.w as usize * 4;
                for y in old.y..old.bottom() {
                    let start = (y - self.region.y) as usize * stride;
                    self.composed[start + x0..start + x1].copy_from_slice(&self.clean[start + x0..start + x1]);
                }
                blend_cursor_bgra(&mut self.composed, self.region, img, *x, *y);
            }
        }
        self.cursor = cursor;
        Ok(changed || cursor_changed)
    }
}

/// Recording frame source: DXGI when possible, GDI otherwise.
pub enum Grabber {
    Dxgi(Box<DxgiGrabber>),
    Gdi(GdiSurface, Rect),
}

impl Grabber {
    pub fn new(region: Rect, prefer_dxgi: bool, force_gdi: bool) -> Result<Self, String> {
        if region.is_empty() {
            return Err("Empty capture area".into());
        }
        if prefer_dxgi && !force_gdi {
            match DxgiGrabber::new(region) {
                Ok(g) => return Ok(Grabber::Dxgi(Box::new(g))),
                Err(e) => crate::config::log::info(&format!("DXGI unavailable, using GDI: {e}")),
            }
        }
        Ok(Grabber::Gdi(GdiSurface::new(region.w, region.h)?, region))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Grabber::Dxgi(..) => "DXGI",
            Grabber::Gdi(..) => "GDI",
        }
    }

    /// Updates the captured BGRA frame and reports whether its pixels may have changed.
    pub fn grab(&mut self, cursor: bool, timeout_ms: u32) -> Result<bool, String> {
        match self {
            Grabber::Dxgi(g) => g.grab(cursor, timeout_ms),
            Grabber::Gdi(s, r) => {
                if !s.grab_screen(r.x, r.y) {
                    return Err("BitBlt failed".into());
                }
                if cursor {
                    draw_cursor_gdi(s.dc(), r.x, r.y);
                }
                force_opaque(s.bgra_mut());
                Ok(true)
            }
        }
    }

    pub fn frame(&self) -> &[u8] {
        match self {
            Grabber::Dxgi(g) if g.cursor.is_some() => &g.composed,
            Grabber::Dxgi(g) => &g.clean,
            Grabber::Gdi(s, _) => s.bgra(),
        }
    }
}

#[cfg(test)]
mod dxgi_test {
    #[test]
    #[ignore]
    fn dxgi_screenshot() {
        let m = crate::platform::monitors().into_iter().find(|m| m.primary).unwrap();
        let mut g = super::Grabber::new(m.rect, true, false).unwrap();
        for _ in 0..30 {
            if g.grab(false, 100).unwrap_or(false) {
                break;
            }
        }
        let mut buf = g.frame().to_vec();
        for p in buf.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        image::RgbaImage::from_raw(m.rect.w as u32, m.rect.h as u32, buf).unwrap().save(std::env::temp_dir().join("dxgi_shot.png")).unwrap();
        eprintln!("grabber: {}", g.name());
    }
}
