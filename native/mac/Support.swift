import AppKit
import ApplicationServices

struct Problem: Error {
  let code: String
  init(_ code: String) { self.code = code }
}

private let outputLock = NSLock()
func emit(_ value: [String: Any]) {
  guard let data = try? JSONSerialization.data(withJSONObject: value) else { return }
  outputLock.lock()
  defer { outputLock.unlock() }
  FileHandle.standardOutput.write(data + Data("\n".utf8))
}

func answer(_ id: Int, _ body: () throws -> [String: Any]) {
  do {
    var result = try body()
    result["id"] = id
    result["ok"] = true
    emit(result)
  } catch {
    emit(["id": id, "ok": false, "error": (error as? Problem)?.code ?? "failed"])
  }
}

func permissions() -> [String: Any] {
  [
    "accessibility": AXIsProcessTrusted(),
    "screen": CGPreflightScreenCaptureAccess(),
    "locked": isLocked(),
  ]
}

func isLocked() -> Bool {
  guard let session = CGSessionCopyCurrentDictionary() as? [String: Any] else { return true }
  if session["CGSSessionScreenIsLocked"] as? Bool == true { return true }
  return session[kCGSessionOnConsoleKey as String] as? Bool == false
}

// MARK: - 谁启动的、权限算谁的

@_silgen_name("responsibility_spawnattrs_setdisclaim")
private func setDisclaim(_ attributes: UnsafeMutablePointer<posix_spawnattr_t?>, _ on: Int32) -> Int32

private let ownMark = "MYBOT_HELPER_OWN"

/// 系统默认把子进程的权限算到启动它的应用头上。原地重新启动一次并声明自己负责，
/// 权限就固定记在“MyBot 助手”名下。伪造这个标记只会让权限算到伪造者自己头上。
func becomeOwnProcess() {
  if getenv(ownMark) != nil { return }
  guard let path = Bundle.main.executablePath else { return }
  setenv(ownMark, "1", 1)
  var attributes: posix_spawnattr_t?
  posix_spawnattr_init(&attributes)
  defer { posix_spawnattr_destroy(&attributes) }
  guard setDisclaim(&attributes, 1) == 0 else { return }
  posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETEXEC))
  var arguments: [UnsafeMutablePointer<CChar>?] = CommandLine.arguments.map { strdup($0) } + [nil]
  var pid: pid_t = 0
  // 成功时不会返回，进程编号和标准输入输出都不变。
  _ = posix_spawn(&pid, path, nil, &attributes, &arguments, environ)
}

func path(of pid: pid_t) -> String {
  var buffer = [CChar](repeating: 0, count: 4096)
  return proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 ? String(cString: buffer) : ""
}

/// 装在 MyBot 里面时，只认外面那个 MyBot 启动的；别的程序不能借它的权限操作电脑。
func launchedByMyBot() -> Bool {
  let own = Bundle.main.bundlePath
  guard let outer = own.range(of: ".app/Contents/") else { return true }
  let host = own[..<outer.lowerBound] + ".app/"
  return path(of: getppid()).hasPrefix(host)
}

// MARK: - 应用

/// 永远不碰的：MyBot 自己（不然它能替用户点批准）、系统的授权和密码弹窗、锁屏。
private let untouchable: Set<String> = [
  "com.mybot.app", "com.mybot.helper", "com.apple.SecurityAgent", "com.apple.loginwindow",
  "com.apple.UserNotificationCenter", "com.apple.coreservices.uiagent", "com.apple.LocalAuthentication.UIAgent",
  "com.apple.authorizationhost", "com.apple.ScreenSaver.Engine",
]

func isUntouchable(_ app: NSRunningApplication) -> Bool {
  if app.processIdentifier == getppid() || app.processIdentifier == getpid() { return true }
  guard let id = app.bundleIdentifier else { return true }
  return untouchable.contains(id)
}

func running(_ bundle: String) throws -> NSRunningApplication {
  let found = NSRunningApplication.runningApplications(withBundleIdentifier: bundle)
    .first { !$0.isTerminated }
  guard let found else { throw Problem("app_not_running") }
  if isUntouchable(found) { throw Problem("app_blocked") }
  return found
}

func runningApps() -> [[String: Any]] {
  NSWorkspace.shared.runningApplications
    .filter { $0.activationPolicy == .regular && !isUntouchable($0) }
    .compactMap { app in
      guard let id = app.bundleIdentifier else { return nil }
      return ["app": id, "name": app.localizedName ?? id, "front": app.isActive]
    }
}

/// 装了哪些应用。name 是访达里显示的名字，file 是英文原名，两种说法都能对上。
func installedApps() -> [[String: Any]] {
  let files = FileManager.default
  let home = files.homeDirectoryForCurrentUser.path
  let places = [
    "/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities",
    "/System/Library/CoreServices", "\(home)/Applications",
  ]
  var seen = Set<String>()
  var found: [[String: Any]] = []
  for place in places {
    for item in (try? files.contentsOfDirectory(atPath: place)) ?? [] where item.hasSuffix(".app") {
      // CoreServices 里大多是后台组件，只要访达。
      if place.hasSuffix("CoreServices") && item != "Finder.app" { continue }
      let full = "\(place)/\(item)"
      guard let id = Bundle(path: full)?.bundleIdentifier, seen.insert(id).inserted else { continue }
      let shown = files.displayName(atPath: full)
      found.append([
        "app": id, "name": shown.hasSuffix(".app") ? String(shown.dropLast(4)) : shown,
        "file": String(item.dropLast(4)),
      ])
    }
  }
  return found
}

func wait(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }

/// 反复看，直到成立或超时。
@discardableResult
func until(_ seconds: Double, _ done: () -> Bool) -> Bool {
  let end = Date().addingTimeInterval(seconds)
  while !done() {
    if Date() > end { return false }
    wait(0.05)
  }
  return true
}
