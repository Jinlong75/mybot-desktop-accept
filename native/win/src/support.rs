use std::io::Write;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel,
};
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW,
    WTSSessionInfoEx,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::PWSTR;

/// 做不到时的原因代码，说法在 src/main/agent/reasons.ts。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Problem(pub &'static str);
pub type Outcome<T> = Result<T, Problem>;

pub fn no<T>(code: &'static str) -> Outcome<T> {
    Err(Problem(code))
}

/// 一次请求里的东西。
pub struct Request(pub Map<String, Value>);
impl Request {
    pub fn text(&self, key: &str) -> Outcome<&str> {
        self.0.get(key).and_then(Value::as_str).ok_or(Problem("bad_request"))
    }
    pub fn maybe(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }
    pub fn number(&self, key: &str) -> Option<f64> {
        self.0.get(key).and_then(Value::as_f64)
    }
    pub fn on(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool) == Some(true)
    }
}

static OUTPUT: Mutex<()> = Mutex::new(());
pub fn emit(value: &Value) {
    let _one = OUTPUT.lock();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}").and_then(|()| out.flush());
}

/// 给开发的人看的，MyBot 不读。没有标准错误时写不进去，不能因此崩掉。
pub fn log(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

pub fn answer(id: i64, result: Outcome<Value>) {
    emit(&match result {
        Ok(mut value) => {
            value["id"] = json!(id);
            value["ok"] = json!(true);
            value
        }
        Err(Problem(code)) => json!({ "id": id, "ok": false, "error": code }),
    });
}

/// Windows 不用另外授权，只有锁没锁屏要看。
pub fn permissions() -> Value {
    json!({ "accessibility": true, "screen": true, "locked": is_locked() })
}

/// 锁屏了，或者正在显示“是否允许更改设备”那种整屏变暗的确认。
pub fn is_locked() -> bool {
    unsafe {
        let Ok(desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else {
            return true;
        };
        let mut name = [0u16; 64];
        let read = GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            None,
        );
        let _ = CloseDesktop(desk);
        if read.is_ok() && !wide(&name).eq_ignore_ascii_case("default") {
            return true;
        }
        // 锁屏的头一个画面还在平常的桌面上，要另外问。
        let mut data = PWSTR::null();
        let mut size = 0;
        if WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut size,
        )
        .is_err()
            || data.is_null()
        {
            return false;
        }
        let locked = size as usize >= size_of::<WTSINFOEXW>() && {
            let info = data.0.cast::<WTSINFOEXW>().read_unaligned();
            // 0 是锁着，1 是没锁。
            info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags == 0
        };
        WTSFreeMemory(data.0.cast());
        locked
    }
}

/// 到第一个 0 为止。
pub fn wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())])
}
pub fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn integrity(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut buffer = [0u64; 32];
        let mut size = 0;
        let read = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.ok()?;
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        Some(*GetSidSubAuthority(sid, u32::from(count.max(1)) - 1))
    }
}

/// 比 MyBot 权限高的程序（用管理员身份打开的）：系统不让碰，发过去的点击也会被丢掉。
/// 连它是什么权限都问不到时，也当作更高。
pub fn is_elevated(pid: u32) -> bool {
    unsafe {
        let own = integrity(GetCurrentProcess());
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true;
        };
        let theirs = integrity(process);
        let _ = CloseHandle(process);
        match (theirs, own) {
            (Some(theirs), Some(own)) => theirs > own,
            _ => true,
        }
    }
}

pub fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}
/// 反复看，直到成立或超时。
pub fn until(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if done() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        wait(40);
    }
}

/// 屏幕上的一块，单位是真实像素；多个显示器连在一起算，左边的显示器是负数。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl From<windows::Win32::Foundation::RECT> for Rect {
    fn from(r: windows::Win32::Foundation::RECT) -> Self {
        Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
    }
}
impl Rect {
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn middle(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn has(&self, (x, y): (i32, i32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn both(&self, other: &Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let w = (self.x + self.w).min(other.x + other.w) - x;
        let h = (self.y + self.h).min(other.y + other.h) - y;
        if w <= 0 || h <= 0 { Rect::default() } else { Rect { x, y, w, h } }
    }
    pub fn around(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect { x, y, w: (self.x + self.w).max(other.x + other.w) - x, h: (self.y + self.h).max(other.y + other.h) - y }
    }
    pub fn size(&self) -> i64 {
        i64::from(self.w.max(0)) * i64::from(self.h.max(0))
    }
    pub fn near(&self, other: &Rect) -> bool {
        [self.x - other.x, self.y - other.y, self.w - other.w, self.h - other.h].iter().all(|gap| gap.abs() < 2)
    }
    pub fn list(&self) -> Value {
        json!([self.x, self.y, self.w, self.h])
    }
}
