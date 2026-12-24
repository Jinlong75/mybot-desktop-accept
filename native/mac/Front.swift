import AppKit
import ApplicationServices

/// 用户现在用着的应用。先只说是哪个；MyBot 看过名单、确认能看以后再点名要，才给标题和选中的文字。
final class Front {
  /// 叫醒过的应用，不重复叫。
  private var woken = Set<pid_t>()

  func run(_ request: [String: Any]) throws -> [String: Any] {
    if isLocked() { throw Problem("screen_locked") }
    guard let app = NSWorkspace.shared.frontmostApplication, !isUntouchable(app), let id = app.bundleIdentifier
    else { return ["none": true] }
    let out: [String: Any] = ["app": id, "name": app.localizedName ?? id]
    guard let asked = request["detail"] as? String else { return out }
    // 确认之后用户换了应用：不给，免得给出没问过的那个。
    if asked != id { throw Problem("changed") }
    guard AXIsProcessTrusted() else { throw Problem("no_accessibility") }
    return out.merging(detail(app, secret: request["secret"] as? String)) { a, _ in a }
  }

  private func detail(_ app: NSRunningApplication, secret: String?) -> [String: Any] {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    var out: [String: Any] = [:]
    if let window = element(root, kAXFocusedWindowAttribute) ?? element(root, kAXMainWindowAttribute) {
      out["title"] = String((attribute(window, kAXTitleAttribute) as? String ?? "").prefix(300))
    }
    var picked = selected(root, secret)
    // 用网页技术做的应用平时不给出控件，要先说一声。
    if picked == nil, woken.insert(app.processIdentifier).inserted,
      AXUIElementSetAttributeValue(root, "AXManualAccessibility" as CFString, kCFBooleanTrue) == .success
    {
      wait(0.4)
      picked = selected(root, secret)
    }
    if let picked, !picked.isEmpty {
      out["selected"] = String(picked.prefix(textLimit))
      if picked.count > textLimit { out["cut"] = true }
    }
    return out
  }
  private let textLimit = 4000

  /// 找不到正在用的控件时返回 nil。密码、验证码框里的一个字都不给。
  private func selected(_ root: AXUIElement, _ secret: String?) -> String? {
    guard let focus = element(root, kAXFocusedUIElementAttribute), let node = look(focus) else { return nil }
    if node.secure || isSecret("\(node.name) \(node.hint)", secret) { return "" }
    if let text = attribute(focus, kAXSelectedTextAttribute) as? String, !text.isEmpty { return text }
    // 网页里选中的字记在整页上，不在某个框里。
    var current: AXUIElement? = focus
    for _ in 0..<20 {
      guard let now = current else { break }
      if let range = attribute(now, "AXSelectedTextMarkerRange") {
        var text: CFTypeRef?
        if AXUIElementCopyParameterizedAttributeValue(now, "AXStringForTextMarkerRange" as CFString, range, &text)
          == .success, let text = text as? String, !text.isEmpty
        {
          return text
        }
      }
      if attribute(now, kAXRoleAttribute) as? String == kAXWindowRole as String { break }
      current = element(now, kAXParentAttribute)
    }
    return ""
  }

  /// 哪些框只有用户自己能看，说法由 MyBot 传进来。没传或者写错了都当作不能看。
  private func isSecret(_ text: String, _ pattern: String?) -> Bool {
    guard let pattern, let rule = try? NSRegularExpression(pattern: pattern, options: .caseInsensitive)
    else { return true }
    return rule.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)) != nil
  }
}

/// 按住说话：盯着传进来的那几个键什么时候松开。只查这几个键是不是按着，不收键盘事件，别的键看不到。
final class Hold {
  private let queue = DispatchQueue(label: "hold", qos: .userInteractive)
  private var timer: DispatchSourceTimer?

  func start(_ request: [String: Any]) throws -> [String: Any] {
    guard let keys = request["keys"] as? String else { throw Problem("bad_request") }
    let (code, flags) = try Input.parse(keys)
    let limit = Double(min(max(request["ms"] as? Int ?? 60_000, 100), 300_000)) / 1000
    return queue.sync {
      stopNow()
      // 哪张表里看得到按着，就一直看那一张。
      let tables: [CGEventSourceStateID] = [.hidSystemState, .combinedSessionState]
      guard let table = tables.first(where: { Self.isDown(code, flags, $0) }) else { return ["held": false] }
      let end = Date().addingTimeInterval(limit)
      let clock = DispatchSource.makeTimerSource(queue: queue)
      clock.schedule(deadline: .now() + 0.01, repeating: 0.01)
      clock.setEventHandler { [self] in
        let late = Date() > end
        if !late, Self.isDown(code, flags, table) { return }
        stopNow()
        emit(["event": "released", "keys": keys, "why": late ? "timeout" : "up"])
      }
      timer = clock
      clock.resume()
      return ["held": true]
    }
  }

  /// 不盯了，也不再报松开。
  func stop() { queue.sync { stopNow() } }
  private func stopNow() {
    timer?.cancel()
    timer = nil
  }

  private static func isDown(_ code: CGKeyCode, _ flags: CGEventFlags, _ table: CGEventSourceStateID) -> Bool {
    CGEventSource.keyState(table, key: code) && CGEventSource.flagsState(table).isSuperset(of: flags)
  }
}
