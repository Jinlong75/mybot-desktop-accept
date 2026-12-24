//! 读控件。名字用 Mac 上的那一套（AXButton、AXTextField……），这样判断动作轻重、写成文字的代码两边共用。
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{ES_MULTILINE, GWL_STYLE, GetWindowLongW};
use windows::core::{BSTR, Interface};

use crate::apps::class_of;
use crate::support::*;

/// 控件的接口本来就能跨线程用（都在 MTA 里），只是类型上没有写明。
#[derive(Clone)]
pub struct Element(pub IUIAutomationElement);
unsafe impl Send for Element {}
unsafe impl Sync for Element {}

pub struct Automation {
    pub api: IUIAutomation,
    pub walker: IUIAutomationTreeWalker,
    cache: IUIAutomationCacheRequest,
    all: IUIAutomationCondition,
}
unsafe impl Send for Automation {}
unsafe impl Sync for Automation {}

/// 一次取回来的几样，省得一样一样去问。
const WANTED: &[UIA_PROPERTY_ID] = &[
    UIA_ControlTypePropertyId,
    UIA_NamePropertyId,
    UIA_HelpTextPropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
    UIA_IsPasswordPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_RuntimeIdPropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_RangeValueValuePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsTextPatternAvailablePropertyId,
    UIA_WindowIsModalPropertyId,
];
const TEXT_MAX: usize = 4000;
/// 列表里超过这么多行，只读看得见的。
const LONG_LIST: usize = 40;

#[derive(Default, Clone, Debug)]
pub struct Node {
    pub role: &'static str,
    pub sub: &'static str,
    pub name: String,
    pub value: String,
    pub hint: String,
    pub frame: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub secure: bool,
    pub offscreen: bool,
    pub hwnd: isize,
}
impl Node {
    pub fn print(&self) -> Value {
        let mut out = json!({ "role": self.role, "name": self.name });
        if !self.sub.is_empty() {
            out["sub"] = json!(self.sub);
        }
        if self.secure {
            out["secure"] = json!(true);
        } else if !self.value.is_empty() {
            out["value"] = json!(self.value);
        }
        if !self.hint.is_empty() {
            out["hint"] = json!(self.hint);
        }
        if !self.frame.is_empty() {
            out["frame"] = self.frame.list();
        }
        if !self.enabled {
            out["off"] = json!(true);
        }
        if self.focused {
            out["focused"] = json!(true);
        }
        if self.selected {
            out["selected"] = json!(true);
        }
        if let Some(expanded) = self.expanded {
            out["expanded"] = json!(expanded);
        }
        out
    }
}

fn property(element: &IUIAutomationElement, id: UIA_PROPERTY_ID, fresh: bool) -> Option<VARIANT> {
    unsafe { if fresh { element.GetCurrentPropertyValue(id) } else { element.GetCachedPropertyValue(id) }.ok() }
}
struct Reader<'a>(&'a IUIAutomationElement, bool);
impl Reader<'_> {
    fn text(&self, id: UIA_PROPERTY_ID) -> String {
        let text = property(self.0, id, self.1).and_then(|value| BSTR::try_from(&value).ok());
        clip(text.unwrap_or_default().to_string().trim_end_matches('\0'), TEXT_MAX)
    }
    fn yes(&self, id: UIA_PROPERTY_ID) -> bool {
        property(self.0, id, self.1).and_then(|value| bool::try_from(&value).ok()).unwrap_or(false)
    }
    fn number(&self, id: UIA_PROPERTY_ID) -> i32 {
        property(self.0, id, self.1).and_then(|value| i32::try_from(&value).ok()).unwrap_or(0)
    }
    fn real(&self, id: UIA_PROPERTY_ID) -> Option<f64> {
        property(self.0, id, self.1).and_then(|value| f64::try_from(&value).ok())
    }
}

