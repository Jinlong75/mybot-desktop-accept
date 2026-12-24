// 验收“操作电脑”用的小程序：表单、长列表、会移动的按钮、确认框、画布。
// 每次变化把结果写到 TESTBENCH_STATE 指的文件，验收脚本拿它核对，不靠界面上显示什么。
// 编号是 com.mybot.testbench.private 时只有一块洋红色的窗口，盖在别人上面，用来查截图里有没有它。
import AppKit

let magenta = NSColor(srgbRed: 1, green: 0, blue: 1, alpha: 1)
var state: [String: Any] = [:]
func save() {
  guard let path = ProcessInfo.processInfo.environment["TESTBENCH_STATE"],
    let data = try? JSONSerialization.data(withJSONObject: state, options: [.sortedKeys])
  else { return }
  try? data.write(to: URL(fileURLWithPath: path), options: .atomic)
}

/// 画出来的圆，辅助功能里看不到。
final class Canvas: NSView {
  private var spot = CGPoint(x: 60, y: 60)
  private var hits = 0
  override var isFlipped: Bool { true }
  override func isAccessibilityElement() -> Bool { false }
  override func draw(_: NSRect) {
    NSColor.white.setFill()
    bounds.fill()
    NSColor.systemGreen.setFill()
    NSBezierPath(ovalIn: NSRect(x: spot.x - 18, y: spot.y - 18, width: 36, height: 36)).fill()
  }
  override func mouseDown(with event: NSEvent) {
    let at = convert(event.locationInWindow, from: nil)
    if hypot(at.x - spot.x, at.y - spot.y) <= 18 { hits += 1 }
    state["canvasHits"] = hits
    move()
  }
  func reset() {
    hits = 0
    state["canvasHits"] = 0
    move()
  }
  private func move() {
    spot = CGPoint(x: .random(in: 30...(bounds.width - 30)), y: .random(in: 30...(bounds.height - 30)))
    needsDisplay = true
    // 圆心在屏幕上的位置，原点在主屏左上角。
    if let window, let screen = NSScreen.screens.first {
      let on = window.convertPoint(toScreen: convert(spot, to: nil))
      state["canvasSpot"] = [Double(on.x), Double(screen.frame.height - on.y)]
    }
    save()
  }
}

