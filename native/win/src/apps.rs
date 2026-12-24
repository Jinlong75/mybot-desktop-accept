//! 有哪些应用、哪些窗口是谁的。应用编号：商店应用用包名（Microsoft.WindowsNotepad_8wekyb3d8bbwe），
//! 其余用程序文件名的小写（wechat.exe）。
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, WIN32_FIND_DATAW,
};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms, FOLDERID_Programs, IEnumShellItems, IShellItem,
    IShellLinkW, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHFILEINFOW,
    SHGFI_DISPLAYNAME, SHGetFileInfoW, SHGetKnownFolderItem, SHGetKnownFolderPath, SIGDN, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    SW_SHOWNORMAL, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};

use crate::support::*;

/// 永远不碰的：MyBot 自己（不然它能替用户点批准）、系统的确认和密码弹窗、锁屏、任务栏和开始菜单。
const UNTOUCHABLE: &[&str] = &[
    "mybot.exe",
    "mybot-helper.exe",
    "consent.exe",
    "credentialuibroker.exe",
    "logonui.exe",
    "lockapp.exe",
    "winlogon.exe",
    "securityhealthhost.exe",
    "securityhealthsystray.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "textinputhost.exe",
];

#[derive(Clone, Debug)]
pub struct Window {
    pub hwnd: HWND,
    pub pid: u32,
    pub app: String,
}

pub fn class_of(hwnd: HWND) -> String {
    let mut name = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}
pub fn title_of(hwnd: HWND) -> String {
    let mut text = [0u16; 512];
    let length = unsafe { GetWindowTextW(hwnd, &mut text) };
    String::from_utf16_lossy(&text[..length.max(0) as usize])
}
pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}
pub fn root_of(hwnd: HWND) -> HWND {
    unsafe { GetAncestor(hwnd, GA_ROOT) }
}
/// 看得见的那一块，不含系统在四周加的透明边。
pub fn frame_of(hwnd: HWND) -> Rect {
    let mut frame = windows::Win32::Foundation::RECT::default();
    unsafe {
        let known = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            size_of_val(&frame) as u32,
        );
        if known.is_err() || Rect::from(frame).is_empty() {
            let _ = GetWindowRect(hwnd, &mut frame);
        }
    }
    frame.into()
}
pub fn is_small(hwnd: HWND) -> bool {
    unsafe { IsIconic(hwnd).as_bool() }
}
/// 藏在别的虚拟桌面，或者商店应用留着没显示的。
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) }.is_ok() && cloaked != 0
}

pub fn path_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 1024];
        let mut size = path.len() as u32;
        let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        read.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&path[..size as usize])))
    }
}
fn package_of(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = [0u16; 256];
        let mut size = name.len() as u32;
        let read = GetPackageFamilyName(process, &mut size, Some(PWSTR(name.as_mut_ptr())));
        let _ = CloseHandle(process);
        (read.0 == 0).then(|| wide(&name)).filter(|name| !name.is_empty())
    }
}
/// 程序文件名里不能当编号的字（空格、中文）写成 _码点_。
pub fn id_of(file: &str) -> String {
    file.to_lowercase()
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '.' | '-' | '_' => c.to_string(),
            _ => format!("_{:x}_", c as u32),
        })
        .collect()
}
fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 同一个进程编号可能给了别的程序，所以连路径一起记。
static KNOWN: Mutex<Option<HashMap<(u32, PathBuf), String>>> = Mutex::new(None);
pub fn app_of(pid: u32) -> Option<String> {
    let path = path_of(pid)?;
    let key = (pid, path);
    if let Some(found) = KNOWN.lock().unwrap().get_or_insert_default().get(&key) {
        return Some(found.clone());
    }
    let app = package_of(pid).unwrap_or_else(|| id_of(&file_name(&key.1)));
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_default();
    if known.len() > 2000 {
        known.clear();
    }
    known.insert(key, app.clone());
    Some(app)
}

/// 商店应用的窗口由系统代管，里面那个才是它自己。
fn real_pid(hwnd: HWND) -> u32 {
    let outer = pid_of(hwnd);
    if class_of(hwnd) != "ApplicationFrameWindow" {
        return outer;
    }
    unsafe extern "system" fn look(child: HWND, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut (u32, u32)) };
        let pid = pid_of(child);
        if pid != found.0 && class_of(child) == "Windows.UI.Core.CoreWindow" {
            found.1 = pid;
            return false.into();
        }
        true.into()
    }
    let mut found = (outer, outer);
    let _ = unsafe { EnumChildWindows(Some(hwnd), Some(look), LPARAM(&raw mut found as isize)) };
    found.1
}