/// 控件没了返回 None。fresh 为假时用一次取回来的那份。
pub fn look(element: &IUIAutomationElement, fresh: bool) -> Option<Node> {
    let read = Reader(element, fresh);
    let kind = unsafe { if fresh { element.CurrentControlType() } else { element.CachedControlType() } }.ok()?;
    let frame = unsafe { if fresh { element.CurrentBoundingRectangle() } else { element.CachedBoundingRectangle() } };
    let hwnd = unsafe { if fresh { element.CurrentNativeWindowHandle() } else { element.CachedNativeWindowHandle() } }
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or(0);
    let mut node = Node {
        name: read.text(UIA_NamePropertyId),
        hint: read.text(UIA_HelpTextPropertyId),
        frame: frame.map(Rect::from).unwrap_or_default(),
        enabled: read.yes(UIA_IsEnabledPropertyId),
        focused: read.yes(UIA_HasKeyboardFocusPropertyId),
        secure: read.yes(UIA_IsPasswordPropertyId),
        offscreen: read.yes(UIA_IsOffscreenPropertyId),
        hwnd,
        ..Default::default()
    };
    let valued = read.yes(UIA_IsValuePatternAvailablePropertyId);
    let locked = !valued || read.yes(UIA_ValueIsReadOnlyPropertyId);
    (node.role, node.sub) = role_of(kind, &node, &read, valued, locked);
    if node.hint == node.name {
        node.hint.clear();
    }
    // 密码框的内容不读出来，一个字都不往外传。
    if !node.secure {
        node.value = value_of(element, &node, &read, valued);
    }
    if read.yes(UIA_IsSelectionItemPatternAvailablePropertyId) {
        node.selected = read.yes(UIA_SelectionItemIsSelectedPropertyId);
    }
    if read.yes(UIA_IsExpandCollapsePatternAvailablePropertyId) {
        let state = read.number(UIA_ExpandCollapseExpandCollapseStatePropertyId);
        // 3 是没有下一层，不算能展开。
        node.expanded = (state != ExpandCollapseState_LeafNode.0).then_some(state != ExpandCollapseState_Collapsed.0);
    }
    Some(node)
}

