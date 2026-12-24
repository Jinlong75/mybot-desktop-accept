//! 截图。一个窗口一个窗口地要画面再拼起来，别的应用不可能漏进来，被挡住的地方也截得到。
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, IWICImagingFactory,
    WICBitmapEncoderNoCache,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_SET};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
use windows::core::PWSTR;

use crate::apps::{frame_of, is_small, windows};
use crate::overlay::screens;
use crate::support::*;

pub struct Shot {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
    /// 图对应屏幕上的哪一块。
    pub area: Rect,
    /// 截的时候这些窗口在哪。挪过就不能再按这张图点。
    pub places: Vec<(isize, Rect)>,
}

/// 一块内存里的画布，用完自己收拾。
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}
impl Canvas {
    fn new(w: i32, h: i32) -> Outcome<Self> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // 负数是从上往下存。
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|_| Problem("shot_failed"))?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bitmap.into());
            Ok(Self { dc, bitmap, old, bits: bits.cast(), w, h })
        }
    }
    fn fill(&self, at: Rect, color: u32) {
        unsafe {
            let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(color));
            let place =
                windows::Win32::Foundation::RECT { left: at.x, top: at.y, right: at.x + at.w, bottom: at.y + at.h };
            FillRect(self.dc, &place, brush);
            let _ = DeleteObject(brush.into());
        }
    }
    fn bytes(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4)
        }
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 这个应用现在露在外面的窗口，连菜单、下拉一起；最上面的在前。
pub fn places(app: &str) -> Vec<(isize, Rect)> {
    windows(true)
        .into_iter()
        .filter(|window| window.app == app && !is_small(window.hwnd))
        .map(|window| (window.hwnd.0 as isize, frame_of(window.hwnd)))
        .filter(|(_, frame)| frame.w > 20 && frame.h > 20)
        .collect()
}

pub fn capture(app: &str, secrets: &[Rect], max_width: i32) -> Outcome<Shot> {
    if is_locked() {
        return no("screen_locked");
    }
    let own = places(app);
    let Some((_, largest)) = own.iter().max_by_key(|(_, frame)| frame.size()) else { return no("no_window") };
    let all = own.iter().fold(Rect::default(), |sum, (_, frame)| sum.around(frame));
    // 只截主窗口所在的那个显示器。
    let area = screens()
        .iter()
        .map(|screen| screen.whole)
        .max_by_key(|whole| whole.both(largest).size())
        .map(|whole| whole.both(&all))
        .unwrap_or(all);
    if area.is_empty() {
        return no("no_window");
    }
    let canvas = Canvas::new(area.w, area.h)?;
    canvas.fill(Rect { x: 0, y: 0, w: area.w, h: area.h }, 0x0080_8080);
    for (hwnd, frame) in own.iter().rev() {
        paste(&canvas, HWND(*hwnd as *mut _), *frame, area)?;
    }
    for secret in secrets {
        let Rect { x, y, w, h } = *secret;
        if !secret.both(&area).is_empty() {
            canvas.fill(Rect { x: x - area.x - 2, y: y - area.y - 2, w: w + 4, h: h + 4 }, 0);
        }
    }
    let width = area.w.min(max_width.max(1));
    let height = (i64::from(area.h) * i64::from(width) / i64::from(area.w)).max(1) as i32;
    let data = if width == area.w {
        jpeg(canvas.bytes(), width, height)
    } else {
        let small = Canvas::new(width, height)?;
        unsafe {
            SetStretchBltMode(small.dc, HALFTONE);
            let _ = SetBrushOrgEx(small.dc, 0, 0, None);
            let _ = StretchBlt(small.dc, 0, 0, width, height, Some(canvas.dc), 0, 0, area.w, area.h, SRCCOPY);
        }
        jpeg(small.bytes(), width, height)
    }
    .map_err(|_| Problem("shot_failed"))?;
    Ok(Shot { data, width, height, area, places: own })
}

fn paste(canvas: &Canvas, hwnd: HWND, frame: Rect, area: Rect) -> Outcome<()> {
    // 连硬件加速画的内容也要（PW_RENDERFULLCONTENT）。
    const FULL: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    unsafe {
        let mut whole = windows::Win32::Foundation::RECT::default();
        // 刚好关掉的窗口跳过。
        if GetWindowRect(hwnd, &mut whole).is_err() {
            return Ok(());
        }
        let whole = Rect::from(whole);
        if whole.is_empty() {
            return Ok(());
        }
        let page = Canvas::new(whole.w, whole.h)?;
        if !PrintWindow(hwnd, page.dc, FULL).as_bool() && !PrintWindow(hwnd, page.dc, PRINT_WINDOW_FLAGS(0)).as_bool() {
            return no("shot_failed");
        }
        let _ = BitBlt(
            canvas.dc,
            frame.x - area.x,
            frame.y - area.y,
            frame.w,
            frame.h,
            Some(page.dc),
            frame.x - whole.x,
            frame.y - whole.y,
            SRCCOPY,
        );
    }
    Ok(())
}

fn jpeg(pixels: &[u8], width: i32, height: i32) -> windows::core::Result<Vec<u8>> {
    let stride = (width as usize * 3).div_ceil(4) * 4;
    let mut rows = vec![0u8; stride * height as usize];
    for (line, from) in rows.chunks_exact_mut(stride).zip(pixels.chunks_exact(width as usize * 4)) {
        for (to, from) in line.chunks_exact_mut(3).zip(from.chunks_exact(4)) {
            to.copy_from_slice(&from[..3]);
        }
    }
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = SHCreateMemStream(None).ok_or_else(windows::core::Error::empty)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        if let Some(options) = &options {
            let mut name = to_wide("ImageQuality");
            let quality = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            let _ = options.Write(1, &quality, &VARIANT::from(0.75f32));
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(width as u32, height as u32)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(height as u32, stride as u32, &rows)?;
        frame.Commit()?;
        encoder.Commit()?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![];
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut got = 0;
            stream.Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut got)).ok()?;
            if got == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&part[..got as usize]);
        }
    }
}

pub fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let bits = part.iter().enumerate().fold(0u32, |sum, (i, byte)| sum | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64() {
        for (plain, coded) in [("", ""), ("M", "TQ=="), ("My", "TXk="), ("MyB", "TXlC"), ("MyBot", "TXlCb3Q=")] {
            assert_eq!(super::base64(plain.as_bytes()), coded);
        }
    }
}
