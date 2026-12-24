//! 每个显示器四周的细边框，和主显示器上方那条状态。边框不挡点击，截图里也没有它。
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};

use serde_json::json;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

use crate::support::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Hidden,
    Working,
    Paused,
    Ask,
}
struct Face {
    mode: Mode,
    working: String,
    paused: String,
    ask: String,
    go: String,
    stop: String,
}
static FACE: Mutex<Face> = Mutex::new(Face {
    mode: Mode::Hidden,
    working: String::new(),
    paused: String::new(),
    ask: String::new(),
    go: String::new(),
    stop: String::new(),
});
/// 收消息的那个看不见的窗口。画画都在主线程做。
static CENTER: AtomicIsize = AtomicIsize::new(0);
static SHOWN: Mutex<Vec<isize>> = Mutex::new(Vec::new());
const REDRAW: u32 = WM_APP + 1;

const BLUE: COLORREF = COLORREF(0x00F0_7A1F);
const ORANGE: COLORREF = COLORREF(0x000A_8CF0);

pub fn say(request: &Request) {
    let words = request.0.get("words").and_then(|words| words.as_object());
    let word = |key: &str| words.and_then(|w| w.get(key)?.as_str()).unwrap_or_default().to_string();
    let mut face = FACE.lock().unwrap();
    (face.working, face.paused, face.ask) = (word("working"), word("paused"), word("ask"));
    (face.go, face.stop) = (word("go"), word("stop"));
}
pub fn show(mode: Mode) {
    let mut face = FACE.lock().unwrap();
    if std::mem::replace(&mut face.mode, mode) != mode {
        drop(face);
        let center = HWND(CENTER.load(Ordering::SeqCst) as *mut _);
        let _ = unsafe { PostMessageW(Some(center), REDRAW, WPARAM(0), LPARAM(0)) };
    }
}

/// 主线程一直在这里。
pub fn run() {
    unsafe {
        let own = GetModuleHandleW(None).unwrap_or_default().into();
        let class = |name, proc: WNDPROC| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: proc,
                hInstance: own,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: name,
                ..Default::default()
            })
        };
        class(w!("MyBotCenter"), Some(center));
        class(w!("MyBotBorder"), Some(border));
        class(w!("MyBotStatus"), Some(status));
        // 要收到“显示器变了”，不能用只收消息的窗口。
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("MyBotCenter"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(own),
            None,
        );
        CENTER.store(window.map(|window| window.0 as isize).unwrap_or(0), Ordering::SeqCst);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn center(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        REDRAW | WM_DISPLAYCHANGE => draw(),
        _ => return unsafe { DefWindowProcW(hwnd, message, w, l) },
    }
    LRESULT(0)
}

#[derive(Clone, Copy)]
pub struct Screen {
    pub whole: Rect,
    /// 去掉任务栏。
    pub work: Rect,
    pub main: bool,
    pub dpi: i32,
}
pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let (mut x, mut y) = (96, 96);
                let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                (*(list.0 as *mut Vec<Screen>)).push(Screen {
                    whole: info.rcMonitor.into(),
                    work: info.rcWork.into(),
                    main: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                    dpi: x.max(96) as i32,
                });
            }
        }
        true.into()
    }
    let mut list: Vec<Screen> = vec![];
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize)) };
    list
}

const FLOATING: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYERED.0);

