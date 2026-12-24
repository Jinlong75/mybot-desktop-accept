import AppKit
import ScreenCaptureKit

struct Shot {
  let data: Data
  let width: Int
  let height: Int
  /// 图对应屏幕上的哪一块，单位是点，原点在主屏左上角。
  let area: CGRect
  /// 截的时候这些窗口在哪。挪过就不能再按这张图点。
  let windows: [CGWindowID: CGRect]
}

/// 现在这些窗口在哪。
func places(of ids: [CGWindowID]) -> [CGWindowID: CGRect] {
  let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
  var found: [CGWindowID: CGRect] = [:]
  for item in list {
    guard let id = item[kCGWindowNumber as String] as? CGWindowID, ids.contains(id),
      let bounds = item[kCGWindowBounds as String], let frame = CGRect(dictionaryRepresentation: bounds as! CFDictionary)
    else { continue }
    found[id] = frame
  }
  return found
}

/// 截图。只截目标应用的窗口；full 是整块屏幕，去掉 hidden 里的应用。
func capture(
  only: NSRunningApplication?, hidden: Set<String>, secrets: [AXUIElement], maxWidth: Int
) throws -> Shot {
  if isLocked() { throw Problem("screen_locked") }
  guard CGPreflightScreenCaptureAccess() else { throw Problem("no_screen_access") }
  let done = DispatchSemaphore(value: 0)
  var result: Result<Shot, Error> = .failure(Problem("shot_failed"))
  let task = Task.detached {
    do {
      result = .success(try await take(only: only, hidden: hidden, secrets: secrets, maxWidth: maxWidth))
    } catch {
      result = .failure(error is Problem ? error : Problem("shot_failed"))
    }
    done.signal()
  }
  if done.wait(timeout: .now() + 10) == .timedOut {
    task.cancel()
    throw Problem("shot_failed")
  }
  return try result.get()
}

private func take(
  only: NSRunningApplication?, hidden: Set<String>, secrets: [AXUIElement], maxWidth: Int
) async throws -> Shot {
  let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
  let filter: SCContentFilter
  let area: CGRect
  let display: SCDisplay
  var windows: [CGWindowID: CGRect] = [:]
  if let only {
    let own = content.windows.filter {
      $0.owningApplication?.processID == only.processIdentifier && $0.isOnScreen && $0.frame.width > 20
        && $0.frame.height > 20 && $0.windowLayer >= 0 && $0.windowLayer < 1000
    }
    guard let main = own.max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height })
    else { throw Problem("no_window") }
    guard
      let found = content.displays.max(by: { size($0.frame.intersection(main.frame)) < size($1.frame.intersection(main.frame)) }),
      let owner = content.applications.first(where: { $0.processID == only.processIdentifier })
    else { throw Problem("no_window") }
    display = found
    // 菜单、弹窗是单独的窗口，一起框进来。
    area = own.reduce(CGRect.null) { $0.union($1.frame) }.intersection(display.frame).integral
    for window in own { windows[window.windowID] = window.frame }
    filter = SCContentFilter(display: display, including: [owner], exceptingWindows: [])
  } else {
    guard let found = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) ?? content.displays.first
    else { throw Problem("no_window") }
    display = found
    area = display.frame
    let own = ProcessInfo.processInfo.processIdentifier
    let left = content.applications.filter { hidden.contains($0.bundleIdentifier) || $0.processID == own }
    filter = SCContentFilter(display: display, excludingApplications: left, exceptingWindows: [])
  }
  if area.isNull || area.width < 1 || area.height < 1 { throw Problem("no_window") }
  let scale = min(CGFloat(filter.pointPixelScale), CGFloat(maxWidth) / area.width)
  let setup = SCStreamConfiguration()
  setup.sourceRect = area.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
  setup.width = Int(area.width * scale)
  setup.height = Int(area.height * scale)
  setup.scalesToFit = true
  setup.showsCursor = false
  let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: setup)
  let boxes = secrets.compactMap { look($0)?.frame }.filter { !$0.isNull && $0.intersects(area) }
  return try encode(image, area: area, windows: windows, boxes: boxes)
}

private func size(_ r: CGRect) -> CGFloat { r.isNull ? 0 : r.width * r.height }

/// 密码框涂黑，再压成 JPEG。
private func encode(
  _ image: CGImage, area: CGRect, windows: [CGWindowID: CGRect], boxes: [CGRect]
) throws -> Shot {
  let width = image.width
  let height = image.height
  guard
    let canvas = CGContext(
      data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
  else { throw Problem("shot_failed") }
  canvas.setFillColor(CGColor(gray: 0.5, alpha: 1))
  canvas.fill(CGRect(x: 0, y: 0, width: width, height: height))
  canvas.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
  canvas.setFillColor(CGColor(gray: 0, alpha: 1))
  let scale = CGFloat(width) / area.width
  for box in boxes {
    canvas.fill(
      CGRect(
        x: (box.minX - area.minX) * scale - 2, y: CGFloat(height) - (box.maxY - area.minY) * scale - 2,
        width: box.width * scale + 4, height: box.height * scale + 4))
  }
  guard let painted = canvas.makeImage(),
    let data = NSBitmapImageRep(cgImage: painted).representation(
      using: .jpeg, properties: [.compressionFactor: 0.75])
  else { throw Problem("shot_failed") }
  return Shot(data: data, width: width, height: height, area: area, windows: windows)
}