fn role_of(
    kind: UIA_CONTROLTYPE_ID,
    node: &Node,
    read: &Reader,
    valued: bool,
    locked: bool,
) -> (&'static str, &'static str) {
    #[allow(non_upper_case_globals)]
    match kind {
        UIA_ButtonControlTypeId => match read.text(UIA_AutomationIdPropertyId).as_str() {
            "Close" => ("AXButton", "AXCloseButton"),
            "Minimize" | "Minimize-Restore" => ("AXButton", "AXMinimizeButton"),
            _ if read.yes(UIA_IsTogglePatternAvailablePropertyId) => ("AXButton", "AXToggle"),
            _ => ("AXButton", ""),
        },
        UIA_SplitButtonControlTypeId => ("AXButton", ""),
        UIA_CheckBoxControlTypeId => ("AXCheckBox", ""),
        UIA_RadioButtonControlTypeId => ("AXRadioButton", ""),
        UIA_TabItemControlTypeId => ("AXRadioButton", "AXTabButton"),
        UIA_ComboBoxControlTypeId => (if valued && !locked { "AXComboBox" } else { "AXPopUpButton" }, ""),
        UIA_EditControlTypeId => (if is_tall(node) { "AXTextArea" } else { "AXTextField" }, ""),
        // 能写的是正文（记事本、Word），不能写的是网页。
        UIA_DocumentControlTypeId => {
            let page = valued && locked || !read.yes(UIA_IsKeyboardFocusablePropertyId);
            (if page { "AXWebArea" } else { "AXTextArea" }, "")
        }
        UIA_TextControlTypeId => ("AXStaticText", ""),
        UIA_HyperlinkControlTypeId => ("AXLink", ""),
        UIA_ImageControlTypeId => ("AXImage", ""),
        UIA_ListControlTypeId => ("AXList", ""),
        UIA_TreeControlTypeId => ("AXOutline", ""),
        UIA_ListItemControlTypeId | UIA_TreeItemControlTypeId | UIA_DataItemControlTypeId => ("AXRow", ""),
        UIA_DataGridControlTypeId | UIA_TableControlTypeId => ("AXTable", ""),
        UIA_HeaderItemControlTypeId => ("AXButton", "AXSortButton"),
        UIA_TabControlTypeId => ("AXTabGroup", ""),
        UIA_SliderControlTypeId => ("AXSlider", ""),
        UIA_SpinnerControlTypeId => ("AXIncrementor", ""),
        UIA_MenuBarControlTypeId => ("AXMenuBar", ""),
        UIA_MenuControlTypeId => ("AXMenu", ""),
        UIA_MenuItemControlTypeId => ("AXMenuItem", ""),
        UIA_WindowControlTypeId => {
            let dialog = read.yes(UIA_WindowIsModalPropertyId)
                || node.hwnd != 0 && class_of(HWND(node.hwnd as *mut _)) == "#32770";
            ("AXWindow", if dialog { "AXDialog" } else { "" })
        }
        UIA_ToolBarControlTypeId | UIA_AppBarControlTypeId => ("AXToolbar", ""),
        UIA_ProgressBarControlTypeId => ("AXProgressIndicator", ""),
        UIA_ScrollBarControlTypeId => ("AXScrollBar", ""),
        UIA_ThumbControlTypeId => ("AXValueIndicator", ""),
        UIA_SeparatorControlTypeId => ("AXSplitter", ""),
        _ => ("AXGroup", ""),
    }
}
/// 能写好几行的框。老式控件看它自己的设置，其余的看高度。
fn is_tall(node: &Node) -> bool {
    if node.hwnd != 0 {
        let hwnd = HWND(node.hwnd as *mut _);
        if class_of(hwnd).eq_ignore_ascii_case("edit") {
            return unsafe { GetWindowLongW(hwnd, GWL_STYLE) } & ES_MULTILINE != 0;
        }
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96) as i32;
    node.frame.h > 60 * dpi / 96
}

fn value_of(element: &IUIAutomationElement, node: &Node, read: &Reader, valued: bool) -> String {
    match node.role {
        "AXCheckBox" | "AXButton" if read.yes(UIA_IsTogglePatternAvailablePropertyId) => {
            let on = read.number(UIA_ToggleToggleStatePropertyId) == ToggleState_On.0;
            (if on { "1" } else { "0" }).into()
        }
        "AXRadioButton" => (if read.yes(UIA_SelectionItemIsSelectedPropertyId) { "1" } else { "0" }).into(),
        "AXButton" | "AXStaticText" | "AXWindow" | "AXGroup" | "AXMenuItem" => String::new(),
        _ => {
            let text = if valued { read.text(UIA_ValueValuePropertyId) } else { String::new() };
            if !text.is_empty() {
                return text;
            }
            if read.yes(UIA_IsRangeValuePatternAvailablePropertyId)
                && let Some(number) = read.real(UIA_RangeValueValuePropertyId)
            {
                return format!("{number}");
            }
            if node.role == "AXTextArea" && read.yes(UIA_IsTextPatternAvailablePropertyId) {
                return all_text(element).unwrap_or_default();
            }
            String::new()
        }
    }
}
fn all_text(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        Some(text.DocumentRange().ok()?.GetText(TEXT_MAX as i32).ok()?.to_string())
    }
}
/// 选中的文字。这个控件不管文字时返回 None。
pub fn selected_text(element: &IUIAutomationElement, max: usize) -> Option<String> {
    unsafe {
        let text: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = text.GetSelection().ok()?;
        let parts = (0..ranges.Length().ok()?)
            .filter_map(|i| Some(ranges.GetElement(i).ok()?.GetText(max as i32).ok()?.to_string()));
        Some(parts.collect::<Vec<_>>().join("\n"))
    }
}

