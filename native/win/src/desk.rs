//! MyBot 能让助手做的全部事情。
use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};
use windows::Win32::Foundation::{E_NOTIMPL, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, HRESULT, Interface};

use crate::apps::*;
use crate::front::focused;
use crate::input::{self, Combo};
use crate::overlay;
use crate::shot::{self, Shot};
use crate::support::*;
use crate::tree::{Automation, Node, Tree, look};
use crate::watch;

type Item = IUIAutomationElement;

/// 停手、继续这几样不排队，正在打字时也要马上生效。
pub const URGENT: &[&str] = &["status", "go", "end", "hold"];
/// 操作前在最前面的窗口，做完换回来。
static BEFORE: Mutex<Option<isize>> = Mutex::new(None);

pub fn urgent(op: &str, request: &Request) -> Outcome<Value> {
    match op {
        "status" => Ok(permissions()),
        "go" => {
            watch::go();
            Ok(json!({}))
        }
        "end" => {
            watch::end();
            let back = BEFORE.lock().unwrap().take();
            if request.on("restore")
                && let Some(back) = back
            {
                raise(HWND(back as *mut _));
            }
            Ok(json!({}))
        }
        "hold" => crate::front::hold(request),
        _ => no("bad_request"),
    }
}

fn is_front(hwnd: HWND) -> bool {
    root_of(unsafe { GetForegroundWindow() }) == hwnd
}
fn raise(hwnd: HWND) -> bool {
    unsafe {
        if is_small(hwnd) {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() || !until(200, || is_front(hwnd)) {
            input::nudge();
            let _ = SetForegroundWindow(hwnd);
        }
    }
    until(800, || is_front(hwnd))
}
/// 要用真的鼠标键盘时才把窗口放到最前面。
fn front(hwnd: HWND) -> Outcome<()> {
    if is_front(hwnd) {
        return Ok(());
    }
    remember();
    if !raise(hwnd) {
        return no("not_front");
    }
    wait(100);
    Ok(())
}
fn remember() {
    let now = unsafe { GetForegroundWindow() };
    if !now.is_invalid() {
        BEFORE.lock().unwrap().get_or_insert(now.0 as isize);
    }
}

/// UIA_E_ELEMENTNOTAVAILABLE、UIA_E_ELEMENTNOTENABLED、UIA_E_NOTSUPPORTED、UIA_E_TIMEOUT。
const GONE: HRESULT = HRESULT(0x8004_0201_u32 as i32);
const DISABLED: HRESULT = HRESULT(0x8004_0200_u32 as i32);
const UNSUPPORTED: HRESULT = HRESULT(0x8004_0204_u32 as i32);
const LATE: HRESULT = HRESULT(0x8013_1505_u32 as i32);

/// 有这个本事就用；没有返回 None，换下一种办法。
fn attempt<P: Interface>(
    element: &Item,
    id: UIA_PATTERN_ID,
    body: impl FnOnce(P) -> windows::core::Result<()>,
) -> Outcome<Option<()>> {
    let Ok(pattern) = (unsafe { element.GetCurrentPatternAs::<P>(id) }) else { return Ok(None) };
    match watch::ours(|| body(pattern)) {
        Ok(()) => Ok(Some(())),
        // 弹出对话框的按钮会等到对话框关掉才回话，当作已经按下。
        Err(error) if error.code() == LATE => Ok(Some(())),
        Err(error) if error.code() == UNSUPPORTED || error.code() == E_NOTIMPL => Ok(None),
        Err(error) if error.code() == GONE => no("stale_ref"),
        Err(error) if error.code() == DISABLED => no("disabled"),
        Err(_) => no("failed"),
    }
}
/// 换行的写法各家不一样，比较时算一样。
fn same_text(a: &str, b: &str) -> bool {
    let plain = |text: &str| clip(&text.replace("\r\n", "\n").replace('\r', "\n"), 3900).trim_end().to_string();
    plain(a) == plain(b)
}

pub struct Desk {
    auto: Automation,
    tree: Tree,
    /// 每个应用上一张截图，按图上的位置点时用。
    seen: HashMap<String, Shot>,
}

impl Desk {
    pub fn new(auto: Automation) -> Self {
        Self { auto, tree: Tree::new(), seen: HashMap::new() }
    }

    pub fn run(&mut self, op: &str, request: &Request) -> Outcome<Value> {
        match op {
            // Windows 不用另外授权。
            "request" => Ok(permissions()),
            "installed" => Ok(json!({
                "apps": installed().iter()
                    .map(|item| json!({ "app": item.app, "name": item.name, "file": item.file }))
                    .collect::<Vec<_>>()
            })),
            "running" => Ok(running()),
            "begin" => {
                if is_locked() {
                    return no("screen_locked");
                }
                overlay::say(request);
                watch::begin()?;
                Ok(json!({}))
            }
            "open" => self.open(request.text("app")?),
            "read" => self.read(request),
            "inspect" => {
                let app = request.text("app")?;
                windows_of(app)?;
                let element = self.element(request)?.ok_or(Problem("bad_request"))?;
                self.describe(&element)
            }
            "focus" => {
                let windows = windows_of(request.text("app")?)?;
                match self.focus_in(&windows) {
                    Some(element) => self.describe(&element),
                    None => Ok(json!({ "none": true })),
                }
            }
            "hit" => {
                let app = request.text("app")?;
                windows_of(app)?;
                let element = self.under(self.point(request, app)?, app)?;
                self.describe(&element)
            }
            "act" => self.act(request),
            "shot" => {
                let app = request.text("app")?;
                let windows = windows_of(app)?;
                // 给人和模型看的，先找一遍密码框好涂黑；右栏每秒一张的用上次找到的。
                if request.on("scan") {
                    for window in windows.iter().filter(|window| !is_small(window.hwnd)).take(3) {
                        if let Some(element) = self.auto.window(window.hwnd) {
                            self.tree.read(&self.auto, &element, 1500, 2);
                        }
                    }
                }
                let width = request.number("maxWidth").unwrap_or(1280.0) as i32;
                let shot = shot::capture(&windows[0].app, &self.tree.secrets(), width)?;
                let out = json!({
                    "data": shot::base64(&shot.data), "width": shot.width, "height": shot.height,
                    "area": shot.area.list(),
                });
                if request.on("keep") {
                    self.seen.insert(app.to_string(), shot);
                }
                Ok(out)
            }
            _ => no("bad_request"),
        }
    }

    fn element(&self, request: &Request) -> Outcome<Option<Item>> {
        request.number("ref").map(|number| self.tree.find(number as i64)).transpose()
    }
    fn focus_in(&self, windows: &[Window]) -> Option<Item> {
        let top = foreground().filter(|top| windows.iter().any(|window| window.hwnd == top.hwnd));
        focused(&self.auto, top.as_ref().or(windows.first())?)
    }

    // ---- 打开、读 ----

    fn open(&mut self, app: &str) -> Outcome<Value> {
        let name = |windows: &[Window]| Ok(json!({ "name": windows.first().map(name_of).unwrap_or(app.into()) }));
        match windows_of(app) {
            Ok(windows) if windows.iter().any(|window| !is_small(window.hwnd)) => return name(&windows),
            // 都最小化了：还原一个，不抢用户正在用的窗口。
            Ok(windows) => {
                let _ = unsafe { ShowWindow(windows[0].hwnd, SW_SHOWNOACTIVATE) };
                wait(300);
                return name(&windows);
            }
            Err(Problem("app_not_running")) => {}
            Err(problem) => return Err(problem),
        }
        let absent = |found: &Outcome<Vec<Window>>| matches!(found, Err(Problem("app_not_running")));
        let before = windows(false);
        remember();
        launch(app)?;
        let mut found = no("app_not_running");
        let mut tries = 0;
        until(15_000, || {
            found = windows_of(app);
            tries += 1;
            // 等了几秒还没有，看看是不是启动器。
            if absent(&found) && tries > 100 && follow(app, &before) {
                found = windows_of(app);
            }
            !absent(&found)
        });
        let windows = found?;
        // 窗口刚出来时里面还是空的。
        until(3000, || self.auto.window(windows[0].hwnd).is_some_and(|w| !self.auto.children(&w).is_empty()));
        wait(300);
        name(&windows)
    }

    fn read(&mut self, request: &Request) -> Outcome<Value> {
        if is_locked() {
            return no("screen_locked");
        }
        let app = request.text("app")?;
        let windows = windows_of(app)?;
        let top = foreground().map(|window| window.hwnd);
        let mut out = json!({
            "name": name_of(&windows[0]),
            "front": windows.iter().any(|window| Some(window.hwnd) == top),
        });
        let elements: Vec<(HWND, Item)> =
            windows.iter().filter_map(|window| Some((window.hwnd, self.auto.window(window.hwnd)?))).collect();
        out["windows"] = elements
            .iter()
            .map(|(hwnd, element)| {
                json!({ "ref": self.tree.number(&self.auto, element), "title": title_of(*hwnd), "small": is_small(*hwnd) })
            })
            .collect();
        let first = elements.iter().find(|(hwnd, _)| !is_small(*hwnd)).or(elements.first());
        if request.on("menus") {
            let bar = first.and_then(|(_, element)| self.menu_bar(element)).ok_or(Problem("no_menus"))?;
            let reading = self.tree.read(&self.auto, &bar, 1200, 6);
            out["nodes"] = json!(reading.nodes);
            out["cut"] = json!(reading.cut);
            return Ok(out);
        }
        let start = match request.number("window") {
            Some(number) => self.tree.find(number as i64)?,
            None => match first {
                Some((_, element)) => element.clone(),
                None => return no("no_window"),
            },
        };
        self.wake(&start);
        out["window"] = json!(self.tree.number(&self.auto, &start));
        let reading = self.tree.read(&self.auto, &start, 1500, 6);
        out["nodes"] = json!(reading.nodes);
        out["cut"] = json!(reading.cut);
        if let Some(focus) = self.focus_in(&windows) {
            out["focus"] = json!(self.tree.number(&self.auto, &focus));
        }
        // 菜单、下拉是单独的窗口，另外读。
        if let Some(popup) = self.popup(&windows) {
            out["menu"] = json!(self.tree.read(&self.auto, &popup, 200, 2).nodes);
        }
        Ok(out)
    }
    /// 用网页技术做的应用，第一次问的时候才开始准备控件，要等一下。
    fn wake(&self, start: &Item) {
        let is_web = |element: &Item| {
            unsafe { element.CurrentClassName() }.is_ok_and(|name| name.to_string().starts_with("Chrome_WidgetWin"))
        };
        if is_web(start) {
            until(1500, || {
                let inner = self.auto.children(start);
                inner
                    .iter()
                    .any(|(child, _)| self.auto.children(child).iter().any(|(c, _)| !self.auto.children(c).is_empty()))
            });
        }
    }
    fn menu_bar(&self, start: &Item) -> Option<Item> {
        let mut layer = vec![start.clone()];
        for _ in 0..5 {
            let mut next = vec![];
            for item in layer.iter().take(60) {
                for (child, node) in self.auto.children(item) {
                    // 标题栏左上角那个“系统”菜单不算。
                    let is_system = |item: &Item| {
                        unsafe { item.CurrentAutomationId() }
                            .is_ok_and(|id| id.to_string().starts_with("SystemMenuBar"))
                    };
                    if node.is_some_and(|node| node.role == "AXMenuBar") && !is_system(&child) {
                        return Some(child);
                    }
                    next.push(child);
                }
            }
            layer = next;
        }
        None
    }
    fn popup(&self, own: &[Window]) -> Option<Item> {
        windows(true)
            .into_iter()
            .take_while(|window| !own.iter().any(|main| main.hwnd == window.hwnd))
            .find(|window| own.iter().any(|main| main.pid == window.pid) && frame_of(window.hwnd).size() > 400)
            .and_then(|window| self.auto.window(window.hwnd))
    }

    /// 菜单栏上的那一排点开只是看，和菜单里面的项分开。
    fn seen_as(&self, element: &Item) -> Option<Node> {
        let mut node = look(element, true)?;
        if node.role == "AXMenuItem"
            && self.auto.parent(element).and_then(|bar| look(&bar, true)).is_some_and(|bar| bar.role == "AXMenuBar")
        {
            node.role = "AXMenuBarItem";
        }
        Some(node)
    }

    /// 动手前看清楚的样子：是什么、所在窗口、弹窗里的字、默认按钮。
    fn describe(&mut self, target: &Item) -> Outcome<Value> {
        let node = self.seen_as(target).ok_or(Problem("stale_ref"))?;
        let mut out = node.print();
        out["ref"] = json!(self.tree.number(&self.auto, target));
        // 没有名字的按钮、一整行，用里面的字当名字。
        if node.name.is_empty() {
            out["inner"] = json!(self.words(target, 12).join(" "));
        }
        let chain = self.auto.upward(target, 40);
        let Some(hwnd) = self.auto.root_window(target) else { return Ok(out) };
        out["window"] = json!(title_of(hwnd));
        let is_dialog =
            |item: &&Item| look(item, true).is_some_and(|node| node.role == "AXWindow" && node.sub == "AXDialog");
        let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid());
        let dialog = chain.iter().find(is_dialog).cloned().or_else(|| owned.then(|| self.auto.window(hwnd)).flatten());
        if let Some(dialog) = dialog {
            out["dialog"] = json!(self.words(&dialog, 30).join("\n"));
        }
        if let Some(text) = default_button(hwnd) {
            out["submit"] = json!(text);
        }
        Ok(out)
    }

    /// 里面的文字和按钮名。密码框不算。
    fn words(&self, start: &Item, max: usize) -> Vec<String> {
        let mut found = vec![];
        let mut queue = std::collections::VecDeque::from([(start.clone(), look(start, true), true)]);
        let mut seen = 0;
        while let Some((item, node, own)) = queue.pop_front() {
            seen += 1;
            if found.len() >= max || seen > 200 {
                break;
            }
            let Some(node) = node else { continue };
            if !node.name.is_empty() && (!own || node.role == "AXStaticText") {
                found.push(clip(&node.name, 300));
            }
            // 标题栏上的最小化、关闭不是弹窗说的话。
            queue.extend(
                self.auto
                    .children(&item)
                    .into_iter()
                    .filter(|(child, _)| {
                        !unsafe { child.CurrentControlType() }.is_ok_and(|kind| kind == UIA_TitleBarControlTypeId)
                    })
                    .map(|(child, node)| (child, node, false)),
            );
        }
        found
    }

    // ---- 按图上的位置 ----

    /// 图上的位置换成屏幕上的。截图以后窗口挪过、关掉了就不算数。
    fn point(&self, request: &Request, app: &str) -> Outcome<(i32, i32)> {
        let (Some(x), Some(y)) = (request.number("x"), request.number("y")) else { return no("bad_request") };
        let shot = self.seen.get(app).ok_or(Problem("look_first"))?;
        let still = shot.places.iter().all(|(hwnd, frame)| {
            unsafe { IsWindow(Some(HWND(*hwnd as *mut _))) }.as_bool() && frame_of(HWND(*hwnd as *mut _)).near(frame)
        });
        if !still {
            return no("look_first");
        }
        let place = (shot.area.x + x as i32, shot.area.y + y as i32);
        if shot.area.has(place) { Ok(place) } else { no("nothing_there") }
    }

    /// 这个位置最上面的控件，必须是目标应用的。盖着别的窗口就不点。
    fn under(&self, place: (i32, i32), app: &str) -> Outcome<Item> {
        let point = POINT { x: place.0, y: place.1 };
        let hwnd = unsafe { WindowFromPoint(point) };
        if hwnd.is_invalid() {
            return no("nothing_there");
        }
        let root = root_of(hwnd);
        let own = windows_of(app)?;
        let is_own = own.iter().any(|window| window.hwnd == root || window.pid == pid_of(root) && is_popup(root));
        if !is_own {
            return no("covered");
        }
        if let Ok(found) = unsafe { self.auto.api.ElementFromPoint(point) }
            && self.auto.root_window(&found) == Some(root)
        {
            return Ok(found);
        }
        // 问不出来就自己从窗口往里找。
        let mut current = self.auto.window(root).ok_or(Problem("nothing_there"))?;
        for _ in 0..40 {
            let inner = self
                .auto
                .children(&current)
                .into_iter()
                .find(|(_, node)| node.as_ref().is_some_and(|node| !node.offscreen && node.frame.has(place)));
            let Some((child, _)) = inner else { break };
            current = child;
        }
        Ok(current)
    }

    // ---- 动手 ----

    fn act(&mut self, request: &Request) -> Outcome<Value> {
        watch::check()?;
        let app = request.text("app")?;
        let windows = windows_of(app)?;
        let on = self.element(request)?;
        if let Some(element) = &on {
            let node = self.seen_as(element).ok_or(Problem("stale_ref"))?;
            same(&node, request)?;
            if !node.enabled {
                return no("disabled");
            }
        }
        let need = || on.as_ref().ok_or(Problem("bad_request"));
        let how = match request.text("do")? {
            "press" => self.press(need()?, app)?,
            "double" => self.mouse(need()?, app, 2, false)?,
            "menu" => self.mouse(need()?, app, 1, true)?,
            "set" => self.fill(need()?, request.text("text")?, app)?,
            "type" => {
                if let Some(element) = &on {
                    self.focus(element, app)?;
                } else {
                    front(top_of(&windows))?;
                }
                let focus =
                    focused(&self.auto, &foreground().ok_or(Problem("no_focus"))?).ok_or(Problem("no_focus"))?;
                if look(&focus, true).is_none_or(|node| node.secure) {
                    return no("user_only_field");
                }
                input::type_text(request.text("text")?, watch::check)?;
                "keys"
            }
            "key" => {
                let combo = Combo::parse(request.text("text")?)?;
                match &on {
                    Some(element) => self.focus(element, app)?,
                    None => front(top_of(&windows))?,
                }
                watch::check()?;
                combo.press();
                "keys"
            }
            "scroll" => self.scroll(on.as_ref(), request.number("amount").unwrap_or(1.0), app, &windows)?,
            "click" => {
                let place = self.point(request, app)?;
                front(root_of(unsafe { WindowFromPoint(POINT { x: place.0, y: place.1 }) }))?;
                let node = self.seen_as(&self.under(place, app)?).ok_or(Problem("stale_ref"))?;
                if node.secure {
                    return no("user_only_field");
                }
                same(&node, request)?;
                watch::check()?;
                input::click(place, request.number("count").unwrap_or(1.0) as u32, false);
                "mouse"
            }
            _ => return no("bad_request"),
        };
        wait(250);
        Ok(json!({ "how": how }))
    }

    fn press(&self, target: &Item, app: &str) -> Outcome<&'static str> {
        let node = self.seen_as(target).ok_or(Problem("stale_ref"))?;
        let select = || {
            attempt(target, UIA_SelectionItemPatternId, |p: IUIAutomationSelectionItemPattern| unsafe { p.Select() })
        };
        let invoke = || attempt(target, UIA_InvokePatternId, |p: IUIAutomationInvokePattern| unsafe { p.Invoke() });
        let toggle = || attempt(target, UIA_TogglePatternId, |p: IUIAutomationTogglePattern| unsafe { p.Toggle() });
        let unfold = || {
            if node.expanded.is_none() {
                return Ok(None);
            }
            attempt(target, UIA_ExpandCollapsePatternId, |p: IUIAutomationExpandCollapsePattern| unsafe {
                if node.expanded == Some(true) { p.Collapse() } else { p.Expand() }
            })
        };
        // 挨个试，成了一种就不再试别的。一行的“按下”是选中它；直接触发会像双击一样打开。
        type Way<'a> = &'a dyn Fn() -> Outcome<Option<()>>;
        let ways: &[Way] = match node.role {
            // 老式列表用程序选中时不告诉应用，应用会当作没选，要真的点一下。
            "AXRow" if self.is_plain_list_row(target) => &[],
            "AXRow" => &[&select],
            "AXRadioButton" => &[&select, &invoke],
            "AXCheckBox" => &[&toggle, &invoke],
            "AXMenuBarItem" | "AXMenuItem" | "AXPopUpButton" => &[&unfold, &invoke],
            "AXTextField" | "AXTextArea" | "AXComboBox" | "AXWebArea" => &[],
            _ => &[&invoke, &toggle, &unfold],
        };
        for way in ways {
            if way()?.is_some() {
                return Ok("ax");
            }
        }
        self.mouse(target, app, 1, false)
    }

    fn is_plain_list_row(&self, row: &Item) -> bool {
        self.auto
            .parent(row)
            .and_then(|list| unsafe { list.CurrentNativeWindowHandle() }.ok())
            .filter(|hwnd| !hwnd.is_invalid())
            .is_some_and(|hwnd| is_plain_list(&class_of(hwnd)))
    }

    fn mouse(&self, target: &Item, app: &str, count: u32, right: bool) -> Outcome<&'static str> {
        let hwnd = self.auto.root_window(target).ok_or(Problem("stale_ref"))?;
        // 菜单、下拉本来就在最上面，叫到前面反而会关掉。
        if !is_popup(hwnd) {
            front(hwnd)?;
        }
        if look(target, true).is_some_and(|node| node.offscreen) {
            attempt(target, UIA_ScrollItemPatternId, |p: IUIAutomationScrollItemPattern| unsafe {
                p.ScrollIntoView()
            })?;
            wait(100);
        }
        // 会移动的按钮：按下去之前才量位置。
        let node = look(target, true).filter(|node| !node.frame.is_empty()).ok_or(Problem("stale_ref"))?;
        let mut at = POINT::default();
        let place = match unsafe { target.GetClickablePoint(&mut at) } {
            Ok(yes) if yes.as_bool() && node.frame.has((at.x, at.y)) => (at.x, at.y),
            _ => node.frame.middle(),
        };
        let top = self.under(place, app)?;
        if !self.related(&top, target) {
            return no("covered");
        }
        watch::check()?;
        input::click(place, count, right);
        Ok("mouse")
    }
    /// 点到的是它自己、它里面的字，或者包着它的那一层。
    fn related(&self, a: &Item, b: &Item) -> bool {
        let inside =
            |child: &Item, parent: &Item| self.auto.upward(child, 8).iter().any(|item| self.auto.same(item, parent));
        inside(a, b) || inside(b, a)
    }

    fn focus(&self, target: &Item, app: &str) -> Outcome<()> {
        let node = look(target, true).ok_or(Problem("stale_ref"))?;
        if node.secure {
            return no("user_only_field");
        }
        let has_it = || look(target, true).is_some_and(|node| node.focused);
        front(self.auto.root_window(target).ok_or(Problem("stale_ref"))?)?;
        if has_it() || watch::ours(|| unsafe { target.SetFocus() }).is_ok() && until(400, has_it) {
            return Ok(());
        }
        self.mouse(target, app, 1, false)?;
        until(400, has_it);
        Ok(())
    }

    /// 换掉整个内容。写完读一遍，对不上就改用键盘。
    fn fill(&self, target: &Item, text: &str, app: &str) -> Outcome<&'static str> {
        let node = look(target, true).ok_or(Problem("stale_ref"))?;
        if node.secure {
            return no("user_only_field");
        }
        if matches!(node.role, "AXSlider" | "AXIncrementor")
            && let Ok(value) = text.parse::<f64>()
        {
            return match attempt(target, UIA_RangeValuePatternId, |p: IUIAutomationRangeValuePattern| unsafe {
                p.SetValue(value)
            })? {
                Some(()) => Ok("ax"),
                None => no("not_changed"),
            };
        }
        let written = |ms| until(ms, || look(target, true).is_some_and(|node| same_text(&node.value, text)));
        let direct = attempt(target, UIA_ValuePatternId, |p: IUIAutomationValuePattern| unsafe {
            p.SetValue(&BSTR::from(text))
        });
        if matches!(direct, Ok(Some(()))) && written(400) {
            return Ok("ax");
        }
        self.focus(target, app)?;
        watch::check()?;
        // 有的老式输入框不认 ctrl+a。
        Combo::parse("ctrl+home")?.press();
        Combo::parse("ctrl+shift+end")?.press();
        if text.is_empty() {
            Combo::parse("backspace")?.press();
        }
        input::type_text(text, watch::check)?;
        if written(1000) { Ok("keys") } else { no("not_changed") }
    }

    fn scroll(&self, target: Option<&Item>, screens: f64, app: &str, windows: &[Window]) -> Outcome<&'static str> {
        let start = match target {
            Some(target) => target.clone(),
            None => self.auto.window(top_of(windows)).ok_or(Problem("no_window"))?,
        };
        let step = if screens < 0.0 { ScrollAmount_LargeDecrement } else { ScrollAmount_LargeIncrement };
        let times = (screens.abs().round() as i32).max(1);
        // 从给的位置往外找能滚的那一层；没给就往里找最大的一块。
        let ways = if target.is_some() { self.auto.upward(&start, 12) } else { self.biggest(&start) };
        for way in &ways {
            let done = attempt(way, UIA_ScrollPatternId, |p: IUIAutomationScrollPattern| unsafe {
                if !p.CurrentVerticallyScrollable()?.as_bool() {
                    return Err(UNSUPPORTED.into());
                }
                (0..times).try_for_each(|_| p.Scroll(ScrollAmount_NoAmount, step))
            })?;
            if done.is_some() {
                return Ok("ax");
            }
        }
        let node = look(&start, true).filter(|node| !node.frame.is_empty()).ok_or(Problem("no_window"))?;
        front(self.auto.root_window(&start).ok_or(Problem("no_window"))?)?;
        self.under(node.frame.middle(), app)?;
        watch::check()?;
        // 一格大约三行。
        let notches = (node.frame.h / 60).clamp(1, 12) * times;
        input::wheel(node.frame.middle(), if screens < 0.0 { -notches } else { notches });
        Ok("mouse")
    }
    fn biggest(&self, start: &Item) -> Vec<Item> {
        let mut chain = vec![];
        let mut current = start.clone();
        for _ in 0..12 {
            let next = self
                .auto
                .children(&current)
                .into_iter()
                .filter_map(|(child, node)| Some((child, node?.frame.size())))
                .max_by_key(|(_, size)| *size);
            let Some((child, _)) = next else { break };
            chain.push(child.clone());
            current = child;
        }
        chain
    }
}

