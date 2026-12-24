import AppKit

/// 自己发出的鼠标键盘事件都带这个记号，不会被当成用户在动。
let ownEvent: Int64 = 0x4D79_426F_74

/// 用户一动就停手。只在操作期间监听，平时什么都不收。
final class Watcher {
  private let lock = NSLock()
  /// begin 和 end 一次只做一个，免得边框和监听留在那里。
  private let turn = NSLock()
  /// 往外说话不能卡住事件回调，不然用户的鼠标键盘会跟着卡。
  private let voice = DispatchQueue(label: "voice")
  private var active = false
  private var held = false
  private var stopped = false
  private var asked = false
  private var touched = Date.distantPast
  private var heldAt = Date.distantPast
  /// 刚点了批准或“接着做”，手还在鼠标上，这一小会儿的挪动不算。
  private var grace = Date.distantPast
  private var travelled = 0.0
  private var escape = Date.distantPast
  private var tap: CFMachPort?
  private var loop: CFRunLoop?
  private var timer: DispatchSourceTimer?

  private func locked<T>(_ body: () -> T) -> T {
    lock.lock()
    defer { lock.unlock() }
    return body()
  }

  var operating: Bool { locked { active } }

  /// 每个动作前都问一次。
  func check() throws {
    if isLocked() { throw Problem("screen_locked") }
    let state = locked { (active, held, stopped) }
    if state.2 { throw Problem("stopped") }
    if state.1 { throw Problem("user_active") }
    if !state.0 { throw Problem("not_started") }
  }

  /// MyBot 退出时：不再开始新的动作。
  func quit() {
    locked { stopped = true }
  }

  func begin() throws {
    turn.lock()
    defer { turn.unlock() }
    if locked({ active }) { return }
    locked {
      held = false
      stopped = false
      asked = false
      travelled = 0
      grace = Date().addingTimeInterval(1)
      escape = .distantPast
    }
    let ready = DispatchSemaphore(value: 0)
    var made = false
    Thread.detachNewThread { [self] in
      let kinds: [CGEventType] = [
        .mouseMoved, .leftMouseDown, .rightMouseDown, .otherMouseDown, .leftMouseDragged, .rightMouseDragged,
        .otherMouseDragged, .scrollWheel, .keyDown, .flagsChanged,
      ]
      let mask = kinds.reduce(CGEventMask(0)) { $0 | (1 << $1.rawValue) }
      // 只看不改：事件原样放行，平时怎么用还怎么用。
      let port = CGEvent.tapCreate(
        tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap, eventsOfInterest: mask,
        callback: { _, type, event, info in
          Unmanaged<Watcher>.fromOpaque(info!).takeUnretainedValue().saw(type, event)
          return Unmanaged.passUnretained(event)
        }, userInfo: Unmanaged.passUnretained(self).toOpaque())
      guard let port else {
        ready.signal()
        return
      }
      let source = CFMachPortCreateRunLoopSource(nil, port, 0)
      CFRunLoopAddSource(CFRunLoopGetCurrent(), source, .commonModes)
      CGEvent.tapEnable(tap: port, enable: true)
      locked {
        tap = port
        loop = CFRunLoopGetCurrent()
        active = true
      }
      made = true
      ready.signal()
      CFRunLoopRun()
      CFMachPortInvalidate(port)
    }
    ready.wait()
    // 看不到用户有没有动，就不操作。
    guard made else { throw Problem("no_accessibility") }
    let clock = DispatchSource.makeTimerSource(queue: .global())
    clock.schedule(deadline: .now(), repeating: 0.25)
    clock.setEventHandler { [self] in
      let away = isLocked()
      let quiet = locked { () -> Bool in
        // 锁着的时候没人可问，解锁以后再数 3 秒。
        if away { touched = Date() }
        let yes = held && !asked && !stopped && Date().timeIntervalSince(touched) >= 3
        if yes { asked = true }
        return yes
      }
      if quiet {
        overlay.show(.ask)
        voice.async { emit(["event": "quiet"]) }
      }
      if away, locked({ active && !held }) { hold("locked") }
    }
    clock.resume()
    locked { timer = clock }
    overlay.show(.working)
  }

  func end() {
    turn.lock()
    defer { turn.unlock() }
    let running = locked { () -> CFRunLoop? in
      let current = loop
      timer?.cancel()
      timer = nil
      tap = nil
      loop = nil
      active = false
      held = false
      return current
    }
    if let running { CFRunLoopStop(running) }
    overlay.show(.hidden)
  }

  /// 用户点了接着做。
  func go() {
    let on = locked { () -> Bool in
      held = false
      asked = false
      travelled = 0
      grace = Date().addingTimeInterval(1)
      return active && !stopped
    }
    if on { overlay.show(.working) }
  }

  private func hold(_ why: String, _ event: CGEvent? = nil) {
    // 从用户动手到停下来过了多久，验收时看。
    let now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
    let lag = event.map { now > $0.timestamp ? Double(now - $0.timestamp) / 1_000_000 : 0 }
    let first = locked { () -> Bool in
      touched = Date()
      if held || !active { return false }
      held = true
      heldAt = Date()
      asked = false
      return true
    }
    guard first else { return }
    let at = Date().timeIntervalSince1970 * 1000
    voice.async { emit(["event": "user", "why": why, "at": at, "lag": lag ?? 0]) }
    overlay.show(.paused)
  }

  private func saw(_ type: CGEventType, _ event: CGEvent) {
    if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
      if let tap = locked({ tap }) { CGEvent.tapEnable(tap: tap, enable: true) }
      return
    }
    if event.getIntegerValueField(.eventSourceUserData) == ownEvent { return }
    switch type {
    case .keyDown:
      if event.getIntegerValueField(.keyboardEventKeycode) == 53,
        event.getIntegerValueField(.keyboardEventAutorepeat) == 0
      {
        let again = locked { () -> Bool in
          // 停下来以后用户在做自己的事，那时的 Esc 不算。
          if held && Date().timeIntervalSince(heldAt) > 5 { return false }
          let twice = Date().timeIntervalSince(escape) < 0.6
          escape = twice ? .distantPast : Date()
          if twice { stopped = true }
          return twice
        }
        if again {
          voice.async { emit(["event": "stop"]) }
          overlay.show(.hidden)
          return
        }
      }
      hold("key", event)
    case .mouseMoved:
      let moved = hypot(
        event.getDoubleValueField(.mouseEventDeltaX), event.getDoubleValueField(.mouseEventDeltaY))
      let counts = locked { () -> Bool in
        if Date() < grace { return false }
        travelled += moved
        return travelled >= 3
      }
      if counts { hold("mouse", event) }
    case .flagsChanged:
      hold("key", event)
    default:
      hold("mouse", event)
    }
  }
}
