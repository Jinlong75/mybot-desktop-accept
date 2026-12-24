import AppKit
import ApplicationServices

/// 同一个控件每次读出来都是同一个编号。
struct ElementKey: Hashable {
  let element: AXUIElement
  static func == (a: Self, b: Self) -> Bool { CFEqual(a.element, b.element) }
  func hash(into hasher: inout Hasher) { hasher.combine(CFHash(element)) }
}

struct Node {
  var role = ""
  var subrole = ""
  var name = ""
  var value = ""
  var hint = ""
  var frame = CGRect.null
  var enabled = true
  var focused = false
  var selected = false
  var expanded: Bool?
  var children: [AXUIElement] = []
  /// 列表很长时只读看得见的，这里是总数。
  var total = 0
  var secure: Bool { subrole == kAXSecureTextFieldSubrole as String }

  var print: [String: Any] {
    var out: [String: Any] = ["role": role, "name": name]
    if !subrole.isEmpty { out["sub"] = subrole }
    if secure { out["secure"] = true } else if !value.isEmpty { out["value"] = value }
    if !hint.isEmpty { out["hint"] = hint }
    if !frame.isNull { out["frame"] = rect(frame) }
    if !enabled { out["off"] = true }
    if focused { out["focused"] = true }
    if selected { out["selected"] = true }
    if let expanded { out["expanded"] = expanded }
    if total > children.count { out["total"] = total }
    return out
  }
}

func rect(_ r: CGRect) -> [Int] {
  [r.minX, r.minY, r.width, r.height].map { Int($0.rounded()) }
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
  var value: CFTypeRef?
  return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}
func element(_ from: AXUIElement, _ name: String) -> AXUIElement? {
  guard let value = attribute(from, name), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
  return (value as! AXUIElement)
}
func elements(_ from: AXUIElement, _ name: String) -> [AXUIElement] {
  attribute(from, name) as? [AXUIElement] ?? []
}
func actions(_ element: AXUIElement) -> [String] {
  var names: CFArray?
  return AXUIElementCopyActionNames(element, &names) == .success ? names as? [String] ?? [] : []
}
func settable(_ element: AXUIElement, _ name: String) -> Bool {
  var yes: DarwinBoolean = false
  return AXUIElementIsAttributeSettable(element, name as CFString, &yes) == .success && yes.boolValue
}
@discardableResult
func set(_ element: AXUIElement, _ name: String, _ value: CFTypeRef) -> Bool {
  AXUIElementSetAttributeValue(element, name as CFString, value) == .success
}
func owner(_ element: AXUIElement) -> pid_t {
  var pid: pid_t = 0
  AXUIElementGetPid(element, &pid)
  return pid
}

private let wanted = [
  kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute,
  kAXPlaceholderValueAttribute, kAXHelpAttribute, kAXEnabledAttribute, kAXFocusedAttribute, kAXSelectedAttribute,
  kAXPositionAttribute, kAXSizeAttribute, kAXChildrenAttribute, kAXTitleUIElementAttribute, "AXExpanded",
  kAXVisibleRowsAttribute, kAXRowsAttribute,
]
private let textMax = 4000

private func text(_ value: Any?) -> String {
  switch value {
  case let string as String: return String(string.prefix(textMax))
  case let string as NSAttributedString: return String(string.string.prefix(textMax))
  case let number as NSNumber: return number.stringValue
  default: return ""
  }
}

