//! 用户一动就停手。只在操作期间监听，平时什么都不收。
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_MOUSEMOVE, WM_QUIT, WM_SYSKEYUP,
};

use crate::input::OWN;
use crate::overlay::{self, Mode};
use crate::support::*;

struct State {
    active: bool,
    held: bool,
    stopped: bool,
    asked: bool,
    touched: Instant,
    held_at: Instant,
    /// 刚点了批准或“接着做”，手还在鼠标上，这一小会儿的挪动不算。
    grace: Instant,
    travelled: f64,
    at: Option<(i32, i32)>,
    escape: Option<Instant>,
    escape_down: bool,
    /// 到这一刻为止，程序发出来的鼠标键盘算自己的，见 ours。
    ours: Instant,
}
impl State {
    /// 带记号的是自己发的。injected 是说这一下由程序发出，不是手按的。
    fn is_own(&self, mark: usize, injected: bool) -> bool {
        mark == OWN || injected && Instant::now() < self.ours
    }
}
static STATE: Mutex<Option<State>> = Mutex::new(None);
/// begin 和 end 一次只做一个，免得边框和监听留在那里。
static TURN: Mutex<()> = Mutex::new(());
static THREAD: AtomicU32 = AtomicU32::new(0);

fn with<T>(body: impl FnOnce(&mut State) -> T) -> T {
    let mut state = STATE.lock().unwrap();
    let now = Instant::now();
    body(state.get_or_insert(State {
        active: false,
        held: false,
        stopped: false,
        asked: false,
        touched: now,
        held_at: now,
        grace: now,
        travelled: 0.0,
        at: None,
        escape: None,
        escape_down: false,
        ours: now,
    }))
}

/// 请系统替我们按一下时用。点开菜单这类，系统会自己发几个没有记号的键，不能当成用户在动。
/// 对方迟迟不回话时只算头一秒；手按的键任何时候都算用户的。
pub fn ours<T>(body: impl FnOnce() -> T) -> T {
    with(|state| state.ours = Instant::now() + Duration::from_secs(1));
    let out = body();
    with(|state| state.ours = Instant::now() + Duration::from_millis(150));
    out
}

/// 往外说话不能卡住监听，不然用户的鼠标键盘会跟着卡。
fn say(value: Value) {
    static VOICE: OnceLock<Mutex<Sender<Value>>> = OnceLock::new();
    let voice = VOICE.get_or_init(|| {
        let (send, receive) = channel::<Value>();
        std::thread::spawn(move || receive.iter().for_each(|value| emit(&value)));
        Mutex::new(send)
    });
    let _ = voice.lock().unwrap().send(value);
}

/// 每个动作前都问一次。
pub fn check() -> Outcome<()> {
    if is_locked() {
        return no("screen_locked");
    }
    // 用户正在用管理员身份打开的程序时，系统不把那里的鼠标键盘告诉我们，只好当作他在用。
    if with(|state| state.active && !state.held) && crate::apps::foreground().is_some_and(|w| is_elevated(w.pid)) {
        hold("mouse", 0);
    }
    let (active, held, stopped) = with(|state| (state.active, state.held, state.stopped));
    match () {
        () if stopped => no("stopped"),
        () if held => no("user_active"),
        () if !active => no("not_started"),
        () => Ok(()),
    }
}
/// MyBot 退出时：不再开始新的动作。
pub fn quit() {
    with(|state| state.stopped = true);
}

pub fn begin() -> Outcome<()> {
    let _turn = TURN.lock().unwrap();
    if with(|state| state.active) {
        return Ok(());
    }
    with(|state| {
        state.held = false;
        state.stopped = false;
        state.asked = false;
        state.travelled = 0.0;
        state.at = None;
        state.grace = Instant::now() + Duration::from_secs(1);
        state.escape = None;
    });
    let (ready, started) = channel();
    std::thread::spawn(move || unsafe {
        // 只看不改：事件原样放行，平时怎么用还怎么用。
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
        let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
        let made = mouse.is_ok() && keys.is_ok();
        if made {
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            with(|state| state.active = true);
        }
        let _ = ready.send(made);
        if made {
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {}
        }
        for hook in [mouse, keys].into_iter().flatten() {
            let _ = UnhookWindowsHookEx(hook);
        }
    });
    // 看不到用户有没有动，就不操作。
    if started.recv() != Ok(true) {
        return no("failed");
    }
    let mine = THREAD.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        while THREAD.load(Ordering::SeqCst) == mine {
            tick();
            wait(250);
        }
    });
    overlay::show(Mode::Working);
    Ok(())
}
fn tick() {
    let away = is_locked();
    let quiet = with(|state| {
        // 锁着的时候没人可问，解锁以后再数 3 秒。
        if away {
            state.touched = Instant::now();
        }
        let yes = state.held && !state.asked && !state.stopped && state.touched.elapsed() >= Duration::from_secs(3);
        state.asked |= yes;
        yes
    });
    if quiet {
        overlay::show(Mode::Ask);
        say(json!({ "event": "quiet" }));
    }
    if away {
        hold("locked", 0);
    }
}

