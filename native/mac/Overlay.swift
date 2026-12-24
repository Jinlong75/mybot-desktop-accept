import AppKit

/// 屏幕四周的细边框和上方那条状态。边框不挡点击；截图只截目标应用，拍不到它。
final class Overlay {
  enum Mode { case hidden, working, paused, ask }
  private var frames: [NSWindow] = []
  private var pill: NSPanel?
  private var words: [String: String] = [:]
  private var mode = Mode.hidden
  private var color = NSColor.systemBlue

  init() {
    NotificationCenter.default.addObserver(
      forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.draw() }
  }

  func say(_ words: [String: String]) {
    DispatchQueue.main.async { self.words = words }
  }
  func show(_ mode: Mode) {
    DispatchQueue.main.async {
      if self.mode == mode { return }
      self.mode = mode
      self.draw()
    }
  }

  private func draw() {
    for window in frames { window.orderOut(nil) }
    pill?.orderOut(nil)
    frames = []
    pill = nil
    if mode == .hidden { return }
    color = mode == .working ? .systemBlue : .systemOrange
    frames = NSScreen.screens.map(border)
    for window in frames { window.orderFrontRegardless() }
    guard let screen = NSScreen.screens.first else { return }
    let bar = status(on: screen)
    bar.orderFrontRegardless()
    pill = bar
  }

  private func dress(_ window: NSWindow) {
    window.isOpaque = false
    window.backgroundColor = .clear
    window.level = .statusBar
    window.isReleasedWhenClosed = false
    window.animationBehavior = .none
    window.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
  }

  private func border(_ screen: NSScreen) -> NSWindow {
    let window = NSWindow(
      contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
    dress(window)
    window.hasShadow = false
    window.ignoresMouseEvents = true
    let view = NSView(frame: NSRect(origin: .zero, size: screen.frame.size))
    view.wantsLayer = true
    view.layer?.borderWidth = 3
    view.layer?.borderColor = color.withAlphaComponent(0.85).cgColor
    window.contentView = view
    window.setFrame(screen.frame, display: false)
    return window
  }

  private func status(on screen: NSScreen) -> NSPanel {
    let key = mode == .working ? "working" : mode == .paused ? "paused" : "ask"
    let label = NSTextField(labelWithString: words[key] ?? "")
    label.font = .systemFont(ofSize: 13, weight: .medium)
    label.textColor = .labelColor
    let dot = NSView()
    dot.wantsLayer = true
    dot.layer?.backgroundColor = color.cgColor
    dot.layer?.cornerRadius = 4
    dot.translatesAutoresizingMaskIntoConstraints = false
    dot.widthAnchor.constraint(equalToConstant: 8).isActive = true
    dot.heightAnchor.constraint(equalToConstant: 8).isActive = true
    let row = NSStackView(views: [dot, label])
    row.spacing = 8
    row.edgeInsets = NSEdgeInsets(top: 8, left: 14, bottom: 8, right: 14)
    if mode == .ask {
      let go = NSButton(title: words["go"] ?? "", target: self, action: #selector(chooseGo))
      go.bezelStyle = .rounded
      go.bezelColor = .controlAccentColor
      let stop = NSButton(title: words["stop"] ?? "", target: self, action: #selector(chooseStop))
      stop.bezelStyle = .rounded
      row.addArrangedSubview(go)
      row.addArrangedSubview(stop)
      row.setCustomSpacing(14, after: label)
      row.edgeInsets.right = 10
    }
    let back = NSVisualEffectView()
    back.material = .popover
    back.state = .active
    back.wantsLayer = true
    back.layer?.cornerRadius = 12
    back.layer?.masksToBounds = true
    row.translatesAutoresizingMaskIntoConstraints = false
    back.addSubview(row)
    NSLayoutConstraint.activate([
      row.leadingAnchor.constraint(equalTo: back.leadingAnchor),
      row.trailingAnchor.constraint(equalTo: back.trailingAnchor),
      row.topAnchor.constraint(equalTo: back.topAnchor),
      row.bottomAnchor.constraint(equalTo: back.bottomAnchor),
    ])
    let size = row.fittingSize
    let panel = NSPanel(
      contentRect: NSRect(
        x: screen.visibleFrame.midX - size.width / 2, y: screen.visibleFrame.maxY - size.height - 8,
        width: size.width, height: size.height),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    dress(panel)
    panel.hidesOnDeactivate = false
    panel.hasShadow = true
    // 只有问要不要继续时才能点，平时点穿过去。
    panel.ignoresMouseEvents = mode != .ask
    panel.contentView = back
    return panel
  }

  @objc private func chooseGo() { emit(["event": "choice", "go": true]) }
  @objc private func chooseStop() { emit(["event": "choice", "go": false]) }
}