fn parent_pid() -> u32 {
    static PARENT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PARENT.get_or_init(|| {
        use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
        use windows::Win32::System::Threading::{GetCurrentProcess, PROCESS_BASIC_INFORMATION};
        let mut info = PROCESS_BASIC_INFORMATION::default();
        let mut size = 0;
        let read = unsafe {
            NtQueryInformationProcess(
                GetCurrentProcess(),
                ProcessBasicInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                &mut size,
            )
        };
        if read.is_ok() { info.InheritedFromUniqueProcessId as u32 } else { 0 }
    })
}
/// 启动助手的那个（MyBot）和助手自己。
pub fn is_ours(pid: u32) -> bool {
    pid == std::process::id() || pid == parent_pid()
}
pub fn is_untouchable(pid: u32, app: &str) -> bool {
    is_ours(pid) || UNTOUCHABLE.contains(&app)
}
/// 桌面和任务栏也归资源管理器，但不是窗口。
pub fn is_shell(hwnd: HWND) -> bool {
    matches!(
        class_of(hwnd).as_str(),
        "Progman"
            | "WorkerW"
            | "#32769"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Button"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
    )
}

/// 屏幕上的窗口，最上面的在前。popups 把菜单、下拉这些没有标题的小窗口也算上。
pub fn windows(popups: bool) -> Vec<Window> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { &mut *(list.0 as *mut Vec<HWND>) }.push(hwnd);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut all as isize)) };
    all.into_iter()
        .filter(|hwnd| unsafe {
            if !IsWindowVisible(*hwnd).as_bool() || is_cloaked(*hwnd) || is_shell(*hwnd) {
                return false;
            }
            let style = GetWindowLongW(*hwnd, GWL_EXSTYLE) as u32;
            if style & WS_EX_TRANSPARENT.0 != 0 {
                return false;
            }
            popups
                || (style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
                    && (!title_of(*hwnd).is_empty() || GetWindow(*hwnd, GW_OWNER).is_err())
                    && (is_small(*hwnd) || frame_of(*hwnd).size() > 400))
        })
        .filter_map(|hwnd| {
            let pid = real_pid(hwnd);
            Some(Window { hwnd, pid, app: app_of(pid)? })
        })
        .collect()
}

/// 有的快捷方式指向的是启动器，真正开着的是同一个文件夹里的另一个程序：启动器 → 那个程序。
static ALIAS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// 打开以后没等到它自己的窗口：看看是不是启动器，新出来的窗口是同一个安装文件夹里的程序。
pub fn follow(app: &str, before: &[Window]) -> bool {
    let Some(home) = installed().iter().find(|item| item.app == app).and_then(|item| {
        let target = points_to(Path::new(&item.open))?;
        target.parent().map(Path::to_path_buf)
    }) else {
        return false;
    };
    // 装在系统文件夹里的不算，那里什么都有。
    if home.components().count() < 3 || home.starts_with(std::env::var("SystemRoot").unwrap_or_default()) {
        return false;
    }
    let Some(found) = windows(false).into_iter().find(|window| {
        !before.iter().any(|old| old.hwnd == window.hwnd)
            && path_of(window.pid).is_some_and(|path| path.starts_with(&home))
    }) else {
        return false;
    };
    ALIAS.lock().unwrap().get_or_insert_default().insert(app.into(), found.app);
    true
}

/// 点名的那个应用的窗口。没开、不许碰、用管理员身份打开的，各说各的原因。
pub fn windows_of(app: &str) -> Outcome<Vec<Window>> {
    let other = ALIAS.lock().unwrap().as_ref().and_then(|known| known.get(app).cloned());
    let is_it = |window: &Window| window.app == app || other.as_ref() == Some(&window.app);
    let found: Vec<Window> = windows(false).into_iter().filter(is_it).collect();
    let Some(first) = found.first() else { return no("app_not_running") };
    if found.iter().any(|window| is_untouchable(window.pid, &window.app)) {
        return no("app_blocked");
    }
    if is_elevated(first.pid) {
        return no("app_elevated");
    }
    Ok(found)
}

