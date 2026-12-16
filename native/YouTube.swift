import AppKit

// Operate the user's existing browser via public macOS accessibility APIs.
// Read only YouTube pages. No debugging port, browser extension or profile copy.
extension Desktop {
  private static var browsers: [String] {
    [
      "com.google.Chrome", "com.apple.Safari", "com.microsoft.edgemac", "com.brave.Browser",
      "org.mozilla.firefox",
    ]
  }
  private static func currentVideoPage(allowBackground: Bool = false) -> (
    AXUIElement, URL, NSRunningApplication
  )? {
    if let app = NSWorkspace.shared.frontmostApplication,
      browsers.contains(app.bundleIdentifier ?? "")
    {
      return videoPage(app)
    }
    guard allowBackground else { return nil }
    // Read-only requests may follow a single selected video while the user
    // is speaking in another app. Never enumerate tabs or switch focus.
    let pages = browsers.flatMap {
      NSRunningApplication.runningApplications(withBundleIdentifier: $0)
    }
    .compactMap(videoPage).filter { videoID($0.1) != nil }
    return pages.count == 1 ? pages.first : nil
  }
  private static func videoPage(_ app: NSRunningApplication) -> (
    AXUIElement, URL, NSRunningApplication
  )? {
    let root = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(root, 0.2)
    guard
      let ref = attribute(root, kAXFocusedWindowAttribute)
        ?? attribute(root, kAXMainWindowAttribute),
      CFGetTypeID(ref) == AXUIElementGetTypeID()
    else { return nil }
    let pages = webAreas(ref as! AXUIElement)
    guard pages.count == 1, let area = pages.first,
      let url = attribute(area, kAXURLAttribute) as? URL,
      youtubeHost(url)
    else { return nil }
    return (area, url, app)
  }
  private static func youtubeHost(_ url: URL) -> Bool {
    url.scheme == "https"
      && ["youtube.com", "www.youtube.com", "m.youtube.com"].contains(url.host ?? "")
  }
  private static func videoID(_ url: URL) -> String? {
    guard youtubeHost(url), url.path == "/watch" else { return nil }
    return URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first {
      $0.name == "v"
    }?.value
  }
  // Track content below the fixed header. A sticky search bar or a pinned
  // player can remain at the same Y while the comments actually move.
  private static func visibleAnchors(_ area: AXUIElement) -> [(AXUIElement, CGFloat)] {
    var todo = [area]
    var rows = [(AXUIElement, CGFloat)]()
    let top = position(area) ?? 0
    let height = NSScreen.main?.frame.height ?? 900
    while let el = todo.popLast() {
      if let role = attribute(el, kAXRoleAttribute) as? String,
        ["AXStaticText", "AXHeading", "AXLink"].contains(role),
        let y = position(el), y > top + 100 && y < top + height
      {
        rows.append((el, y))
      }
      if let children = attribute(el, kAXChildrenAttribute) as? [AXUIElement] {
        todo.append(contentsOf: children.reversed())
      }
    }
    return rows
  }
  static func youtube(_ args: [String: String]) -> [String: Any] {
    let op = args["op"] ?? ""
    let arg = args["arg"] ?? ""
    guard AXIsProcessTrusted() else { return ["error": "Allow TapAcross in Accessibility"] }
    if op == "open" || op == "search" {
      let ws = NSWorkspace.shared
      let front = ws.frontmostApplication?.bundleIdentifier ?? ""
      let names = browsers
      let bundle =
        names.contains(front)
        ? front
        : names.first {
          !NSRunningApplication.runningApplications(withBundleIdentifier: $0).isEmpty
        } ?? names[0]
      guard let exe = ws.urlForApplication(withBundleIdentifier: bundle) else {
        return ["error": "Browser not found"]
      }
      var dest = URLComponents(string: "https://www.youtube.com/")!
      if op == "search" {
        guard !arg.isEmpty else { return ["error": "Missing search term"] }
        dest.path = "/results"
        dest.queryItems = [URLQueryItem(name: "search_query", value: arg)]
      }
      let running = Set(
        NSRunningApplication.runningApplications(withBundleIdentifier: bundle).map {
          $0.processIdentifier
        })
      var failed = false
      let config = NSWorkspace.OpenConfiguration()
      config.createsNewApplicationInstance = false
      ws.open([dest.url!], withApplicationAt: exe, configuration: config) { _, err in
        failed = err != nil
      }
      var reuse = false
      let ok = wait(seconds: 7) {
        if failed { return true }
        guard let (_, url, app) = currentVideoPage(), app.bundleIdentifier == bundle,
          url.path == dest.path || (op == "open" && url.path.isEmpty)
        else { return false }
        reuse = running.contains(app.processIdentifier)
        return op == "open"
          || URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.contains {
            $0.name == "search_query"
              && $0.value?.replacingOccurrences(of: "+", with: " ")
                == arg.replacingOccurrences(of: "+", with: " ")
          } == true
      }
      return [
        "target": ok && !failed ? "YouTube" : "Check the browser before opening again", "verified": ok && !failed,
        "reusedBrowser": reuse, "browser": bundle,
      ]
    }
    guard
      let (area, url, app) = currentVideoPage(allowBackground: op == "current" || op == "captions")
    else { return ["error": "Cannot identify a unique active YouTube page. Return to the video without inspecting or changing other tabs."] }
    let title = attribute(area, kAXTitleAttribute) as? String ?? "YouTube"
    let same = {
      currentVideoPage().map { CFEqual($0.0, area) && $0.1 == url && $0.2 == app } ?? false
    }
    if op == "captions" || op == "current" {
      guard let id = videoID(url) else { return ["error": "No video is open"] }
      return ["target": title, "id": id, "verified": true]
    }
    if op == "comments" {
      guard let id = videoID(url) else { return ["error": "Open a video first"] }
      let anchors = visibleAnchors(area)
      guard same() else { return ["error": "Page changed. No scroll performed."] }
      let moved = navigate("pageDown")
      let scrolled =
        anchors.contains { pair in position(pair.0).map { pair.1 - $0 > 22 } ?? false }
        || moved["verified"] as? Bool == true
      guard same() else { return ["error": "Page changed"] }
      let snap = page(area, bundle: app.bundleIdentifier ?? "", current: same)
      guard let text = snap["text"] as? String else { return snap }
      return [
        "target": title, "id": id, "verified": true, "scrollConfirmed": scrolled,
        "scrollStatus": scrolled ? "Scrolled" : "Page read. Scroll unconfirmed. Do not report a successful scroll.",
        "text": text, "note": "Separate comments from the description and recommendations. Cite only visible content.",
      ]
    }
    let deadline = ProcessInfo.processInfo.systemUptime + 4
    repeat {
      var todo = [area]
      var seen = Set<AXUIElement>()
      var list = [[String: String]]()
      var ids = Set<String>()
      var selected = false
      while let item = todo.popLast() {
        if !seen.insert(item).inserted { continue }
        let role = attribute(item, kAXRoleAttribute) as? String
        if role == "AXWebArea" && !CFEqual(item, area) { continue }
        if role == "AXLink", let link = attribute(item, kAXURLAttribute) as? URL,
          let id = videoID(link)
        {
          let label =
            [kAXTitleAttribute, kAXDescriptionAttribute].compactMap {
              attribute(item, $0) as? String
            }
            .first { !$0.isEmpty } ?? ""
          if op == "watch" && id == arg && !label.isEmpty {
            selected = true
            break
          }
          if !label.isEmpty && ids.insert(id).inserted { list.append(["title": label, "id": id]) }
        } else if let children = attribute(item, kAXChildrenAttribute) as? [AXUIElement] {
          todo.append(contentsOf: children.reversed())
        }
      }
      guard same() else { return ["error": "Active tab changed"] }
      if list.isEmpty && !selected && ProcessInfo.processInfo.systemUptime < deadline {
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.1))
        guard same() else { return ["error": "Active tab changed"] }
        continue
      }
      if op == "videos" { return ["target": title, "videos": list, "verified": !list.isEmpty] }
      guard op == "watch", selected, let exe = app.bundleURL,
        arg.range(of: #"^[a-zA-Z0-9_-]{11}$"#, options: .regularExpression) != nil,
        let destination = URL(string: "https://www.youtube.com/watch?v=\(arg)")
      else { return ["error": "Video link not found. Refresh the list."] }
      // Chromium can acknowledge AXPress on a thumbnail without navigating.
      // Resolve the named link once and route it to the same running browser.
      let config = NSWorkspace.OpenConfiguration()
      config.createsNewApplicationInstance = false
      var failed = false
      NSWorkspace.shared.open([destination], withApplicationAt: exe, configuration: config) { _, error in
        failed = error != nil
      }
      let ok = wait(seconds: 7) {
        if failed { return true }
        guard let (_, next, browser) = currentVideoPage() else { return false }
        return browser.processIdentifier == app.processIdentifier && videoID(next) == arg
      } && !failed
      return [
        "target": ok ? "Selected video opened" : "Navigation unconfirmed. Check the page.",
        "id": arg, "verified": ok,
      ]
    } while true
  }
}