fn numbers_in(array: *mut SAFEARRAY) -> Vec<i32> {
    unsafe {
        if array.is_null() {
            return vec![];
        }
        let mut out = vec![];
        let mut data = std::ptr::null_mut();
        if let Ok(last) = SafeArrayGetUBound(array, 1)
            && SafeArrayAccessData(array, &mut data).is_ok()
        {
            out = std::slice::from_raw_parts(data as *const i32, (last + 1).max(0) as usize).to_vec();
            let _ = SafeArrayUnaccessData(array);
        }
        let _ = SafeArrayDestroy(array);
        out
    }
}

/// 开机以后每个线程各用各的。
pub fn join_com() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// 第一次在真的 Windows 上跑时，两个线程同时去准备，一个成了、一个没成，原因没查到。先排队，免得互相碰上。
static ONE_BY_ONE: Mutex<()> = Mutex::new(());

impl Automation {
    /// 准备好读控件的那一套。不成就隔一会儿再试，原因写到标准错误里。
    pub fn start() -> Option<Self> {
        for attempt in 1..=3 {
            let made = {
                let _one = ONE_BY_ONE.lock();
                Self::new()
            };
            match made {
                Ok(auto) => return Some(auto),
                Err((step, error)) => {
                    log(&format!("automation {step} 0x{:08x} {} (attempt {attempt})", error.code().0, error.message()));
                    wait(100 * attempt);
                }
            }
        }
        None
    }
    fn new() -> Result<Self, (&'static str, windows::core::Error)> {
        let at = |step| move |error| (step, error);
        unsafe {
            let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .map_err(at("create"))?;
            if let Ok(newer) = api.cast::<IUIAutomation2>() {
                // 应用没反应时别一直等；按按钮时也不用先把它的窗口叫到前面。
                let _ = newer.SetConnectionTimeout(2000);
                let _ = newer.SetTransactionTimeout(3000);
                let _ = newer.SetAutoSetFocus(false);
            }
            let cache = api.CreateCacheRequest().map_err(at("cache"))?;
            for id in WANTED {
                let _ = cache.AddProperty(*id);
            }
            let all = api.ControlViewCondition().or_else(|_| api.CreateTrueCondition()).map_err(at("condition"))?;
            let walker = api.ControlViewWalker().or_else(|_| api.CreateTreeWalker(&all)).map_err(at("walker"))?;
            Ok(Self { walker, all, cache, api })
        }
    }
    pub fn key(&self, element: &IUIAutomationElement) -> Vec<i32> {
        numbers_in(unsafe { element.GetRuntimeId() }.unwrap_or(std::ptr::null_mut()))
    }
    pub fn same(&self, a: &IUIAutomationElement, b: &IUIAutomationElement) -> bool {
        unsafe { self.api.CompareElements(a, b) }.map(|yes| yes.as_bool()).unwrap_or(false)
    }
    pub fn window(&self, hwnd: HWND) -> Option<IUIAutomationElement> {
        unsafe { self.api.ElementFromHandle(hwnd) }.ok()
    }
    pub fn parent(&self, element: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        unsafe { self.walker.GetParentElement(element) }.ok()
    }
    /// 下一层，带着一次取回来的几样。
    pub fn children(&self, element: &IUIAutomationElement) -> Vec<(IUIAutomationElement, Option<Node>)> {
        unsafe {
            let Ok(found) = element.FindAllBuildCache(TreeScope_Children, &self.all, &self.cache) else {
                return vec![];
            };
            (0..found.Length().unwrap_or(0))
                .filter_map(|i| found.GetElement(i).ok())
                .map(|child| {
                    let node = look(&child, false);
                    (child, node)
                })
                .collect()
        }
    }
    /// 从里往外，包括它自己，最多 max 层。
    pub fn upward(&self, element: &IUIAutomationElement, max: usize) -> Vec<IUIAutomationElement> {
        let mut out = vec![element.clone()];
        while out.len() < max {
            let Some(next) = self.parent(&out[out.len() - 1]) else { break };
            out.push(next);
        }
        out
    }
    /// 在哪个顶层窗口里。
    pub fn root_window(&self, element: &IUIAutomationElement) -> Option<HWND> {
        self.upward(element, 60).iter().find_map(|item| {
            let hwnd = unsafe { item.CurrentNativeWindowHandle() }.ok()?;
            (!hwnd.is_invalid()).then(|| crate::apps::root_of(hwnd))
        })
    }
}