pub fn foreground() -> Option<Window> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    let hwnd = root_of(hwnd);
    let pid = real_pid(hwnd);
    Some(Window { hwnd, pid, app: app_of(pid)? })
}

pub fn running() -> Value {
    let front = foreground().map(|window| window.app);
    let mut seen = HashSet::new();
    let list: Vec<Value> = windows(false)
        .into_iter()
        .filter(|window| !is_untouchable(window.pid, &window.app) && seen.insert(window.app.clone()))
        .map(|window| {
            json!({ "app": window.app, "name": name_of(&window), "front": front.as_deref() == Some(&window.app) })
        })
        .collect();
    json!({ "apps": list })
}

/// 开始菜单里叫什么就叫什么；没有的看程序自己写的说明。
pub fn name_of(window: &Window) -> String {
    if let Some(item) = installed().iter().find(|item| item.app == window.app) {
        return item.name.clone();
    }
    let Some(path) = path_of(window.pid) else { return window.app.clone() };
    described(&path).unwrap_or_else(|| {
        path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| window.app.clone())
    })
}

/// 程序文件里写的“文件说明”。
fn described(path: &Path) -> Option<String> {
    let file = to_wide(&path.to_string_lossy());
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |what: &str| -> Option<(*const u16, u32)> {
            let mut at = std::ptr::null_mut();
            let mut length = 0;
            let what = to_wide(what);
            VerQueryValueW(data.as_ptr().cast(), PCWSTR(what.as_ptr()), &mut at, &mut length)
                .as_bool()
                .then_some((at as *const u16, length))
                .filter(|(at, length)| !at.is_null() && *length > 0)
        };
        let (language, _) = query("\\VarFileInfo\\Translation")?;
        let (a, b) = (*language, *language.add(1));
        let (text, length) = query(&format!("\\StringFileInfo\\{a:04x}{b:04x}\\FileDescription"))?;
        let text = wide(std::slice::from_raw_parts(text, length as usize)).trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub app: String,
    pub name: String,
    pub file: String,
    /// 拿什么去打开。
    pub open: String,
}
static INSTALLED: Mutex<Option<(std::time::Instant, Vec<Installed>)>> = Mutex::new(None);

/// 装了哪些应用，看开始菜单。一分钟内不重看。
pub fn installed() -> Vec<Installed> {
    if let Some((at, list)) = &*INSTALLED.lock().unwrap()
        && at.elapsed().as_secs() < 60
    {
        return list.clone();
    }
    let mut seen = HashSet::new();
    let mut list: Vec<Installed> = Vec::new();
    for item in shortcuts().into_iter().chain(packaged()).chain(built_in()) {
        if !UNTOUCHABLE.contains(&item.app.as_str()) && seen.insert(item.app.clone()) {
            list.push(item);
        }
    }
    *INSTALLED.lock().unwrap() = Some((std::time::Instant::now(), list.clone()));
    list
}

