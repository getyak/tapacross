import AppKit

// A persistent worker. The input vocabulary is closed, never passed to a shell.
enum Desktop {
  private static let apps = [
    "calculator": "com.apple.calculator", "clock": "com.apple.clock",
    "textedit": "com.apple.TextEdit", "safari": "com.apple.Safari",
    "chrome": "com.google.Chrome", "finder": "com.apple.finder",
    "store": "com.apple.AppStore",
  ]
  private static func wait(_ done: () -> Bool) -> Bool {
    let expiry = ProcessInfo.processInfo.systemUptime + 3
    while !done() && ProcessInfo.processInfo.systemUptime < expiry {
      RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.008))
    }
    return done()
  }
  private static func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else {
      return nil
    }
    return value
  }
  // Do not read field values. Focus and window identity are enough for routing.
  private static func focus(_ app: NSRunningApplication) -> String? {
    guard AXIsProcessTrusted() else { return nil }
    let root = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(root, 0.18)
    guard let raw = attribute(root, kAXFocusedUIElementAttribute),
      CFGetTypeID(raw) == AXUIElementGetTypeID()
    else { return nil }
    let element = raw as! AXUIElement
    if (attribute(element, kAXSubroleAttribute) as? String) == "AXSecureTextField" {
      return "AXSecureTextField"
    }
    return attribute(element, kAXRoleAttribute) as? String
  }
  private static func title(_ app: NSRunningApplication) -> String? {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(root, 0.18)
    guard let raw = attribute(root, kAXFocusedWindowAttribute),
      CFGetTypeID(raw) == AXUIElementGetTypeID()
    else { return nil }
    return attribute(raw as! AXUIElement, kAXTitleAttribute) as? String
  }
  private static func position(_ element: AXUIElement) -> CGFloat? {
    guard let raw = attribute(element, kAXPositionAttribute),
      CFGetTypeID(raw) == AXValueGetTypeID()
    else { return nil }
    var point = CGPoint.zero
    return AXValueGetValue(raw as! AXValue, .cgPoint, &point) ? point.y : nil
  }
  // Keep a single AX reference for a moving page element. Never use
  // document text or the focused field's value to verify scrolling.
  private static func anchor(_ app: NSRunningApplication) -> (AXUIElement, CGFloat)? {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(root, 0.18)
    guard let raw = attribute(root, kAXFocusedUIElementAttribute),
      CFGetTypeID(raw) == AXUIElementGetTypeID()
    else { return nil }
    var item = raw as! AXUIElement
    if attribute(item, kAXRoleAttribute) as? String == "AXWebArea" {
      guard let child = (attribute(item, kAXChildrenAttribute) as? [AXUIElement])?.first else {
        return nil
      }
      item = child
    }
    guard let y = position(item) else { return nil }
    return (item, y)
  }
  private static func navigate(_ cmd: String) -> [String: Any] {
    guard let app = NSWorkspace.shared.frontmostApplication else { return ["error": "没有前台应用"] }
    let browser = [
      "com.google.Chrome", "com.apple.Safari", "org.mozilla.firefox", "com.microsoft.edgemac",
      "com.brave.Browser", "company.thebrowser.Browser",
    ].contains(app.bundleIdentifier ?? "")
    guard browser else { return ["error": "请先把浏览器切到前台"] }
    guard AXIsProcessTrusted(), CGPreflightPostEventAccess() else {
      return ["error": "请在系统设置的辅助功能中允许搭手控制浏览器"]
    }
    guard let role = focus(app) else { return ["error": "未读到浏览器焦点，未操作"] }
    guard !["AXSecureTextField", "AXTextField", "AXTextArea", "AXComboBox"].contains(role) else {
      return ["error": "请先退出输入框"]
    }
    let page = cmd.hasPrefix("page")
    let key: CGKeyCode = page ? (cmd == "pageDown" ? 121 : 116) : 48
    let mods: CGEventFlags =
      page ? [] : (cmd == "browserPrevious" ? [.maskControl, .maskShift] : [.maskControl])
    let before = title(app)
    let mark = page ? anchor(app) : nil
    guard let down = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: true),
      let up = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: false),
      NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
    else { return ["error": "前台已改变，未操作"] }
    down.flags = mods
    up.flags = mods
    down.postToPid(app.processIdentifier)
    up.postToPid(app.processIdentifier)
    if page {
      if let (item, y) = mark {
        let deadline = ProcessInfo.processInfo.systemUptime + 0.6
        while ProcessInfo.processInfo.systemUptime < deadline,
          NSWorkspace.shared.frontmostApplication?.processIdentifier == app.processIdentifier
        {
          RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.03))
          guard let current = position(item) else { break }
          if (cmd == "pageDown" ? y - current : current - y) > 20, let before, title(app) == before
          {
            return ["verified": true, "target": cmd == "pageDown" ? "浏览器向下翻页" : "浏览器向上翻页"]
          }
        }
      }
      return ["error": "已发送翻页，请核对浏览器位置"]
    }
    guard let before,
      wait({
        if let current = title(app) { return current != before }
        return false
      })
    else { return ["error": "已发送切换指令，标签页变化未确认"] }
    return ["verified": true, "target": "浏览器已切换标签页"]
  }
  private static func installed(_ name: String) -> URL? {
    let roots = ["/Applications", "/System/Applications", "/System/Applications/Utilities"]
    let matches = roots.flatMap { dir in
      (try? FileManager.default.contentsOfDirectory(
        at: URL(fileURLWithPath: dir), includingPropertiesForKeys: nil)) ?? []
    }.filter { url in
      url.pathExtension == "app"
        && url.deletingPathExtension().lastPathComponent.lowercased().replacingOccurrences(
          of: " ", with: "") == name
    }
    return matches.count == 1 ? matches.first : nil
  }
  private static func run(_ cmd: String) -> [String: Any] {
    let ws = NSWorkspace.shared
    let failure = ["error": "Mac 未能核实操作，请检查前台窗口"]
    if cmd.hasPrefix("draft ") {
      guard let text = try? JSONDecoder().decode(String.self, from: Data(cmd.dropFirst(6).utf8)),
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)
          .first,
        let editor = ws.urlForApplication(withBundleIdentifier: "com.apple.TextEdit")
      else { return failure }
      let folder = base.appendingPathComponent("Sidehand/Drafts")
      let url = folder.appendingPathComponent(UUID().uuidString + ".txt")
      do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data(text.utf8).write(to: url, options: .withoutOverwriting)
        guard try String(contentsOf: url, encoding: .utf8) == text else { return failure }
        ws.open([url], withApplicationAt: editor, configuration: NSWorkspace.OpenConfiguration())
        let visible = wait({ ws.frontmostApplication?.bundleIdentifier == "com.apple.TextEdit" })
        return [
          "target": "已保存草稿", "verified": true, "file": url.lastPathComponent,
          "editorActive": visible,
        ]
      } catch { return ["error": "无法核实草稿文件，请检查本地草稿目录"] }
    }
    if ["browserNext", "browserPrevious", "pageDown", "pageUp"].contains(cmd) {
      return navigate(cmd)
    }
    if cmd == "front" {
      guard let app = ws.frontmostApplication, let name = app.localizedName else { return failure }
      return [
        "target": name, "verified": true, "focus": focus(app) ?? "unavailable",
        "accessibility": AXIsProcessTrusted(),
      ]
    }
    if cmd == "hideCalculator" {
      guard
        let app = NSRunningApplication.runningApplications(
          withBundleIdentifier: "com.apple.calculator"
        ).first
      else { return ["error": "计算器没有运行"] }
      if !app.isHidden { _ = app.hide() }
      guard
        wait({ NSRunningApplication(processIdentifier: app.processIdentifier)?.isHidden == true })
      else { return ["error": "计算器未隐藏"] }
      return ["target": "计算器已隐藏", "verified": true]
    }
    if cmd == "downloads" {
      guard
        let directory = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask)
          .first,
        ws.open(directory),
        wait({ ws.frontmostApplication?.bundleIdentifier == "com.apple.finder" })
      else { return failure }
      return ["target": "Finder", "verified": true, "requested": "Downloads"]
    }
    let direct = cmd.hasPrefix("launch ") ? installed(String(cmd.dropFirst(7))) : nil
    guard let id = apps[cmd] ?? direct.flatMap({ Bundle(url: $0)?.bundleIdentifier }),
      let url = direct ?? ws.urlForApplication(withBundleIdentifier: id)
    else {
      return ["error": "未找到目标应用"]
    }
    if ws.frontmostApplication?.bundleIdentifier != id {
      let config = NSWorkspace.OpenConfiguration()
      config.activates = true
      var failed = false
      ws.openApplication(at: url, configuration: config) { _, error in
        if error != nil { DispatchQueue.main.async { failed = true } }
      }
      guard wait({ failed || ws.frontmostApplication?.bundleIdentifier == id }), !failed else {
        return failure
      }
    }
    guard let app = ws.frontmostApplication, app.bundleIdentifier == id else { return failure }
    return ["target": app.localizedName ?? cmd, "bundle": id, "verified": true]
  }
  static func serve() {
    let app = NSApplication.shared
    app.setActivationPolicy(.prohibited)
    DispatchQueue.global().async {
      while let cmd = readLine() {
        DispatchQueue.main.sync {
          autoreleasepool {
            let result = run(cmd)
            if var bytes = try? JSONSerialization.data(
              withJSONObject: result, options: [.sortedKeys])
            {
              bytes.append(10)
              FileHandle.standardOutput.write(bytes)
            }
          }
        }
      }
      exit(0)
    }
    app.run()
  }
}