/// 读出来的控件。编号一直有效，直到控件消失。
#[derive(Default)]
pub struct Tree {
    numbers: HashMap<Vec<i32>, i64>,
    known: HashMap<i64, Element>,
    next: i64,
    /// 读到过的密码框，截图时涂黑。
    hidden: HashMap<i64, Element>,
}
pub struct Reading {
    pub nodes: Vec<Value>,
    pub cut: bool,
}

impl Tree {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn number(&mut self, auto: &Automation, element: &IUIAutomationElement) -> i64 {
        let key = auto.key(element);
        if let Some(found) = self.numbers.get(&key)
            && !key.is_empty()
        {
            return *found;
        }
        // 开了很久的应用会攒下很多已经消失的控件，太多时重新编号。
        if self.known.len() > 20_000 {
            self.numbers.clear();
            self.known.clear();
        }
        self.next += 1;
        if !key.is_empty() {
            self.numbers.insert(key, self.next);
        }
        self.known.insert(self.next, Element(element.clone()));
        self.next
    }
    pub fn find(&self, number: i64) -> Outcome<IUIAutomationElement> {
        self.known.get(&number).map(|found| found.0.clone()).ok_or(Problem("stale_ref"))
    }
    /// 现在还在的密码框在哪。
    pub fn secrets(&mut self) -> Vec<Rect> {
        self.hidden.retain(|_, element| look(&element.0, true).is_some_and(|node| node.secure));
        self.hidden.values().filter_map(|element| Some(look(&element.0, true)?.frame)).collect()
    }

    /// 最多读 max 个、花 seconds 秒，读不完的说明一声。
    pub fn read(&mut self, auto: &Automation, start: &IUIAutomationElement, max: usize, seconds: u64) -> Reading {
        let mut out = Reading { nodes: vec![], cut: false };
        let end = Instant::now() + Duration::from_secs(seconds);
        let node = look(start, true);
        self.visit(auto, start, node, 0, max, end, &mut out);
        out
    }
    #[allow(clippy::too_many_arguments)]
    fn visit(
        &mut self,
        auto: &Automation,
        element: &IUIAutomationElement,
        node: Option<Node>,
        level: usize,
        max: usize,
        end: Instant,
        out: &mut Reading,
    ) {
        if out.nodes.len() >= max || Instant::now() > end || level > 60 {
            out.cut = true;
            return;
        }
        let Some(node) = node else { return };
        let mut children = auto.children(element);
        if !node.role.starts_with("AXMenu") && node.frame.is_empty() && children.is_empty() {
            return;
        }
        let number = self.number(auto, element);
        if node.secure {
            self.hidden.insert(number, Element(element.clone()));
        }
        let mut line = node.print();
        line["ref"] = json!(number);
        line["depth"] = json!(level);
        // 几千行的表只读看得见的那些行。
        if matches!(node.role, "AXList" | "AXTable" | "AXOutline") && children.len() > LONG_LIST {
            let total = children.len();
            children.retain(|(_, child)| child.as_ref().is_some_and(|child| !child.offscreen));
            if children.len() < total {
                line["total"] = json!(total);
            }
        }
        out.nodes.push(line);
        let bar = node.role == "AXMenuBar";
        for (child, mut found) in children {
            if let Some(found) = &mut found
                && bar
                && found.role == "AXMenuItem"
            {
                found.role = "AXMenuBarItem";
            }
            self.visit(auto, &child, found, level + 1, max, end, out);
        }
    }
}
