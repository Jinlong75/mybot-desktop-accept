// 验收时扮演用户：从另一个程序发出鼠标键盘事件，并说出是什么时候发的。
//   poke mouse | esc2 | hold <毫秒> | click <x> <y>
import CoreGraphics
import Foundation

func post(_ event: CGEvent?) {
  event?.timestamp = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
  event?.post(tap: .cghidEventTap)
}
func say(_ name: String) { print("{\"\(name)\":\(Date().timeIntervalSince1970 * 1000)}") }
let source = CGEventSource(stateID: .hidSystemState)
let asked = CommandLine.arguments.dropFirst()
let here = CGEvent(source: nil)?.location ?? .zero

switch asked.first {
case "mouse":
  say("at")
  for step in 1...10 {
    let event = CGEvent(
      mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: CGPoint(x: here.x + Double(step * 4), y: here.y),
      mouseButton: .left)
    event?.setIntegerValueField(.mouseEventDeltaX, value: 4)
    post(event)
    usleep(8000)
  }
case "click":
  let place = CGPoint(x: Double(asked.dropFirst().first ?? "") ?? 0, y: Double(asked.last ?? "") ?? 0)
  for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
    post(CGEvent(mouseEventSource: source, mouseType: kind, mouseCursorPosition: place, mouseButton: .left))
    usleep(40000)
  }
case "esc2":
  say("at")
  for _ in 0..<2 {
    post(CGEvent(keyboardEventSource: source, virtualKey: 53, keyDown: true))
    usleep(40000)
    post(CGEvent(keyboardEventSource: source, virtualKey: 53, keyDown: false))
    usleep(120000)
  }
case "hold":
  func key(_ code: CGKeyCode, _ down: Bool, _ flags: CGEventFlags) {
    let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
    event?.flags = flags
    post(event)
  }
  key(58, true, .maskAlternate)
  key(49, true, .maskAlternate)
  say("down")
  fflush(stdout)
  usleep(UInt32(asked.last ?? "")! * 1000)
  key(49, false, .maskAlternate)
  say("up")
  key(58, false, [])
default: exit(2)
}
