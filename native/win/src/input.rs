//! 发鼠标键盘。都带记号，用户的手一动就能分清是谁。
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, WHEEL_DELTA,
};

use crate::support::*;

/// 自己发出的事件都带这个记号，不会被当成用户在动。
pub const OWN: usize = 0x4D79_426F;

fn send(inputs: &[INPUT]) -> bool {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}
fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: OWN },
        },
    }
}
fn key(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(code), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: OWN },
        },
    }
}

/// 什么都不做的一下。系统只让“刚有过输入”的程序把别的窗口叫到前面。
pub fn nudge() {
    send(&[mouse(MOUSE_EVENT_FLAGS(0), 0, 0, 0)]);
}

fn cursor() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}
/// 几个显示器拼成的大桌面换算成 0～65535，各显示器缩放不同也不会偏。
pub fn on_desktop((x, y): (i32, i32), desktop: Rect) -> (i32, i32) {
    let scale = |at: i32, from: i32, size: i32| {
        let size = i64::from(size.max(2));
        // 取像素正中，来回换算才不会差一格。
        (((i64::from(at - from) * 2 + 1) * 65536) / (size * 2)) as i32
    };
    (scale(x, desktop.x, desktop.w), scale(y, desktop.y, desktop.h))
}
fn move_to(place: (i32, i32)) {
    let desktop = unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    };
    let (x, y) = on_desktop(place, desktop);
    send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, x, y, 0)]);
}

pub fn click(place: (i32, i32), count: u32, right: bool) {
    let back = cursor();
    move_to(place);
    wait(30);
    // 左撇子把左右键对调过的，要反着发。
    let right = right != (unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0);
    let (down, up) =
        if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
    for _ in 0..count.max(1) {
        send(&[mouse(down, 0, 0, 0)]);
        wait(20);
        send(&[mouse(up, 0, 0, 0)]);
        wait(20);
    }
    wait(50);
    // 鼠标放回原处。
    move_to(back);
}

pub fn wheel(place: (i32, i32), notches: i32) {
    let back = cursor();
    move_to(place);
    wait(30);
    for _ in 0..notches.abs().min(100) {
        send(&[mouse(MOUSEEVENTF_WHEEL, 0, 0, -notches.signum() * WHEEL_DELTA as i32)]);
        wait(15);
    }
    move_to(back);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Combo {
    pub code: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}
impl Combo {
    /// “ctrl+shift+n” 这样的写法。
    pub fn parse(text: &str) -> Outcome<Self> {
        let text = text.to_lowercase();
        let mut parts: Vec<&str> = text.split('+').collect();
        let code = parts.pop().and_then(code_of).ok_or(Problem("bad_key"))?;
        let mut combo = Combo { code, ctrl: false, alt: false, shift: false, win: false };
        for part in parts {
            match part {
                "ctrl" => combo.ctrl = true,
                "alt" => combo.alt = true,
                "shift" => combo.shift = true,
                "win" | "cmd" => combo.win = true,
                _ => return no("bad_key"),
            }
        }
        Ok(combo)
    }
    fn held(&self) -> Vec<u16> {
        [(self.ctrl, VK_LCONTROL), (self.alt, VK_LMENU), (self.shift, VK_LSHIFT), (self.win, VK_LWIN)]
            .into_iter()
            .filter_map(|(on, key)| on.then_some(key.0))
            .collect()
    }
    pub fn press(&self) {
        let held = self.held();
        for code in &held {
            stroke(*code, true);
        }
        wait(10);
        stroke(self.code, true);
        wait(20);
        stroke(self.code, false);
        for code in held.iter().rev() {
            stroke(*code, false);
        }
        wait(20);
    }
    /// 用户是不是正按着这几个键。只查这几个，别的键看不到。
    pub fn is_down(&self) -> bool {
        let down = |code: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(code.0)) } < 0;
        down(VIRTUAL_KEY(self.code))
            && (!self.ctrl || down(VK_CONTROL))
            && (!self.alt || down(VK_MENU))
            && (!self.shift || down(VK_SHIFT))
            && (!self.win || down(VK_LWIN) || down(VK_RWIN))
    }
}
/// 方向键这几个和小键盘共用编号，要说明是哪一个。
fn is_extended(code: u16) -> bool {
    [VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE, VK_LWIN]
        .iter()
        .any(|key| key.0 == code)
}
fn stroke(code: u16, down: bool) {
    let scan = unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(code) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    send(&[key(code, scan, flags)]);
}

fn code_of(name: &str) -> Option<u16> {
    let known = match name {
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "escape" => VK_ESCAPE,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "," => VK_OEM_COMMA,
        "." => VK_OEM_PERIOD,
        "/" => VK_OEM_2,
        ";" => VK_OEM_1,
        "'" => VK_OEM_7,
        "[" => VK_OEM_4,
        "]" => VK_OEM_6,
        "=" => VK_OEM_PLUS,
        "-" => VK_OEM_MINUS,
        _ => {
            let mut letters = name.chars();
            let (first, rest) = (letters.next()?, letters.as_str());
            if rest.is_empty() && first.is_ascii_alphanumeric() {
                return Some(first.to_ascii_uppercase() as u16);
            }
            let number: u16 = rest.parse().ok().filter(|n| first == 'f' && (1..=12).contains(n))?;
            return Some(VK_F1.0 + number - 1);
        }
    };
    Some(known.0)
}

/// 直接送字，不经过键盘布局和拼音输入法。每一小段前 check 一次，用户一动就停在那里。
pub fn type_text(text: &str, check: impl Fn() -> Outcome<()>) -> Outcome<()> {
    let enter = Combo::parse("enter")?;
    for (index, line) in text.replace("\r\n", "\n").split(['\n', '\r']).enumerate() {
        if index > 0 {
            check()?;
            enter.press();
        }
        let letters: Vec<char> = line.chars().collect();
        for part in letters.chunks(12) {
            check()?;
            let mut inputs = vec![];
            for unit in part.iter().collect::<String>().encode_utf16() {
                inputs.push(key(0, unit, KEYEVENTF_UNICODE));
                inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
            if !send(&inputs) {
                return no("failed");
            }
            wait(20);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos() {
        let combo = Combo::parse("Ctrl+Shift+Space").unwrap();
        assert!(combo.ctrl && combo.shift && !combo.alt && combo.code == VK_SPACE.0);
        assert_eq!(Combo::parse("alt+f4").unwrap().code, VK_F4.0);
        assert_eq!(Combo::parse("a").unwrap().code, 0x41);
        for bad in ["", "ctrl+", "hyper+a", "f13", "ctrl+啊", "ab"] {
            assert_eq!(Combo::parse(bad), Err(Problem("bad_key")), "{bad}");
        }
    }

    /// 系统把 0～65535 换回像素的算法是 v * 宽 / 65536。
    #[test]
    fn places_survive_the_round_trip() {
        for desktop in [
            Rect { x: 0, y: 0, w: 1920, h: 1080 },
            // 左边一个 150% 的 4K，右边一个 125% 的。
            Rect { x: -3840, y: -300, w: 6400, h: 2460 },
        ] {
            for x in desktop.x..desktop.x + desktop.w {
                let (v, _) = on_desktop((x, desktop.y), desktop);
                assert_eq!(i64::from(v) * i64::from(desktop.w) / 65536 + i64::from(desktop.x), i64::from(x));
            }
        }
    }
}