fn draw() {
    unsafe {
        for window in std::mem::take(&mut *SHOWN.lock().unwrap()) {
            let _ = DestroyWindow(HWND(window as *mut _));
        }
        let mode = FACE.lock().unwrap().mode;
        if mode == Mode::Hidden {
            return;
        }
        let own = Some(GetModuleHandleW(None).unwrap_or_default().into());
        let open = |class, style, at: Rect, region: HRGN| {
            let window = CreateWindowExW(style, class, w!(""), WS_POPUP, at.x, at.y, at.w, at.h, None, None, own, None)
                .unwrap_or_default();
            SetWindowRgn(window, Some(region), false);
            let _ = SetLayeredWindowAttributes(window, COLORREF(0), 235, LWA_ALPHA);
            // 截图和录屏里都没有它。
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            SHOWN.lock().unwrap().push(window.0 as isize);
        };
        for Screen { whole, main, work, dpi } in screens() {
            let edge = 3 * dpi / 96;
            let ring = CreateRectRgn(0, 0, whole.w, whole.h);
            let hole = CreateRectRgn(edge, edge, whole.w - edge, whole.h - edge);
            CombineRgn(Some(ring), Some(ring), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
            open(w!("MyBotBorder"), FLOATING | WS_EX_TRANSPARENT, whole, ring);
            if main {
                let Layout { size, .. } = layout(dpi);
                let at = Rect { x: work.x + (work.w - size.0) / 2, y: work.y + 8 * dpi / 96, w: size.0, h: size.1 };
                let round = 20 * dpi / 96;
                // 只有问要不要继续时才能点，平时点穿过去。
                let style = if mode == Mode::Ask { FLOATING } else { FLOATING | WS_EX_TRANSPARENT };
                open(w!("MyBotStatus"), style, at, CreateRoundRectRgn(0, 0, size.0 + 1, size.1 + 1, round, round));
            }
        }
    }
}

struct Layout {
    size: (i32, i32),
    text: String,
    text_at: Rect,
    go: Option<(String, Rect)>,
    stop: Option<(String, Rect)>,
}
fn font(dpi: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -14 * dpi / 96,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        )
    }
}
fn layout(dpi: i32) -> Layout {
    let face = FACE.lock().unwrap();
    let px = |n: i32| n * dpi / 96;
    let width = |text: &str| unsafe {
        if text.is_empty() {
            return 0;
        }
        let dc = GetDC(None);
        let font = font(dpi);
        let old = SelectObject(dc, font.into());
        let mut size = SIZE::default();
        let letters: Vec<u16> = text.encode_utf16().collect();
        let _ = GetTextExtentPoint32W(dc, &letters, &mut size);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        ReleaseDC(None, dc);
        size.cx
    };
    let text = match face.mode {
        Mode::Paused => &face.paused,
        Mode::Ask => &face.ask,
        _ => &face.working,
    }
    .clone();
    let height = px(if face.mode == Mode::Ask { 44 } else { 34 });
    let text_at = Rect { x: px(30), y: 0, w: width(&text) + px(2), h: height };
    let mut x = text_at.x + text_at.w + px(14);
    let mut button = |word: &String| {
        let at = Rect { x, y: px(8), w: width(word) + px(24), h: height - px(16) };
        x += at.w + px(8);
        Some((word.clone(), at))
    };
    let (go, stop) = if face.mode == Mode::Ask { (button(&face.go), button(&face.stop)) } else { (None, None) };
    let end = if face.mode == Mode::Ask { x + px(2) } else { x };
    Layout { size: (end, height), text, text_at, go, stop }
}

fn color() -> COLORREF {
    if FACE.lock().unwrap().mode == Mode::Working { BLUE } else { ORANGE }
}
unsafe extern "system" fn border(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let brush = CreateSolidBrush(color());
            FillRect(dc, &paint.rcPaint, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &paint);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, message, w, l)
    }
}

fn dpi_of(hwnd: HWND) -> i32 {
    unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96) as i32
}
unsafe extern "system" fn status(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONUP => {
                let at = ((l.0 & 0xFFFF) as i16 as i32, (l.0 >> 16 & 0xFFFF) as i16 as i32);
                let Layout { go, stop, .. } = layout(dpi_of(hwnd));
                for (button, go) in [(go, true), (stop, false)] {
                    if button.is_some_and(|(_, place)| place.has(at)) {
                        emit(&json!({ "event": "choice", "go": go }));
                    }
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                paint_status(dc, dpi_of(hwnd));
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, w, l)
    }
}
unsafe fn paint_status(dc: HDC, dpi: i32) {
    unsafe {
        let Layout { size, text, text_at, go, stop } = layout(dpi);
        let px = |n: i32| n * dpi / 96;
        let shape = |at: Rect, fill: COLORREF, line: COLORREF, round: i32| {
            let brush = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, 1, line);
            let (a, b) = (SelectObject(dc, brush.into()), SelectObject(dc, pen.into()));
            let _ = RoundRect(dc, at.x, at.y, at.x + at.w, at.y + at.h, round, round);
            SelectObject(dc, a);
            SelectObject(dc, b);
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(pen.into());
        };
        const WHITE: COLORREF = COLORREF(0x00FF_FFFF);
        const INK: COLORREF = COLORREF(0x001A_1A1A);
        const LINE: COLORREF = COLORREF(0x00D0_D0D0);
        shape(Rect { x: 0, y: 0, w: size.0, h: size.1 }, WHITE, LINE, px(20));
        shape(Rect { x: px(14), y: size.1 / 2 - px(4), w: px(8), h: px(8) }, color(), color(), px(8));
        let font = font(dpi);
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        let write = |text: &str, at: Rect, ink: COLORREF, how: DRAW_TEXT_FORMAT| {
            // 没有字时交出去的是个空地址，系统画的时候会崩。
            if text.is_empty() {
                return;
            }
            SetTextColor(dc, ink);
            let mut letters: Vec<u16> = text.encode_utf16().collect();
            let mut at = RECT { left: at.x, top: at.y, right: at.x + at.w, bottom: at.y + at.h };
            DrawTextW(dc, &mut letters, &mut at, how | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        };
        write(&text, text_at, INK, DT_LEFT);
        if let Some((word, at)) = go {
            shape(at, INK, INK, px(10));
            write(&word, at, WHITE, DT_CENTER);
        }
        if let Some((word, at)) = stop {
            shape(at, WHITE, LINE, px(10));
            write(&word, at, INK, DT_CENTER);
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}