fn built_in() -> Vec<Installed> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    [("explorer.exe", "explorer.exe"), ("notepad.exe", "System32\\notepad.exe")]
        .into_iter()
        .filter_map(|(app, tail)| {
            let path = Path::new(&root).join(tail);
            path.is_file().then(|| Installed {
                app: app.into(),
                name: described(&path).unwrap_or_else(|| app.trim_end_matches(".exe").into()),
                file: app.trim_end_matches(".exe").into(),
                open: path.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// 开始菜单里的快捷方式，读出它指向哪个程序。
fn shortcuts() -> Vec<Installed> {
    fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 5 {
                    walk(&path, depth + 1, found);
                }
            } else if path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("lnk")) {
                found.push(path);
            }
        }
    }
    let mut links = Vec::new();
    for folder in [FOLDERID_CommonPrograms, FOLDERID_Programs] {
        if let Ok(place) = unsafe { SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None) } {
            walk(&PathBuf::from(take(place)), 0, &mut links);
        }
    }
    let leaving = regex::Regex::new(r"(?i)卸载|uninstall|\bremove\b").unwrap();
    links
        .into_iter()
        .filter_map(|link| {
            let target = points_to(&link)?;
            let mut file = file_name(&target);
            // 自动更新的那种壳：真正的程序写在参数里。
            if file.eq_ignore_ascii_case("update.exe") {
                file = started(&link)?;
            }
            let name = shown(&link)?;
            if !file.to_lowercase().ends_with(".exe") || leaving.is_match(&name) || leaving.is_match(&file) {
                return None;
            }
            Some(Installed {
                app: id_of(&file),
                name,
                file: Path::new(&file).file_stem()?.to_string_lossy().into_owned(),
                open: link.to_string_lossy().into_owned(),
            })
        })
        .collect()
}
fn opened(link: &Path) -> Option<IShellLinkW> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shell.cast().ok()?;
        file.Load(PCWSTR(to_wide(&link.to_string_lossy()).as_ptr()), STGM_READ).ok()?;
        Some(shell)
    }
}
fn started(link: &Path) -> Option<String> {
    let mut text = [0u16; 1024];
    unsafe { opened(link)?.GetArguments(&mut text) }.ok()?;
    let text = wide(&text);
    let rest = text.split_once("--processStart")?.1.trim_start_matches([' ', '=', '"']);
    Some(rest.split(['"', ' ']).next()?.to_string()).filter(|name| !name.is_empty())
}
fn points_to(link: &Path) -> Option<PathBuf> {
    unsafe {
        let shell = opened(link)?;
        let mut path = [0u16; MAX_PATH as usize * 4];
        shell.GetPath(&mut path, &mut WIN32_FIND_DATAW::default(), 0).ok()?;
        Some(PathBuf::from(wide(&path))).filter(|path| !path.as_os_str().is_empty())
    }
}
/// 资源管理器里显示的名字，系统是中文时就是中文。
fn shown(path: &Path) -> Option<String> {
    let mut info = SHFILEINFOW::default();
    let file = to_wide(&path.to_string_lossy());
    let done = unsafe {
        SHGetFileInfoW(
            PCWSTR(file.as_ptr()),
            Default::default(),
            Some(&mut info),
            size_of_val(&info) as u32,
            SHGFI_DISPLAYNAME,
        )
    };
    let name = if done == 0 { file_name(path) } else { wide(&info.szDisplayName) };
    Some(name.trim_end_matches(".lnk").to_string()).filter(|name| !name.is_empty())
}
fn take(text: PWSTR) -> String {
    unsafe {
        let out = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        out
    }
}

/// 商店应用没有快捷方式，另外列。
fn packaged() -> Vec<Installed> {
    let mut found = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else {
            return found;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return found };
        loop {
            let mut next = [None];
            if items.Next(&mut next, None).is_err() {
                break;
            }
            let [Some(item)] = next else { break };
            let text = |kind: SIGDN| item.GetDisplayName(kind).map(take).unwrap_or_default();
            let id = text(SIGDN_PARENTRELATIVEPARSING);
            // “包名!里面的哪一个”。
            let Some((family, _)) = id.split_once('!') else { continue };
            found.push(Installed {
                app: family.to_string(),
                name: text(SIGDN_NORMALDISPLAY),
                file: family.split('_').next().unwrap_or(family).rsplit('.').next().unwrap_or(family).to_string(),
                open: format!("shell:AppsFolder\\{id}"),
            });
        }
    }
    found
}

/// MyBot 只交过来几个环境变量（它的里面可能有密钥）。从这里打开的应用要一份完整的，直接向系统要这个用户的。
fn own_environment() {
    use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
    use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let mut token = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token).is_err() {
            return;
        }
        let mut block = std::ptr::null_mut();
        if CreateEnvironmentBlock(&mut block, Some(token), false).is_ok() {
            let mut at = block as *const u16;
            while *at != 0 {
                let line = PCWSTR(at);
                at = at.add(line.len() + 1);
                // 开头是等号的是系统自己用的。
                if let Ok(line) = line.to_string()
                    && let Some((name, value)) = line.split_once('=')
                    && !name.is_empty()
                {
                    std::env::set_var(name, value);
                }
            }
            let _ = DestroyEnvironmentBlock(block);
        }
        let _ = CloseHandle(token);
    });
}

pub fn launch(app: &str) -> Outcome<()> {
    own_environment();
    let Some(item) = installed().into_iter().find(|item| item.app == app) else { return no("app_missing") };
    let file = to_wide(&item.open);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|_| Problem("app_not_running"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids() {
        assert_eq!(super::id_of("WeChat.exe"), "wechat.exe");
        assert_eq!(super::id_of("WPS Office.exe"), "wps_20_office.exe");
        // 编号只能有字母、数字和 . _ -，见 src/shared/desktop.ts。
        assert_eq!(super::id_of("微信.exe"), "_5fae__4fe1_.exe");
    }
}
