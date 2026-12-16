import AppKit
import SwiftUI

private struct Anchor {
  let app: AXUIElement
  let window: AXUIElement
  let item: AXUIElement
  let title: String
  let phrase: String
  let rect: CGRect
  static func bounds(_ item: AXUIElement) -> CGRect? {
    var pos = CGPoint.zero
    var size = CGSize.zero
    guard let p = Desktop.attribute(item, "AXPosition"), let s = Desktop.attribute(item, "AXSize"),
      CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID(),
      AXValueGetValue(p as! AXValue, .cgPoint, &pos),
      AXValueGetValue(s as! AXValue, .cgSize, &size), size.width > 0, size.height > 0
    else { return nil }
    return CGRect(origin: pos, size: size)
  }
  static func label(_ item: AXUIElement) -> String? {
    guard let role = Desktop.attribute(item, "AXRole") as? String,
      ["AXStaticText", "AXButton", "AXHeading", "AXLink"].contains(role)
    else { return nil }
    return Desktop.attribute(item, role == "AXStaticText" ? "AXValue" : "AXTitle") as? String
  }
  static func find(_ pid: pid_t, phrase: String, visible: CGRect) -> Anchor? {
    let app = AXUIElementCreateApplication(pid)
    guard let w = Desktop.attribute(app, "AXFocusedWindow"),
      CFGetTypeID(w) == AXUIElementGetTypeID()
    else { return nil }
    let window = w as! AXUIElement
    let title = Desktop.attribute(window, "AXTitle") as? String ?? ""
    guard let frame = bounds(window) else { return nil }
    if phrase.isEmpty {
      return Anchor(app: app, window: window, item: window, title: title, phrase: "", rect: frame)
    }
    var queue = [window]
    var seen = Set<AXUIElement>()
    var found: Anchor?
    while let item = queue.popLast() {
      if !seen.insert(item).inserted { continue }
      if let t = label(item), t.localizedCaseInsensitiveContains(phrase), let box = bounds(item),
        visible.intersects(box), frame.intersects(box)
      {
        if found != nil { return nil }
        found = Anchor(
          app: app, window: window, item: item, title: title, phrase: phrase, rect: box)
        continue
      }
      if let kids = Desktop.attribute(item, "AXChildren") as? [AXUIElement] {
        queue.append(contentsOf: kids)
      }
    }
    return found
  }
  func valid() -> Bool {
    guard let current = Desktop.attribute(app, "AXFocusedWindow"), CFEqual(window, current),
      (Desktop.attribute(window, "AXTitle") as? String ?? "") == title, Self.bounds(item) == rect
    else { return false }
    return phrase.isEmpty || Self.label(item)?.localizedCaseInsensitiveContains(phrase) == true
  }
}

@MainActor final class Margin {
  var open: ((Page) -> Void)?
  private var revision = 0
  private var windows = [NSPanel]()
  private var timer: Timer?
  private var monitor: Any?
  func hide() {
    revision += 1
    timer?.invalidate()
    timer = nil
    if let monitor {
      NSEvent.removeMonitor(monitor)
      self.monitor = nil
    }
    windows.forEach { $0.orderOut(nil) }
    windows = []
  }
  private func window<V: View>(_ view: V, _ frame: CGRect, pass: Bool) {
    let p = NSPanel(
      contentRect: frame, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered,
      defer: false)
    p.backgroundColor = .clear
    p.isOpaque = false
    p.hasShadow = !pass
    p.ignoresMouseEvents = pass
    p.sharingType = .none
    p.level = .floating
    p.hidesOnDeactivate = false
    p.collectionBehavior = [.fullScreenAuxiliary, .transient]
    let host = NSHostingView(rootView: view)
    host.sizingOptions = []
    p.contentView = host
    p.setFrame(frame, display: false)
    p.orderFrontRegardless()
    windows.append(p)
  }
  private func track(pid: pid_t, anchor: Anchor?, keep: Bool) {
    let until = Date(timeIntervalSinceNow: 8)
    monitor = NSEvent.addGlobalMonitorForEvents(matching: [.scrollWheel, .leftMouseDown, .keyDown])
    { [weak self] _ in self?.hide() }
    timer = Timer.scheduledTimer(withTimeInterval: 0.45, repeats: true) { [weak self] _ in
      Task { @MainActor in
        if NSWorkspace.shared.frontmostApplication?.processIdentifier != pid
          || (!keep && Date() > until) || anchor?.valid() == false
        {
          self?.hide()
        }
      }
    }
  }
  func paint(_ marks: [Ink]) {
    hide()
    guard !marks.isEmpty, let screen = NSScreen.main,
      let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier
    else { return }
    window(InkLayer(marks: marks, animate: true), screen.frame, pass: true)
    track(pid: pid, anchor: nil, keep: marks.contains { $0.keep == true })
  }
  func annotate(_ phrase: String, page: Page, fallback: @escaping () -> Void) {
    hide()
    guard let screen = NSScreen.main, let top = NSScreen.screens.first?.frame.maxY,
      let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier
    else {
      fallback()
      return
    }
    let stamp = revision
    let visible = screen.visibleFrame
    let viewport = CGRect(
      x: visible.minX, y: top - visible.maxY, width: visible.width, height: visible.height)
    Task {
      let match = await Task.detached { Anchor.find(pid, phrase: phrase, visible: viewport) }.value
      guard stamp == revision else { return }
      guard let match, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
        match.valid()
      else {
        fallback()
        return
      }
      let r = match.rect
      let focus = CGRect(x: r.minX, y: top - r.maxY, width: r.width, height: r.height).intersection(
        visible
      ).insetBy(dx: -4, dy: -3)
      let w: CGFloat = 268
      let h: CGFloat = 132
      let y = max(visible.minY + 8, min(focus.midY - h / 2, visible.maxY - h - 8))
      let x = max(visible.minX + 8, min(focus.midX - w / 2, visible.maxX - w - 8))
      let options = [
        CGPoint(x: focus.maxX + 14, y: y), CGPoint(x: focus.minX - w - 14, y: y),
        CGPoint(x: x, y: focus.minY - h - 14), CGPoint(x: x, y: focus.maxY + 14),
      ]
      guard
        let rect = options.map({ CGRect(origin: $0, size: CGSize(width: w, height: h)) }).first(
          where: {
            visible.contains($0)
              && (!controller.desk.panel.isVisible || !controller.desk.panel.frame.intersects($0))
          })
      else {
        fallback()
        return
      }
      window(
        RoundedRectangle(cornerRadius: 6).fill(.yellow.opacity(0.18)).overlay(
          RoundedRectangle(cornerRadius: 6).strokeBorder(.orange, lineWidth: 1.4)), focus,
        pass: true)
      let note = VStack(alignment: .leading, spacing: 8) {
        HStack {
          Label(page.source, systemImage: "bookmark.fill").font(.caption).lineLimit(1)
          Spacer()
          Button {
            self.hide()
          } label: {
            Image(systemName: "xmark")
          }.accessibilityLabel("Hide note")
        }
        Text(page.body).font(.system(size: 14, weight: .medium)).lineSpacing(3).lineLimit(3)
        Spacer(minLength: 0)
        Button("Expand and edit →") {
          self.hide()
          self.open?(page)
        }.font(.caption.bold())
      }.buttonStyle(.plain).padding(14).foregroundStyle(Color(red: 0.25, green: 0.2, blue: 0.05))
        .background(Color(red: 1, green: 0.96, blue: 0.77), in: RoundedRectangle(cornerRadius: 14))
      window(note, rect, pass: false)
      track(pid: pid, anchor: match, keep: true)
    }
  }
}
