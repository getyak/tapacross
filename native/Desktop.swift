import AppKit

// A persistent worker. The input vocabulary is closed, never passed to a shell.
enum Desktop {
  private static let apps = [
    "calculator": "com.apple.calculator", "clock": "com.apple.clock",
    "textedit": "com.apple.TextEdit", "safari": "com.apple.Safari",
    "chrome": "com.google.Chrome", "finder": "com.apple.finder",
    "store": "com.apple.AppStore",
  ]
  static func wait(seconds: Double = 3, _ done: () -> Bool) -> Bool {
    let expiry = ProcessInfo.processInfo.systemUptime + seconds
    while ProcessInfo.processInfo.systemUptime < expiry {
      if done() { return true }
      RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.008))
    }
    return done()
  }
  static func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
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
  static func position(_ element: AXUIElement) -> CGFloat? {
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
  static func navigate(_ cmd: String) -> [String: Any] {
    guard let app = NSWorkspace.shared.frontmostApplication else { return ["error": "No active app"] }
    let browser = [
      "com.google.Chrome", "com.apple.Safari", "org.mozilla.firefox", "com.microsoft.edgemac",
      "com.brave.Browser", "company.thebrowser.Browser",
    ].contains(app.bundleIdentifier ?? "")
    guard browser else { return ["error": "Bring the browser to the front"] }
    guard AXIsProcessTrusted(), CGPreflightPostEventAccess() else {
      return ["error": "Allow TapAcross in System Settings → Accessibility to control the browser"]
    }
    guard let role = focus(app) else { return ["error": "Browser focus unavailable. No action taken."] }
    guard !["AXSecureTextField", "AXTextField", "AXTextArea", "AXComboBox"].contains(role) else {
      return ["error": "Leave the text field first"]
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
    else { return ["error": "Focus changed. No action taken."] }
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
            return ["verified": true, "target": cmd == "pageDown" ? "Page down" : "Page up"]
          }
        }
      }
      return ["error": "Scroll requested. Check the browser."]
    }
    guard let before,
      wait({
        if let current = title(app) { return current != before }
        return false
      })
    else { return ["error": "Tab change requested but unconfirmed"] }
    return ["verified": true, "target": "Tab switched"]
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
  // Chrome exposes the page as AXWebArea. Its paragraphs use AXValue on
  // AXStaticText, while most links expose a title. Never read editable values.
  static func webAreas(_ window: AXUIElement) -> [AXUIElement] {
    var todo = [window]
    var seen = Set<AXUIElement>()
    var areas = [AXUIElement]()
    while let el = todo.popLast() {
      guard seen.insert(el).inserted else { continue }
      let role = attribute(el, kAXRoleAttribute) as? String
      if role == "AXWebArea" {
        areas.append(el)
      } else if role != "AXToolbar" && role != "AXTabGroup" {
        if let children = attribute(el, kAXChildrenAttribute) as? [AXUIElement] {
          todo.append(contentsOf: children)
        }
      }
    }
    return areas
  }

  static func page(_ area: AXUIElement, bundle: String, current: () -> Bool) -> [String:
    Any]
  {
    let title = attribute(area, kAXTitleAttribute) as? String ?? ""
    let url = attribute(area, kAXURLAttribute) as? URL
    var todo = [area]
    var visited = Set<AXUIElement>()
    var lines = [String]()
    var controls = [[String]]()
    while let el = todo.popLast() {
      guard visited.insert(el).inserted else { continue }
      let role = attribute(el, kAXRoleAttribute) as? String ?? ""
      if role == "AXWebArea" && !CFEqual(el, area) { continue }
      if ["AXTextField", "AXTextArea", "AXComboBox", "AXSecureTextField", "AXSearchField"].contains(
        role)
        || attribute(el, "AXEditable") as? Bool == true
        || attribute(el, "AXHidden") as? Bool == true
      {
        continue
      }
      if let children = attribute(el, kAXChildrenAttribute) as? [AXUIElement] {
        todo.append(contentsOf: children.reversed())
      }
      let text = role == "AXStaticText" ? attribute(el, kAXValueAttribute) as? String : nil
      let label =
        [
          text, attribute(el, kAXTitleAttribute) as? String,
          attribute(el, kAXDescriptionAttribute) as? String,
        ]
        .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
        .first { !$0.isEmpty } ?? ""
      guard !label.isEmpty else { continue }
      if ["AXLink", "AXButton", "AXCheckBox", "AXRadioButton"].contains(role) {
        controls.append([role, label])
      }
      if ["AXStaticText", "AXHeading", "AXLink", "AXButton"].contains(role) && label != lines.last {
        lines.append(label)
      }
    }
    guard current(), attribute(area, kAXURLAttribute) as? URL == url,
      (attribute(area, kAXTitleAttribute) as? String ?? "") == title
    else { return ["error": "The page changed. Read it again."] }
    guard !lines.isEmpty else { return ["error": "No readable text in this tab"] }
    return [
      "target": title.isEmpty ? "Current page" : title, "bundle": bundle, "source": "foreground_web",
      "text": lines.joined(separator: "\n"), "controls": controls, "verified": true,
    ]
  }

  // Retain labels and roles only within one operation. Requery before acting;
  // commands cannot retain stale references across app or window changes.
  private static func ui(_ args: [String: String]) -> [String: Any] {
    let ws = NSWorkspace.shared
    guard let app = ws.frontmostApplication, let bundle = app.bundleIdentifier, let op = args["op"]
    else { return ["error": "No foreground app found"] }
    guard AXIsProcessTrusted() else { return ["error": "Allow TapAcross in Accessibility"] }
    let root = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(root, 0.18)
    let current = { ws.frontmostApplication?.processIdentifier == app.processIdentifier }
    if op != "read" && op != "page" && args["app"] != bundle {
      return ["error": "Window changed. Read the foreground again. bundle"]
    }
    if let requested = args["app"], requested != bundle, op == "read" || op == "page" {
      return ["error": "Window changed. Read the foreground again. bundle"]
    }
    if op == "screen" { return windowOCR() }
    if op == "clickPoint" {
      guard let raw = args["arg"] else { return ["error": "Missing x,y point"] }
      let parts = raw.split(separator: ",").compactMap { Int($0.trimmingCharacters(in: .whitespaces)) }
      guard parts.count == 2, (0...1000).contains(parts[0]), (0...1000).contains(parts[1]) else {
        return ["error": "Point must be x,y in 0..1000 from the OCR result"]
      }
      guard CGPreflightPostEventAccess() else {
        return ["error": "Allow TapAcross in Accessibility to click the screen"]
      }
      guard let (_, frame) = frontWindowInfo(pid: app.processIdentifier) else {
        return ["error": "No app window to click"]
      }
      let point = CGPoint(
        x: frame.minX + CGFloat(parts[0]) / 1000 * frame.width,
        y: frame.minY + CGFloat(parts[1]) / 1000 * frame.height
      )
      let source = CGEventSource(stateID: .combinedSessionState)
      CGEvent(
        mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: point,
        mouseButton: .left
      )?.post(tap: .cghidEventTap)
      usleep(35000)
      CGEvent(
        mouseEventSource: source, mouseType: .leftMouseDown, mouseCursorPosition: point,
        mouseButton: .left
      )?.post(tap: .cghidEventTap)
      usleep(50000)
      CGEvent(
        mouseEventSource: source, mouseType: .leftMouseUp, mouseCursorPosition: point,
        mouseButton: .left
      )?.post(tap: .cghidEventTap)
      usleep(260000)
      var out: [String: Any] = [
        "target": "Clicked screen point \(parts[0]),\(parts[1])", "verified": true,
        "bundle": bundle, "action": "clickPoint",
        "note": "Click sent. Use the attached OCR to verify the result; do not repeat blindly.",
      ]
      let after = windowOCR()
      if let rows = after["ocr"] { out["ocr"] = rows; out["units"] = after["units"] }
      if let error = after["error"] { out["ocr_error"] = error }
      return out
    }
    if op == "typeText" {
      guard let text = args["arg"], !text.isEmpty else { return ["error": "Missing text to type"] }
      guard CGPreflightPostEventAccess() else {
        return ["error": "Allow TapAcross in Accessibility to type text"]
      }
      let source = CGEventSource(stateID: .combinedSessionState)
      let units = Array(text.utf16)
      guard let down = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
        let up = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false)
      else { return ["error": "Could not create a text event"] }
      units.withUnsafeBufferPointer { buffer in
        if let base = buffer.baseAddress {
          down.keyboardSetUnicodeString(stringLength: units.count, unicodeString: base)
          up.keyboardSetUnicodeString(stringLength: units.count, unicodeString: base)
        }
      }
      down.post(tap: .cghidEventTap)
      up.post(tap: .cghidEventTap)
      usleep(260000)
      var out: [String: Any] = [
        "target": "Typed text in the foreground field", "verified": true, "bundle": bundle,
        "action": "typeText",
        "note": "Text sent. Use the attached OCR to verify; do not type the same text again.",
      ]
      let after = windowOCR()
      if let rows = after["ocr"] { out["ocr"] = rows; out["units"] = after["units"] }
      if let error = after["error"] { out["ocr_error"] = error }
      return out
    }
    if op == "pressKey" {
      let keys: [String: CGKeyCode] = [
        "return": 36, "enter": 36, "escape": 53, "tab": 48, "space": 49,
        "down": 125, "up": 126, "left": 123, "right": 124, "backspace": 51,
      ]
      guard let name = args["arg"]?.lowercased(), let key = keys[name] else {
        return ["error": "Unsupported key name"]
      }
      guard CGPreflightPostEventAccess() else {
        return ["error": "Allow TapAcross in Accessibility to press keys"]
      }
      let source = CGEventSource(stateID: .combinedSessionState)
      CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: true)?
        .post(tap: .cghidEventTap)
      usleep(50000)
      CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: false)?
        .post(tap: .cghidEventTap)
      usleep(220000)
      var out: [String: Any] = [
        "target": "Pressed \(name)", "verified": true, "bundle": bundle, "action": "pressKey",
        "note": "Key sent. Use the attached OCR to verify the result.",
      ]
      let after = windowOCR()
      if let rows = after["ocr"] { out["ocr"] = rows; out["units"] = after["units"] }
      if let error = after["error"] { out["ocr_error"] = error }
      return out
    }
    guard focus(app) != "AXSecureTextField" else { return ["error": "Secure field. Enter text manually."] }
    if op == "type" {
      guard let text = args["arg"], !text.isEmpty,
        let raw = attribute(root, kAXFocusedUIElementAttribute),
        CFGetTypeID(raw) == AXUIElementGetTypeID()
      else { return ["error": "Focus a field first"] }
      let field = raw as! AXUIElement
      guard let role = attribute(field, kAXRoleAttribute) as? String,
        ["AXTextField", "AXTextArea", "AXComboBox"].contains(role),
        attribute(field, kAXSubroleAttribute) as? String != "AXSecureTextField", current()
      else { return ["error": "Focus a regular text field"] }
      let result = AXUIElementSetAttributeValue(
        field, kAXSelectedTextAttribute as CFString, text as CFString)
      guard result == .success else { return ["error": "This control does not accept text"] }
      return ["target": "Inserted at the cursor", "verified": true, "bundle": bundle]
    }
    guard let raw = attribute(root, kAXFocusedWindowAttribute),
      CFGetTypeID(raw) == AXUIElementGetTypeID()
    else { return ["error": "Cannot read this window"] }
    let window = raw as! AXUIElement
    let browser = [
      "com.google.Chrome", "com.apple.Safari", "com.microsoft.edgemac",
      "org.mozilla.firefox", "com.brave.Browser", "company.thebrowser.Browser",
    ].contains(bundle)
    if op == "page" || (op == "read" && browser) {
      var areas = webAreas(window)
      // The first AX query can trigger lazy creation of a Chromium tree.
      // Only wait on an empty tree, never reissue a click or input.
      if browser && areas.isEmpty {
        let deadline = ProcessInfo.processInfo.systemUptime + 0.45
        while areas.isEmpty && current() && ProcessInfo.processInfo.systemUptime < deadline {
          RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.03))
          areas = webAreas(window)
        }
      }
      if areas.count == 1 {
        return page(areas[0], bundle: bundle) {
          guard current(), let now = attribute(root, kAXFocusedWindowAttribute),
            CFEqual(now, window)
          else { return false }
          return webAreas(window) == areas
        }
      }
      return ["error": areas.isEmpty ? "Focus a readable browser tab" : "Multiple pages found. Focus the intended tab."]
    }
    var controls = [[String]]()
    var matches = [AXUIElement]()
    var todo = [window]
    var visited = Set<AXUIElement>()
    while let el = todo.popLast() {
      guard visited.insert(el).inserted else { continue }
      let role = attribute(el, kAXRoleAttribute) as? String ?? ""
      if role == "AXTextField"
        && attribute(el, kAXSubroleAttribute) as? String == "AXSecureTextField"
      {
        continue
      }
      if let children = attribute(el, kAXChildrenAttribute) as? [AXUIElement] {
        todo.append(contentsOf: children.reversed())
      }
      if role == "AXGroup" || role == "AXWindow" { continue }
      let label =
        (attribute(el, kAXTitleAttribute) as? String).flatMap { $0.isEmpty ? nil : $0 }
        ?? (attribute(el, kAXDescriptionAttribute) as? String ?? "")
      if label.isEmpty { continue }
      controls.append([role, label])
      if let arg = args["arg"], label.caseInsensitiveCompare(arg) == .orderedSame,
        attribute(el, kAXEnabledAttribute) as? Bool != false
      {
        var actions: CFArray?
        if AXUIElementCopyActionNames(el, &actions) == .success,
          (actions as? [String])?.contains(kAXPressAction) == true
        {
          matches.append(el)
        }
      }
    }
    guard current() else { return ["error": "Active app changed"] }
    if op == "read" {
      var out: [String: Any] = [
        "target": app.localizedName ?? bundle, "bundle": bundle, "controls": controls,
        "verified": true,
      ]
      if controls.isEmpty {
        out["controls_empty"] = true
        let ocr = windowOCR()
        if let rows = ocr["ocr"] {
          out["ocr"] = rows
          out["units"] = ocr["units"]
          out["source"] = "window_screenshot_ocr"
          out["note"] = "No AX controls. Use the OCR centres with computer.clickPoint (arg \"x,y\"); use typeText for text and pressKey for keys. Do not repeat a blind read."
        }
        if let error = ocr["error"] { out["ocr_error"] = error }
      }
      return out
    }
    guard op == "click", matches.count == 1 else { return ["error": "No unique clickable control"] }
    guard let now = attribute(root, kAXFocusedWindowAttribute), CFEqual(now, window) else {
      return ["error": "Window changed"]
    }
    let ok = AXUIElementPerformAction(matches[0], kAXPressAction as CFString)
    guard ok == .success else { return ["error": "Result unknown. Check before continuing."] }
    return ["verified": true, "target": "Pressed  " + (args["arg"] ?? ""), "bundle": bundle]
  }
  private static func run(_ cmd: String) -> [String: Any] {
    let ws = NSWorkspace.shared
    let failure = ["error": "Mac Could not verify the action. Check the active window."]
    if cmd.hasPrefix("vision ") { return recognize(String(cmd.dropFirst(7))) }
    if cmd.hasPrefix("ax "),
      let args = try? JSONDecoder().decode([String: String].self, from: Data(cmd.dropFirst(3).utf8))
    {
      if args["surface"] == "youtube" { return youtube(args) }
      return ui(args)
    }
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
          "target": "Draft saved", "verified": true, "file": url.lastPathComponent,
          "editorActive": visible,
        ]
      } catch { return ["error": "Check the local drafts folder"] }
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
      else { return ["error": "Calculator is not running"] }
      if !app.isHidden { _ = app.hide() }
      guard
        wait({ NSRunningApplication(processIdentifier: app.processIdentifier)?.isHidden == true })
      else { return ["error": "Calculator is still visible"] }
      return ["target": "Calculator hidden", "verified": true]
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
      return ["error": "App not found"]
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
