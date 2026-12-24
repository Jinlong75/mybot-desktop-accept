import AppKit
import ApplicationServices

/// MyBot 能让助手做的全部事情。
final class Desk {
  let urgent: Set<String> = ["status", "go", "end", "hold"]
  let hold = Hold()
  private let ahead = Front()
  private let tree = Tree()
  private let input = Input()
  private let lock = NSLock()
  /// 操作前在最前面的应用，做完换回来。end 不排队，所以要加锁。
  private var before: NSRunningApplication?
  /// 每个应用上一张截图，按图上的位置点时用。
  private var seen: [pid_t: Shot] = [:]

  func run(_ op: String, _ request: [String: Any]) throws -> [String: Any] {
    switch op {
    case "status": return permissions()
    case "request":
      if request["what"] as? String == "screen" {
        CGRequestScreenCaptureAccess()
      } else {
        AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue(): true] as CFDictionary)
      }
      return permissions()
    case "installed": return ["apps": installedApps()]
    case "running": return ["apps": runningApps()]
    case "begin":
      try trusted()
      if isLocked() { throw Problem("screen_locked") }
      overlay.say(request["words"] as? [String: String] ?? [:])
      try watcher.begin()
      return [:]
    case "go":
      watcher.go()
      return [:]
    case "end":
      watcher.end()
      lock.lock()
      let back = before
      before = nil
      lock.unlock()
      if request["restore"] as? Bool == true, let back, !back.isTerminated { raise(back) }
      return [:]
    case "front": return try ahead.run(request)
    case "hold":
      if request["off"] as? Bool == true {
        hold.stop()
        return [:]
      }
      return try hold.start(request)
    case "open": return try open(string(request, "app"))
    case "read": return try read(request)
    case "inspect":
      let app = try target(request)
      let element = try tree.find(number(request, "ref"))
      return try describe(element, in: app)
    case "focus":
      let app = try target(request)
      guard let focus = element(tree.root(app), kAXFocusedUIElementAttribute) else { return ["none": true] }
      return try describe(focus, in: app)
    case "hit": return try hit(request)
    case "act": return try act(request)
    case "shot":
      try trusted()
      let app = request["app"] is String ? try target(request) : nil
      // 给人和模型看的，先找一遍密码框好涂黑；右栏每秒一张的用上次找到的。
      if let app, request["scan"] as? Bool == true {
        for window in tree.windows(tree.root(app)).prefix(3) { _ = tree.read(window, seconds: 2) }
      }
      let shot = try capture(
        only: app, hidden: Set(request["hidden"] as? [String] ?? []), secrets: tree.secrets,
        maxWidth: request["maxWidth"] as? Int ?? 1280)
      if let app, request["keep"] as? Bool == true { seen[app.processIdentifier] = shot }
      return [
        "data": shot.data.base64EncodedString(), "width": shot.width, "height": shot.height,
        "area": rect(shot.area),
      ]
    default: throw Problem("bad_request")
    }
  }

  private func trusted() throws {
    guard AXIsProcessTrusted() else { throw Problem("no_accessibility") }
  }
  private func string(_ request: [String: Any], _ key: String) throws -> String {
    guard let value = request[key] as? String else { throw Problem("bad_request") }
    return value
  }
  private func number(_ request: [String: Any], _ key: String) throws -> Int {
    guard let value = request[key] as? Int else { throw Problem("bad_request") }
    return value
  }
  private func target(_ request: [String: Any]) throws -> NSRunningApplication {
    try trusted()
    return try running(string(request, "app"))
  }

  // MARK: - 打开、读

  private func open(_ bundle: String) throws -> [String: Any] {
    try trusted()
    guard let place = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle) else {
      throw Problem("app_missing")
    }
    let setup = NSWorkspace.OpenConfiguration()
    setup.activates = false
    setup.addsToRecentItems = false
    let done = DispatchSemaphore(value: 0)
    NSWorkspace.shared.openApplication(at: place, configuration: setup) { _, _ in done.signal() }
    _ = done.wait(timeout: .now() + 15)
    var app: NSRunningApplication?
    until(10) {
      app = try? running(bundle)
      return app?.isFinishedLaunching ?? false
    }
    guard let app else { throw Problem("app_not_running") }
    let root = tree.root(app)
    if !until(4, { !elements(root, kAXWindowsAttribute).isEmpty }) {
      // 开着但窗口都关了：像点程序坞图标那样再叫一次。
      setup.activates = true
      NSWorkspace.shared.openApplication(at: place, configuration: setup) { _, _ in }
      until(4) { !elements(root, kAXWindowsAttribute).isEmpty }
    }
    return ["name": app.localizedName ?? bundle]
  }

  private func read(_ request: [String: Any]) throws -> [String: Any] {
    if isLocked() { throw Problem("screen_locked") }
    let app = try target(request)
    let root = tree.root(app)
    let windows = tree.windows(root)
    var out: [String: Any] = [
      "name": app.localizedName ?? "", "front": app.isActive,
      "windows": windows.map { window in
        let node = look(window)
        return ["ref": tree.number(window), "title": node?.name ?? "", "small": attribute(window, kAXMinimizedAttribute) as? Bool ?? false]
      },
    ]
    if request["menus"] as? Bool == true {
      guard let bar = element(root, kAXMenuBarAttribute) else { throw Problem("no_window") }
      let (nodes, cut) = tree.read(bar, max: 1200, seconds: 6)
      out["nodes"] = nodes
      out["cut"] = cut
      return out
    }
    let start: AXUIElement
    if let ref = request["window"] as? Int {
      start = try tree.find(ref)
    } else if let first = windows.first {
      start = first
    } else {
      out["nodes"] = []
      out["cut"] = false
      return out
    }
    out["window"] = tree.number(start)
    let (nodes, cut) = tree.read(start)
    out["nodes"] = nodes
    out["cut"] = cut
    // 右键菜单不在窗口下面，另外读。
    if let focus = element(root, kAXFocusedUIElementAttribute) {
      out["focus"] = tree.number(focus)
      if let node = look(focus), node.role == kAXMenuRole as String || node.role == kAXMenuItemRole as String {
        out["menu"] = tree.read(element(focus, kAXParentAttribute) ?? focus, max: 200, seconds: 2).nodes
      }
    }
    return out
  }

  /// 动手前看清楚的样子：是什么、所在窗口、弹窗里的字、默认按钮。
  private func describe(_ target: AXUIElement, in app: NSRunningApplication) throws -> [String: Any] {
    guard let node = look(target) else { throw Problem("stale_ref") }
    var out = node.print
    out["ref"] = tree.number(target)
    out["can"] = actions(target)
    // 没有名字的按钮、一整行，用里面的字当名字。
    if node.name.isEmpty { out["inner"] = words(in: target, max: 12).joined(separator: " ") }
    var up: AXUIElement? = target
    var steps = 0
    while let current = up, steps < 40 {
      let role = attribute(current, kAXRoleAttribute) as? String
      let subrole = attribute(current, kAXSubroleAttribute) as? String
      let sheet = role == kAXSheetRole as String
      let dialog =
        sheet || role == kAXPopoverRole as String || subrole == kAXDialogSubrole as String
        || subrole == kAXSystemDialogSubrole as String
      if dialog && out["dialog"] == nil { out["dialog"] = words(in: current, max: 30).joined(separator: "\n") }
      if role == kAXWindowRole as String || sheet {
        if out["window"] == nil { out["window"] = attribute(current, kAXTitleAttribute) as? String ?? "" }
        if out["submit"] == nil, let button = element(current, kAXDefaultButtonAttribute), let main = look(button) {
          out["submit"] = main.name
        }
        if role == kAXWindowRole as String { break }
      }
      up = element(current, kAXParentAttribute)
      steps += 1
    }
    return out
  }

  /// 里面的文字和按钮名。密码框不算。
  private func words(in start: AXUIElement, max: Int) -> [String] {
    var found: [String] = []
    var queue = [start]
    var seen = 0
    while !queue.isEmpty, found.count < max, seen < 200 {
      let current = queue.removeFirst()
      seen += 1
      guard let node = look(current) else { continue }
      if !CFEqual(current, start) || node.role == kAXStaticTextRole as String {
        let text = node.name.isEmpty && node.role == kAXStaticTextRole as String ? node.value : node.name
        if !text.isEmpty { found.append(String(text.prefix(300))) }
      }
      queue.append(contentsOf: node.children)
    }
    return found
  }

  private func hit(_ request: [String: Any]) throws -> [String: Any] {
    let app = try target(request)
    let element = try under(point(request, app), app)
    return try describe(element, in: app)
  }
  /// 图上的位置换成屏幕上的。截图以后窗口挪过、关掉了就不算数。
  private func point(_ request: [String: Any], _ app: NSRunningApplication) throws -> CGPoint {
    guard let x = request["x"] as? NSNumber, let y = request["y"] as? NSNumber else { throw Problem("bad_request") }
    guard let shot = seen[app.processIdentifier] else { throw Problem("look_first") }
    let now = places(of: Array(shot.windows.keys))
    if now.count != shot.windows.count { throw Problem("look_first") }
    for (id, frame) in shot.windows {
      guard let current = now[id], abs(current.minX - frame.minX) < 2, abs(current.minY - frame.minY) < 2,
        abs(current.width - frame.width) < 2, abs(current.height - frame.height) < 2
      else { throw Problem("look_first") }
    }
    let place = CGPoint(x: shot.area.minX + x.doubleValue, y: shot.area.minY + y.doubleValue)
    if !shot.area.contains(place) { throw Problem("nothing_there") }
    return place
  }
  /// 这个位置最上面的控件，必须是目标应用的。盖着别的窗口就不点。
  private func under(_ point: CGPoint, _ app: NSRunningApplication) throws -> AXUIElement {
    var found: AXUIElement?
    guard
      AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &found)
        == .success, let found
    else { throw Problem("nothing_there") }
    let pid = owner(found)
    if pid == getpid() {
      // 碰到的是自己画的边框。它不挡点击，看它下面最上面的那个窗口是谁的。
      guard top(at: point) == app.processIdentifier else { throw Problem("covered") }
      var inner: AXUIElement?
      guard AXUIElementCopyElementAtPosition(tree.root(app), Float(point.x), Float(point.y), &inner) == .success,
        let inner
      else { throw Problem("nothing_there") }
      return inner
    }
    if pid != app.processIdentifier {
      // 打开、存储面板由系统的小程序代画。
      let other = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
      if !other.hasPrefix("com.apple.appkit.xpc.") { throw Problem("covered") }
    }
    return found
  }

  /// 这个位置最上面是哪个程序的窗口，不算自己画的。
  private func top(at point: CGPoint) -> pid_t? {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    for item in list as? [[String: Any]] ?? [] {
      guard let pid = item[kCGWindowOwnerPID as String] as? pid_t, pid != getpid(),
        item[kCGWindowAlpha as String] as? Double ?? 1 > 0, let bounds = item[kCGWindowBounds as String],
        let frame = CGRect(dictionaryRepresentation: bounds as! CFDictionary), frame.contains(point)
      else { continue }
      if isBackdrop(pid, frame, point) { continue }
      return pid
    }
    return nil
  }
  /// 程序坞、截屏程序一直有一个铺满全屏的透明窗口，不挡点击。程序坞图标那一条还是算挡住。
  private func isBackdrop(_ pid: pid_t, _ frame: CGRect, _ point: CGPoint) -> Bool {
    let owner = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
    guard ["com.apple.dock", "com.apple.screencaptureui"].contains(owner) else { return false }
    var display = CGDirectDisplayID()
    var count: UInt32 = 0
    guard CGGetDisplaysWithPoint(point, 1, &display, &count) == .success, count > 0, frame == CGDisplayBounds(display)
    else { return false }
    let flipped = CGPoint(x: point.x, y: CGDisplayBounds(CGMainDisplayID()).height - point.y)
    return NSScreen.screens.contains { $0.visibleFrame.contains(flipped) }
  }

  // MARK: - 动手

  private func act(_ request: [String: Any]) throws -> [String: Any] {
    try watcher.check()
    let app = try target(request)
    let kind = try string(request, "do")
    var on: AXUIElement?
    if request["ref"] != nil {
      let element = try tree.find(number(request, "ref"))
      guard let node = look(element) else { throw Problem("stale_ref") }
      try same(node, request)
      if !node.enabled { throw Problem("disabled") }
      on = element
    }
    var how = "ax"
    switch kind {
    case "press": how = try press(need(on), app)
    case "double": how = try mouse(need(on), app, count: 2)
    case "menu":
      let element = try need(on)
      if AXUIElementPerformAction(element, kAXShowMenuAction as CFString) != .success {
        how = try mouse(element, app, count: 1, right: true)
      }
    case "set": how = try fill(need(on), string(request, "text"), app)
    case "type":
      if let on { try focus(on, app) }
      how = try insert(string(request, "text"), app)
    case "key":
      if let on { try focus(on, app) }
      let (code, flags) = try Input.parse(string(request, "text"))
      try front(app)
      try watcher.check()
      input.plainKeyboard { input.press(code, flags) }
      how = "keys"
    case "scroll": how = try scroll(on, request["amount"] as? Int ?? 1, app)
    case "click":
      let place = try point(request, app)
      try front(app)
      guard let node = look(try under(place, app)) else { throw Problem("stale_ref") }
      if node.secure { throw Problem("user_only_field") }
      try same(node, request)
      try input.click(count: request["count"] as? Int ?? 1) {
        try watcher.check()
        return try point(request, app)
      }
      how = "mouse"
    default: throw Problem("bad_request")
    }
    wait(0.25)
    return ["how": how]
  }

  /// 批准之后、上一个动作之后，它可能已经不是原来那个了。
  private func same(_ node: Node, _ request: [String: Any]) throws {
    guard let expect = request["expect"] as? [String: Any] else { return }
    if expect["role"] as? String != node.role || expect["name"] as? String != node.name
      || (expect["sub"] as? String ?? "") != node.subrole
    {
      throw Problem("changed")
    }
  }

  private func need(_ element: AXUIElement?) throws -> AXUIElement {
    guard let element else { throw Problem("bad_request") }
    return element
  }

  /// 要用真的鼠标键盘时才把应用放到最前面。
  private func front(_ app: NSRunningApplication) throws {
    if isFront(app) { return }
    lock.lock()
    if before == nil { before = NSWorkspace.shared.frontmostApplication }
    lock.unlock()
    raise(app)
    if !until(1, { isFront(app) }) {
      app.activate()
      if !until(1, { isFront(app) }) { throw Problem("not_front") }
    }
    wait(0.1)
  }
  private func isFront(_ app: NSRunningApplication) -> Bool {
    NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
  }
  /// 新系统不让后台程序直接把别的应用叫到前面，先用辅助功能的办法。
  private func raise(_ app: NSRunningApplication) {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    if !set(root, kAXFrontmostAttribute, kCFBooleanTrue) { app.activate() }
  }

  private func press(_ target: AXUIElement, _ app: NSRunningApplication) throws -> String {
    let can = actions(target)
    for name in [kAXPressAction, kAXPickAction, kAXConfirmAction] where can.contains(name) {
      let result = AXUIElementPerformAction(target, name as CFString)
      // 弹出对话框的按钮会等到对话框关掉才回话，当作已经按下。
      if result == .success || result == .cannotComplete { return "ax" }
    }
    // 一行、一格：选中它。
    var row: AXUIElement? = target
    for _ in 0..<4 {
      guard let current = row else { break }
      if let role = attribute(current, kAXRoleAttribute) as? String,
        [kAXRowRole, kAXCellRole, kAXOutlineRowSubrole].contains(role), settable(current, kAXSelectedAttribute),
        set(current, kAXSelectedAttribute, kCFBooleanTrue)
      {
        return "ax"
      }
      row = element(current, kAXParentAttribute)
    }
    return try mouse(target, app, count: 1)
  }

  private func mouse(_ target: AXUIElement, _ app: NSRunningApplication, count: Int, right: Bool = false) throws -> String {
    try front(app)
    if let window = element(target, kAXWindowAttribute) {
      AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    }
    AXUIElementPerformAction(target, "AXScrollToVisible" as CFString)
    // 会移动的按钮：按下去之前才量位置。
    try input.click(count: count, right: right) {
      // 刚量完它就挪走了，点到的会是别的东西，再量一次。
      for _ in 0..<3 {
        guard let node = look(target), !node.frame.isNull, node.frame.width > 0 else { throw Problem("stale_ref") }
        let place = CGPoint(x: node.frame.midX, y: node.frame.midY)
        try watcher.check()
        if related(try under(place, app), target) { return place }
      }
      throw Problem("covered")
    }
    return "mouse"
  }
  /// 点到的是它自己、它里面的字，或者包着它的那一层。
  private func related(_ a: AXUIElement, _ b: AXUIElement) -> Bool {
    func inside(_ child: AXUIElement, _ parent: AXUIElement) -> Bool {
      var current: AXUIElement? = child
      for _ in 0..<8 {
        guard let now = current else { return false }
        if CFEqual(now, parent) { return true }
        current = element(now, kAXParentAttribute)
      }
      return false
    }
    return inside(a, b) || inside(b, a)
  }

  private func focus(_ target: AXUIElement, _ app: NSRunningApplication) throws {
    guard let node = look(target) else { throw Problem("stale_ref") }
    if node.secure { throw Problem("user_only_field") }
    if node.focused { return }
    if set(target, kAXFocusedAttribute, kCFBooleanTrue), until(0.4, { look(target)?.focused ?? false }) { return }
    _ = try mouse(target, app, count: 1)
    until(0.4) { look(target)?.focused ?? false }
  }

  /// 换掉整个内容。写完读一遍，对不上就改用键盘。
  private func fill(_ target: AXUIElement, _ text: String, _ app: NSRunningApplication) throws -> String {
    guard let node = look(target) else { throw Problem("stale_ref") }
    if node.secure { throw Problem("user_only_field") }
    if node.role == kAXSliderRole as String || node.role == kAXIncrementorRole as String, let value = Double(text) {
      if set(target, kAXValueAttribute, NSNumber(value: value)) { return "ax" }
      throw Problem("not_changed")
    }
    try focus(target, app)
    if settable(target, kAXValueAttribute), set(target, kAXValueAttribute, text as CFString),
      until(0.4, { look(target)?.value == String(text.prefix(4000)) })
    {
      return "ax"
    }
    try watcher.check()
    try front(app)
    input.plainKeyboard { input.press(CGKeyCode(Input.keys["a"]!), .maskCommand) }
    if text.isEmpty { input.press(CGKeyCode(Input.keys["backspace"]!)) }
    try input.type(text, check: watcher.check)
    guard until(1, { look(target)?.value == String(text.prefix(4000)) }) else { throw Problem("not_changed") }
    return "keys"
  }

  /// 在光标处插入。
  private func insert(_ text: String, _ app: NSRunningApplication) throws -> String {
    let root = tree.root(app)
    guard let focus = element(root, kAXFocusedUIElementAttribute), let node = look(focus) else {
      throw Problem("no_focus")
    }
    if node.secure { throw Problem("user_only_field") }
    if settable(focus, kAXSelectedTextAttribute), set(focus, kAXSelectedTextAttribute, text as CFString),
      until(0.4, { look(focus)?.value != node.value })
    {
      return "ax"
    }
    try front(app)
    try input.type(text, check: watcher.check)
    return "keys"
  }

  private func scroll(_ target: AXUIElement?, _ screens: Int, _ app: NSRunningApplication) throws -> String {
    var area = target ?? tree.windows(tree.root(app)).first
    // 从给的位置往外找能滚的那一层。
    var current = target
    for _ in 0..<12 {
      guard let now = current else { break }
      if attribute(now, kAXRoleAttribute) as? String == kAXScrollAreaRole as String { area = now; break }
      current = element(now, kAXParentAttribute)
    }
    guard let area, let node = look(area), !node.frame.isNull else { throw Problem("no_window") }
    if let bar = element(area, kAXVerticalScrollBarAttribute), let now = attribute(bar, kAXValueAttribute) as? Double {
      let inner = node.children.compactMap { look($0)?.frame.height }.max() ?? 0
      let step = inner > node.frame.height ? node.frame.height * 0.9 / (inner - node.frame.height) : 0.25
      let next = min(1, max(0, now + step * Double(screens)))
      if set(bar, kAXValueAttribute, NSNumber(value: next)) { return "ax" }
    }
    let place = CGPoint(x: node.frame.midX, y: node.frame.midY)
    try front(app)
    _ = try under(place, app)
    try watcher.check()
    input.wheel(place, lines: Int(node.frame.height / 20) * screens)
    return "mouse"
  }
}
