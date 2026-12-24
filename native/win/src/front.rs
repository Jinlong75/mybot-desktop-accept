//! 用户现在用着的应用，和快捷键什么时候松开。
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use regex::RegexBuilder;
use serde_json::{Value, json};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::IUIAutomationElement;
use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};

use crate::apps::*;
use crate::input::Combo;
use crate::support::*;
use crate::tree::{Automation, look, selected_text};

const TEXT_MAX: usize = 4000;

/// 用户正在用的窗口。最上面的是 MyBot 自己（刚点过悬浮条）时，看它下面那个。
fn ahead() -> Option<Window> {
    let top = foreground()?;
    // 点在桌面、任务栏上：没有在用哪个应用。
    if is_shell(top.hwnd) {
        return None;
    }
    if !is_ours(top.pid) {
        return Some(top);
    }
    windows(false).into_iter().find(|window| !is_ours(window.pid) && !is_small(window.hwnd))
}

/// 先只说是哪个；MyBot 看过名单、确认能看以后再点名要，才给标题和选中的文字。
pub fn run(auto: &Automation, request: &Request) -> Outcome<Value> {
    if is_locked() {
        return no("screen_locked");
    }
    let Some(window) = ahead().filter(|window| !is_untouchable(window.pid, &window.app)) else {
        return Ok(json!({ "none": true }));
    };
    let mut out = json!({ "app": window.app, "name": name_of(&window) });
    let Some(asked) = request.maybe("detail") else { return Ok(out) };
    // 确认之后用户换了应用：不给，免得给出没问过的那个。
    if asked != window.app {
        return no("changed");
    }
    out["title"] = json!(clip(&title_of(window.hwnd), 300));
    if is_elevated(window.pid) {
        return Ok(out);
    }
    if let Some(text) = selected(auto, &window, request.maybe("secret")).filter(|text| !text.is_empty()) {
        if text.chars().count() > TEXT_MAX {
            out["cut"] = json!(true);
        }
        out["selected"] = json!(clip(&text, TEXT_MAX));
    }
    Ok(out)
}

/// 光标在哪个控件里。窗口不在最前面时，看它自己记着的那个。
pub fn focused(auto: &Automation, window: &Window) -> Option<IUIAutomationElement> {
    let is_here = |element: &IUIAutomationElement| auto.root_window(element) == Some(window.hwnd);
    if let Some(found) = unsafe { auto.api.GetFocusedElement() }.ok().filter(is_here) {
        return Some(found);
    }
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(window.hwnd, None), &mut info) }.ok()?;
    let inner = info.hwndFocus;
    (inner != HWND::default() && root_of(inner) == window.hwnd).then(|| auto.window(inner))?
}

/// 密码、验证码框里的一个字都不给。
fn selected(auto: &Automation, window: &Window, secret: Option<&str>) -> Option<String> {
    let focus = focused(auto, window)?;
    let node = look(&focus, true)?;
    if node.secure || is_secret(&format!("{} {}", node.name, node.hint), secret) {
        return None;
    }
    // 网页里选中的字记在整页上，不在某个框里。
    auto.upward(&focus, 12).iter().find_map(|item| selected_text(item, TEXT_MAX + 1).filter(|text| !text.is_empty()))
}
/// 哪些框只有用户自己能看，说法由 MyBot 传进来。没传或者写错了都当作不能看。
fn is_secret(text: &str, pattern: Option<&str>) -> bool {
    pattern
        .and_then(|pattern| RegexBuilder::new(pattern).case_insensitive(true).build().ok())
        .is_none_or(|rule| rule.is_match(text))
}

/// 第几次盯；换了就不管上一次的。
static TURN: AtomicU64 = AtomicU64::new(0);
static LAST: Mutex<()> = Mutex::new(());

/// 按住说话：盯着传进来的那几个键什么时候松开。
pub fn hold(request: &Request) -> Outcome<Value> {
    if request.on("off") {
        unhold();
        return Ok(json!({}));
    }
    let keys = request.text("keys")?.to_string();
    let combo = Combo::parse(&keys)?;
    let limit = Duration::from_millis(request.number("ms").unwrap_or(60_000.0).clamp(100.0, 300_000.0) as u64);
    let mine = {
        let _one = LAST.lock().unwrap();
        TURN.fetch_add(1, Ordering::SeqCst) + 1
    };
    if !combo.is_down() {
        return Ok(json!({ "held": false }));
    }
    std::thread::spawn(move || {
        let end = Instant::now() + limit;
        let why = loop {
            wait(10);
            if !combo.is_down() {
                break "up";
            }
            if Instant::now() > end {
                break "timeout";
            }
        };
        let _one = LAST.lock().unwrap();
        if TURN.load(Ordering::SeqCst) == mine {
            emit(&json!({ "event": "released", "keys": keys, "why": why }));
        }
    });
    Ok(json!({ "held": true }))
}
/// 不盯了，也不再报松开。
pub fn unhold() {
    let _one = LAST.lock().unwrap();
    TURN.fetch_add(1, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::is_secret;

    /// 和 src/main/desktop/classify.ts 里的 SECRET_FIELD 一样写法的都要认得。
    #[test]
    fn secrets() {
        let rule = Some(r"密码|验证码|\b(?:password|one.time code|cvv)\b");
        for yes in ["登录密码 ", "Password", "One-time code"] {
            assert!(is_secret(yes, rule), "{yes}");
        }
        assert!(!is_secret("收件人 passwords", rule));
        assert!(is_secret("收件人", None));
        assert!(is_secret("收件人", Some("(")));
    }
}