final class Bench: NSObject, NSApplicationDelegate, NSTableViewDataSource, NSTableViewDelegate {
  private let window = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 760, height: 560), styleMask: [.titled, .closable, .miniaturizable],
    backing: .buffered, defer: false)
  private let name = NSTextField()
  private let phone = NSTextField()
  private let secret = NSSecureTextField()
  private let note = NSTextView()
  private let city = NSPopUpButton()
  private let agree = NSButton(checkboxWithTitle: "同意条款", target: nil, action: nil)
  private let result = NSTextField(labelWithString: "还没提交")
  private let table = NSTableView()
  private let chosen = NSTextField(labelWithString: "没有选中")
  private let runner = NSButton(title: "追上我", target: nil, action: nil)
  private let canvas = Canvas()
  private var rows: [String] = []
  private var caught = 0

  func applicationDidFinishLaunching(_: Notification) {
    if Bundle.main.bundleIdentifier?.hasSuffix(".private") == true { return cover() }
    let menu = NSMenu()
    let first = NSMenuItem()
    first.submenu = NSMenu()
    first.submenu?.addItem(withTitle: "退出", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    let more = NSMenuItem()
    more.submenu = NSMenu(title: "工具")
    more.submenu?.addItem(withTitle: "重置", action: #selector(reset), keyEquivalent: "r").target = self
    menu.addItem(first)
    menu.addItem(more)
    NSApp.mainMenu = menu

    window.title = "测试台"
    let box = NSView(frame: window.contentLayoutRect)
    window.contentView = box
    func place(_ view: NSView, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) {
      view.frame = NSRect(x: x, y: 560 - y - h, width: w, height: h)
      box.addSubview(view)
    }
    func field(_ view: NSView, _ title: String, _ y: CGFloat) {
      let label = NSTextField(labelWithString: title)
      place(label, 20, y + 3, 60, 18)
      place(view, 84, y, 240, 24)
      view.setAccessibilityLabel(title)
    }
    field(name, "姓名", 20)
    field(phone, "电话", 52)
    field(secret, "密码", 84)
    city.addItems(withTitles: ["北京", "上海", "广州", "清迈"])
    field(city, "城市", 116)
    place(agree, 84, 148, 160, 20)
    let submit = NSButton(title: "提交", target: self, action: #selector(submit(_:)))
    submit.bezelStyle = .rounded
    place(submit, 80, 176, 90, 30)
    place(result, 176, 182, 190, 18)
    note.setAccessibilityLabel("备注")
    note.isRichText = false
    let paper = NSScrollView()
    paper.documentView = note
    paper.borderType = .bezelBorder
    note.frame = NSRect(x: 0, y: 0, width: 300, height: 120)
    place(paper, 20, 220, 304, 120)

    let column = NSTableColumn(identifier: .init("name"))
    column.width = 330
    table.addTableColumn(column)
    table.headerView = nil
    table.dataSource = self
    table.delegate = self
    table.setAccessibilityLabel("订单")
    let list = NSScrollView()
    list.documentView = table
    list.hasVerticalScroller = true
    list.borderType = .bezelBorder
    place(list, 380, 20, 360, 260)
    place(chosen, 380, 286, 360, 18)
    let remove = NSButton(title: "删除所选", target: self, action: #selector(removeRow))
    remove.bezelStyle = .rounded
    place(remove, 376, 308, 110, 30)

    runner.bezelStyle = .rounded
    runner.target = self
    runner.action = #selector(catchIt)
    place(runner, 20, 380, 90, 30)
    place(canvas, 380, 360, 360, 180)
    Timer.scheduledTimer(withTimeInterval: 0.7, repeats: true) { [self] _ in
      runner.setFrameOrigin(NSPoint(x: .random(in: 20...230), y: .random(in: 24...150)))
    }
    window.center()
    window.makeKeyAndOrderFront(nil)
    reset()
  }

  /// 不许看的那个应用：整块洋红色，盖住测试台的一角。
  private func cover() {
    let panel = NSWindow(
      contentRect: NSRect(x: 0, y: 0, width: 320, height: 240), styleMask: [.titled], backing: .buffered,
      defer: false)
    panel.title = "私密内容"
    panel.backgroundColor = magenta
    panel.level = .floating
    panel.center()
    panel.orderFrontRegardless()
    state["covering"] = true
    save()
  }

  @objc private func reset() {
    for view in [name, phone, secret] { view.stringValue = "" }
    note.string = ""
    city.selectItem(at: 0)
    agree.state = .off
    result.stringValue = "还没提交"
    rows = (1...300).map { "订单 \(1000 + $0)" }
    table.reloadData()
    table.deselectAll(nil)
    table.scrollRowToVisible(0)
    chosen.stringValue = "没有选中"
    caught = 0
    state = ["caught": 0, "rows": rows.count, "submits": 0, "secretLength": 0]
    canvas.reset()
  }

  private func ask(_ title: String, _ text: String, _ then: @escaping () -> Void) {
    let alert = NSAlert()
    alert.messageText = title
    alert.informativeText = text
    alert.addButton(withTitle: "确定")
    alert.addButton(withTitle: "取消")
    alert.beginSheetModal(for: window) { if $0 == .alertFirstButtonReturn { then() } }
  }

  @objc private func submit(_: Any?) {
    ask("确定要提交吗？", "提交后会登记到测试台。") { [self] in
      state["submits"] = (state["submits"] as? Int ?? 0) + 1
      state["form"] = [
        "name": name.stringValue, "phone": phone.stringValue, "city": city.titleOfSelectedItem ?? "",
        "agree": agree.state == .on, "note": note.string,
      ]
      state["secretLength"] = secret.stringValue.count
      result.stringValue = "已提交：\(name.stringValue)"
      save()
    }
  }
  @objc private func removeRow() {
    let row = table.selectedRow
    guard row >= 0 else { return }
    let name = rows[row]
    ask("要删除“\(name)”吗？", "删除后不能恢复。") { [self] in
      rows.remove(at: row)
      table.reloadData()
      state["rows"] = rows.count
      state["removed"] = name
      save()
    }
  }
  @objc private func catchIt() {
    caught += 1
    state["caught"] = caught
    save()
  }

  func numberOfRows(in _: NSTableView) -> Int { rows.count }
  func tableView(_: NSTableView, viewFor _: NSTableColumn?, row: Int) -> NSView? {
    let cell = NSTableCellView()
    let text = NSTextField(labelWithString: rows[row])
    text.frame = NSRect(x: 4, y: 0, width: 300, height: 18)
    cell.addSubview(text)
    cell.textField = text
    return cell
  }
  func tableViewSelectionDidChange(_: Notification) {
    let row = table.selectedRow
    chosen.stringValue = row < 0 ? "没有选中" : "选中了 \(rows[row])"
    state["selected"] = row < 0 ? NSNull() : rows[row] as Any
    save()
  }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let bench = Bench()
app.delegate = bench
app.run()