/// 批准之后、上一个动作之后，它可能已经不是原来那个了。
fn same(node: &Node, request: &Request) -> Outcome<()> {
    let Some(expect) = request.0.get("expect") else { return Ok(()) };
    let text = |key: &str| expect.get(key).and_then(Value::as_str);
    if text("role") == Some(node.role) && text("name") == Some(&node.name) && text("sub").unwrap_or("") == node.sub {
        Ok(())
    } else {
        no("changed")
    }
}
/// 应用的几个窗口里最上面的那个。
fn top_of(windows: &[Window]) -> HWND {
    windows.iter().find(|window| !is_small(window.hwnd)).unwrap_or(&windows[0]).hwnd
}
fn is_popup(hwnd: HWND) -> bool {
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    class_of(hwnd) == "#32768" || style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0
}
/// 系统自带的列表和下拉框里的列表；包了一层的（像 WindowsForms10.LISTBOX.app）也是。
fn is_plain_list(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class.contains("listbox") || class == "combolbox"
}
/// 老式对话框里按回车等于按哪个按钮。
fn default_button(hwnd: HWND) -> Option<String> {
    if class_of(hwnd) != "#32770" {
        return None;
    }
    unsafe {
        let mut answer = 0;
        SendMessageTimeoutW(hwnd, DM_GETDEFID, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, Some(&mut answer));
        // 高 16 位是 0x534B 才算有。
        if answer >> 16 & 0xFFFF != 0x534B {
            return None;
        }
        let button = GetDlgItem(Some(hwnd), (answer & 0xFFFF) as i32).ok()?;
        Some(title_of(button).replace('&', "")).filter(|text| !text.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_lists() {
        for class in ["ListBox", "ComboLBox", "WindowsForms10.LISTBOX.app.0.141b42a_r6_ad1"] {
            assert!(is_plain_list(class), "{class}");
        }
        for class in ["SysListView32", "SysTreeView32", "Chrome_WidgetWin_1", ""] {
            assert!(!is_plain_list(class), "{class}");
        }
    }
}