/// 控件没了返回 nil。
func look(_ target: AXUIElement) -> Node? {
  var values: CFArray?
  guard
    AXUIElementCopyMultipleAttributeValues(target, wanted as CFArray, AXCopyMultipleAttributeOptions(), &values)
      == .success, let list = values as? [Any], list.count == wanted.count
  else { return nil }
  // 没有的项是一个装着错误码的 AXValue。
  func item(_ name: String) -> Any? {
    guard let index = wanted.firstIndex(of: name) else { return nil }
    let value = list[index] as CFTypeRef
    if CFGetTypeID(value) == AXValueGetTypeID(), AXValueGetType(value as! AXValue) == .axError { return nil }
    return CFGetTypeID(value) == CFNullGetTypeID() ? nil : value
  }
  var node = Node()
  node.role = item(kAXRoleAttribute) as? String ?? ""
  if node.role.isEmpty { return nil }
  node.subrole = item(kAXSubroleAttribute) as? String ?? ""
  let title = text(item(kAXTitleAttribute))
  let about = text(item(kAXDescriptionAttribute))
  node.name = title.isEmpty ? about : title
  node.hint = text(item(kAXPlaceholderValueAttribute))
  if node.name.isEmpty, let label = item(kAXTitleUIElementAttribute),
    CFGetTypeID(label as CFTypeRef) == AXUIElementGetTypeID()
  {
    node.name = text(attribute(label as! AXUIElement, kAXValueAttribute))
  }
  if node.name.isEmpty && node.hint.isEmpty { node.hint = text(item(kAXHelpAttribute)) }
  // 密码框的内容不读出来，一个字都不往外传。
  if !node.secure { node.value = text(item(kAXValueAttribute)) }
  node.enabled = item(kAXEnabledAttribute) as? Bool ?? true
  node.focused = item(kAXFocusedAttribute) as? Bool ?? false
  node.selected = item(kAXSelectedAttribute) as? Bool ?? false
  node.expanded = item("AXExpanded") as? Bool
  var origin = CGPoint.zero
  var size = CGSize.zero
  if let position = item(kAXPositionAttribute), let extent = item(kAXSizeAttribute),
    AXValueGetValue(position as! AXValue, .cgPoint, &origin), AXValueGetValue(extent as! AXValue, .cgSize, &size)
  {
    node.frame = CGRect(origin: origin, size: size)
  }
  node.children = item(kAXChildrenAttribute) as? [AXUIElement] ?? []
  // 几千行的表只读看得见的那些行。
  if let rows = item(kAXRowsAttribute) as? [AXUIElement], let visible = item(kAXVisibleRowsAttribute) as? [AXUIElement],
    rows.count > visible.count, !visible.isEmpty
  {
    let all = Set(rows.map(ElementKey.init))
    node.total = rows.count
    node.children = visible + node.children.filter { !all.contains(ElementKey(element: $0)) }
  }
  return node
}

/// 一个应用读出来的控件。编号一直有效，直到控件消失。
final class Tree {
  private var numbers: [ElementKey: Int] = [:]
  private var known: [Int: AXUIElement] = [:]
  private var next = 1

  init() {
    // 应用没反应时最多等 3 秒，对所有控件都算数。
    AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), 3)
  }
  private var woken = Set<pid_t>()
  /// 读到过的密码框，截图时涂黑。
  private var hidden = Set<ElementKey>()
  var secrets: [AXUIElement] {
    hidden = hidden.filter { look($0.element)?.secure ?? false }
    return hidden.map(\.element)
  }

  func number(_ element: AXUIElement) -> Int {
    let key = ElementKey(element: element)
    if let found = numbers[key] { return found }
    // 开了很久的应用会攒下很多已经消失的控件，太多时重新编号。
    if numbers.count > 20_000 { numbers = [:]; known = [:] }
    numbers[key] = next
    known[next] = element
    next += 1
    return next - 1
  }
  func find(_ number: Int) throws -> AXUIElement {
    guard let element = known[number] else { throw Problem("stale_ref") }
    return element
  }

  func root(_ app: NSRunningApplication) -> AXUIElement {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    // 用网页技术做的应用平时不给出控件，要先说一声。
    if woken.insert(app.processIdentifier).inserted,
      AXUIElementSetAttributeValue(root, "AXManualAccessibility" as CFString, kCFBooleanTrue) == .success
    {
      wait(0.6)
    }
    return root
  }

  func windows(_ root: AXUIElement) -> [AXUIElement] {
    var list = elements(root, kAXWindowsAttribute)
    if let front = element(root, kAXFocusedWindowAttribute) ?? element(root, kAXMainWindowAttribute) {
      list.removeAll { CFEqual($0, front) }
      list.insert(front, at: 0)
    }
    return list
  }

  /// 最多读 max 个、花 seconds 秒，读不完的说明一声。
  func read(_ start: AXUIElement, max: Int = 1500, seconds: Double = 6, depth: Int = 60) -> (nodes: [[String: Any]], cut: Bool) {
    let end = Date().addingTimeInterval(seconds)
    var out: [[String: Any]] = []
    var cut = false
    func visit(_ element: AXUIElement, _ level: Int) {
      if out.count >= max || Date() > end || level > depth { cut = true; return }
      guard let node = look(element) else { return }
      let menu = node.role.hasPrefix("AXMenu")
      if !menu && !node.frame.isNull && (node.frame.width < 1 || node.frame.height < 1) && node.children.isEmpty { return }
      if node.secure { hidden.insert(ElementKey(element: element)) }
      var line = node.print
      line["ref"] = number(element)
      line["depth"] = level
      out.append(line)
      for child in node.children { visit(child, level + 1) }
    }
    visit(start, 0)
    return (out, cut)
  }
}
