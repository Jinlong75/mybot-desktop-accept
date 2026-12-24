// MyBot 助手：替 MyBot 看控件、点按、截图，并盯着用户有没有动鼠标键盘。
// 它是单独的一个应用，辅助功能和屏幕录制权限给它，MyBot 本体重新打包不影响授权。
// 和 MyBot 之间每行一条 JSON，约定见 docs/plan/V2-contract.md 第 17 节。不联网，不写文件。
import AppKit

setvbuf(stdout, nil, _IOLBF, 0)
signal(SIGPIPE, SIG_IGN)

if CommandLine.arguments.contains("--check") {
  becomeOwnProcess()
  emit(permissions())
  exit(0)
}
guard launchedByMyBot() else {
  FileHandle.standardError.write(Data("only MyBot may start this helper\n".utf8))
  exit(3)
}
becomeOwnProcess()

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let overlay = Overlay()
let watcher = Watcher()
let desk = Desk()

// 停手、继续这几样不排队，正在打字时也要马上生效。
let work = DispatchQueue(label: "work", qos: .userInitiated)
// 看用户在用哪个应用，和正在做的事互不等。
let side = DispatchQueue(label: "side", qos: .userInitiated)
Thread.detachNewThread {
  while let line = readLine(strippingNewline: true) {
    guard let data = line.data(using: .utf8),
      let request = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
      let id = request["id"] as? Int, let op = request["op"] as? String
    else { continue }
    if desk.urgent.contains(op) {
      answer(id) { try desk.run(op, request) }
    } else if op == "front" {
      side.async { answer(id) { try desk.run(op, request) } }
    } else {
      work.async { answer(id) { try desk.run(op, request) } }
    }
  }
  // MyBot 退出了，助手也退出。正在打字的先停下，把输入法换回来；最多等 2 秒。
  desk.hold.stop()
  watcher.quit()
  work.async { exit(0) }
  wait(2)
  exit(0)
}
emit(["event": "ready"].merging(permissions()) { a, _ in a })
app.run()