pub fn end() {
    let _turn = TURN.lock().unwrap();
    let thread = THREAD.swap(0, Ordering::SeqCst);
    with(|state| {
        state.active = false;
        state.held = false;
    });
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
    overlay::show(Mode::Hidden);
}

/// 用户点了接着做。
pub fn go() {
    let on = with(|state| {
        state.held = false;
        state.asked = false;
        state.travelled = 0.0;
        state.grace = Instant::now() + Duration::from_secs(1);
        state.active && !state.stopped
    });
    if on {
        overlay::show(Mode::Working);
    }
}

/// time 是系统记的这一下发生的时刻，0 表示没有。
fn hold(why: &str, time: u32) {
    let first = with(|state| {
        state.touched = Instant::now();
        if state.held || !state.active {
            return false;
        }
        state.held = true;
        state.held_at = Instant::now();
        state.asked = false;
        true
    });
    if !first {
        return;
    }
    // 从用户动手到停下来过了多久，验收时看。
    let lag = if time == 0 { 0 } else { unsafe { GetTickCount() }.wrapping_sub(time) };
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|now| now.as_millis() as u64).unwrap_or(0);
    say(json!({ "event": "user", "why": why, "at": at, "lag": lag }));
    overlay::show(Mode::Paused);
}

unsafe extern "system" fn on_mouse(code: i32, kind: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let event = &*(data.0 as *const MSLLHOOKSTRUCT);
            let own = with(|state| state.is_own(event.dwExtraInfo, event.flags & LLMHF_INJECTED != 0));
            if kind.0 as u32 == WM_MOUSEMOVE {
                let counts = with(|state| {
                    let to = (event.pt.x, event.pt.y);
                    let from = state.at.replace(to);
                    if own || Instant::now() < state.grace {
                        return false;
                    }
                    let Some(from) = from else { return false };
                    state.travelled += f64::hypot(f64::from(to.0 - from.0), f64::from(to.1 - from.1));
                    state.travelled >= 3.0
                });
                if counts {
                    hold("mouse", event.time);
                }
            } else if !own {
                hold("mouse", event.time);
            }
        }
        CallNextHookEx(None, code, kind, data)
    }
}

unsafe extern "system" fn on_key(code: i32, kind: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let event = &*(data.0 as *const KBDLLHOOKSTRUCT);
            let injected = event.flags.contains(LLKHF_INJECTED);
            if !with(|state| state.is_own(event.dwExtraInfo, injected)) {
                pressed(kind.0 as u32, event);
            }
        }
        CallNextHookEx(None, code, kind, data)
    }
}
fn pressed(kind: u32, event: &KBDLLHOOKSTRUCT) {
    let escape = event.vkCode == u32::from(VK_ESCAPE.0);
    if kind == WM_KEYUP || kind == WM_SYSKEYUP {
        if escape {
            with(|state| state.escape_down = false);
        }
        return;
    }
    if escape && kind == WM_KEYDOWN {
        let twice = with(|state| {
            // 一直按着会连着来，只算一次。
            if std::mem::replace(&mut state.escape_down, true) {
                return false;
            }
            // 停下来以后用户在做自己的事，那时的 Esc 不算。
            if state.held && state.held_at.elapsed() > Duration::from_secs(5) {
                return false;
            }
            let twice = state.escape.is_some_and(|at| at.elapsed() < Duration::from_millis(600));
            state.escape = (!twice).then(Instant::now);
            state.stopped |= twice && state.active;
            twice && state.active
        });
        if twice {
            say(json!({ "event": "stop" }));
            overlay::show(Mode::Hidden);
            return;
        }
    }
    hold("key", event.time);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_its_own_input_from_the_user() {
        let own = |mark, injected| with(|state| state.is_own(mark, injected));
        assert!(own(OWN, true));
        assert!(!own(0, true), "别的程序发的算用户在动");
        // 系统替我们点菜单时发的键没有记号。
        assert!(ours(|| own(0, true)));
        assert!(!ours(|| own(0, false)), "手按的什么时候都算用户的");
        assert!(own(0, true), "晚到一点点的也算自己的");
        std::thread::sleep(Duration::from_millis(200));
        assert!(!own(0, true));
    }
}
