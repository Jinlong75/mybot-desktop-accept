import AppKit
import Carbon.HIToolbox

/// 发鼠标键盘事件。都带记号，用户的手一动就能分清是谁。
final class Input {
  private let source: CGEventSource? = {
    let source = CGEventSource(stateID: .privateState)
    source?.userData = ownEvent
    // 默认发完事件会有 0.25 秒收不到用户的真实鼠标，那就停不快了。
    source?.localEventsSuppressionInterval = 0
    return source
  }()

  private func post(_ event: CGEvent?) {
    event?.setIntegerValueField(.eventSourceUserData, value: ownEvent)
    event?.post(tap: .cghidEventTap)
  }

  /// aim 说现在该点哪里，不能点就抛错。鼠标挪过去以后再问一次，目标这一下挪走了就跟过去，不会点在空地方。
  func click(count: Int = 1, right: Bool = false, aim: () throws -> CGPoint) throws {
    let back = CGEvent(source: nil)?.location
    let button: CGMouseButton = right ? .right : .left
    func move(_ place: CGPoint) {
      post(CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: place, mouseButton: button))
    }
    // 鼠标放回原处。
    defer { if let back { move(back) } }
    var point = try aim()
    var steady = false
    for _ in 0..<8 where !steady {
      move(point)
      wait(0.03)
      let now = try aim()
      steady = abs(now.x - point.x) < 2 && abs(now.y - point.y) < 2
      point = now
    }
    if !steady { throw Problem("changed") }
    for time in 1...max(1, count) {
      for type in right ? [CGEventType.rightMouseDown, .rightMouseUp] : [.leftMouseDown, .leftMouseUp] {
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: button)
        event?.setIntegerValueField(.mouseEventClickState, value: Int64(time))
        post(event)
        wait(0.02)
      }
    }
    wait(0.05)
  }

  func wheel(_ point: CGPoint, lines: Int) {
    let back = CGEvent(source: nil)?.location
    post(CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left))
    wait(0.03)
    var left = lines
    while left != 0 {
      let part = max(-5, min(5, left))
      post(
        CGEvent(
          scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: Int32(-part), wheel2: 0, wheel3: 0))
      left -= part
      wait(0.02)
    }
    if let back {
      post(CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: back, mouseButton: .left))
    }
  }

  func press(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    for down in [true, false] {
      let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
      event?.flags = flags
      post(event)
      wait(0.02)
    }
  }

  /// 一小段一小段地打，每段前 check 一次，用户一动就停在那里。
  func type(_ text: String, check: () throws -> Void) throws {
    try plainKeyboard {
      for line in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
        if line.offset > 0 {
          try check()
          press(CGKeyCode(kVK_Return))
        }
        var rest = Substring(line.element)
        while !rest.isEmpty {
          try check()
          let part = Array(rest.prefix(12).utf16)
          rest = rest.dropFirst(12)
          for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
            event?.flags = []
            event?.keyboardSetUnicodeString(stringLength: part.count, unicodeString: part)
            post(event)
          }
          wait(0.02)
        }
      }
    }
  }

  /// 拼音输入法开着时会把字母吃掉，先切到英文键盘，打完换回来。
  func plainKeyboard(_ body: () throws -> Void) rethrows {
    let before = DispatchQueue.main.sync { () -> TISInputSource? in
      let now = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
      let plain = TISCopyCurrentASCIICapableKeyboardLayoutInputSource().takeRetainedValue()
      if CFEqual(now, plain) { return nil }
      TISSelectInputSource(plain)
      return now
    }
    if before != nil { wait(0.1) }
    defer {
      if let before {
        wait(0.1)
        _ = DispatchQueue.main.sync { TISSelectInputSource(before) }
      }
    }
    try body()
  }

  static let keys: [String: Int] = [
    "enter": kVK_Return, "return": kVK_Return, "tab": kVK_Tab, "space": kVK_Space, "escape": kVK_Escape,
    "backspace": kVK_Delete, "delete": kVK_ForwardDelete, "up": kVK_UpArrow, "down": kVK_DownArrow,
    "left": kVK_LeftArrow, "right": kVK_RightArrow, "home": kVK_Home, "end": kVK_End, "pageup": kVK_PageUp,
    "pagedown": kVK_PageDown, "f1": kVK_F1, "f2": kVK_F2, "f3": kVK_F3, "f4": kVK_F4, "f5": kVK_F5, "f6": kVK_F6,
    "f7": kVK_F7, "f8": kVK_F8, "f9": kVK_F9, "f10": kVK_F10, "f11": kVK_F11, "f12": kVK_F12,
    "a": kVK_ANSI_A, "b": kVK_ANSI_B, "c": kVK_ANSI_C, "d": kVK_ANSI_D, "e": kVK_ANSI_E, "f": kVK_ANSI_F,
    "g": kVK_ANSI_G, "h": kVK_ANSI_H, "i": kVK_ANSI_I, "j": kVK_ANSI_J, "k": kVK_ANSI_K, "l": kVK_ANSI_L,
    "m": kVK_ANSI_M, "n": kVK_ANSI_N, "o": kVK_ANSI_O, "p": kVK_ANSI_P, "q": kVK_ANSI_Q, "r": kVK_ANSI_R,
    "s": kVK_ANSI_S, "t": kVK_ANSI_T, "u": kVK_ANSI_U, "v": kVK_ANSI_V, "w": kVK_ANSI_W, "x": kVK_ANSI_X,
    "y": kVK_ANSI_Y, "z": kVK_ANSI_Z, "0": kVK_ANSI_0, "1": kVK_ANSI_1, "2": kVK_ANSI_2, "3": kVK_ANSI_3,
    "4": kVK_ANSI_4, "5": kVK_ANSI_5, "6": kVK_ANSI_6, "7": kVK_ANSI_7, "8": kVK_ANSI_8, "9": kVK_ANSI_9,
    ",": kVK_ANSI_Comma, ".": kVK_ANSI_Period, "/": kVK_ANSI_Slash, "-": kVK_ANSI_Minus, "=": kVK_ANSI_Equal,
    "[": kVK_ANSI_LeftBracket, "]": kVK_ANSI_RightBracket, ";": kVK_ANSI_Semicolon, "'": kVK_ANSI_Quote,
  ]

  /// “cmd+shift+n” 这样的写法。
  static func parse(_ combo: String) throws -> (CGKeyCode, CGEventFlags) {
    var parts = combo.lowercased().split(separator: "+").map(String.init)
    guard let last = parts.popLast(), let code = keys[last] else { throw Problem("bad_key") }
    var flags: CGEventFlags = []
    for part in parts {
      switch part {
      case "cmd": flags.insert(.maskCommand)
      case "shift": flags.insert(.maskShift)
      case "alt": flags.insert(.maskAlternate)
      case "ctrl": flags.insert(.maskControl)
      default: throw Problem("bad_key")
      }
    }
    return (CGKeyCode(code), flags)
  }
}
