import AppKit
import SwiftUI

/// One outstanding frame request per visible panel. Discard late replies
/// across pause / resume and drop the last decoded image on disconnect.
final class Mirror: NSObject, NSWindowDelegate {
  private let window = NSPanel(
    contentRect: .zero, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered,
    defer: false)
  private var ink: NSHostingView<InkLayer>?
  private var bundle: String?
  func place(beside other: NSRect?) {
    guard let screen = window.screen ?? NSScreen.main else { return }
    let bounds = screen.visibleFrame
    let edge = other?.minX ?? bounds.maxX
    window.setFrameOrigin(
      NSPoint(
        x: max(bounds.minX + 8, edge - window.frame.width - 14),
        y: bounds.midY - window.frame.height / 2))
  }
  func paint(_ marks: [Ink]) {
    ink?.removeFromSuperview()
    ink = nil
    guard !marks.isEmpty else { return }
    let v = NSHostingView(rootView: InkLayer(marks: marks, animate: true))
    v.frame = picture.bounds
    picture.addSubview(v)
    ink = v
    fit()
  }
  private func fit() {
    guard let ink, let image = picture.image, image.size.width > 0, image.size.height > 0 else {
      return
    }
    let r = min(picture.bounds.width / image.size.width, picture.bounds.height / image.size.height)
    let size = NSSize(width: image.size.width * r, height: image.size.height * r)
    ink.frame = NSRect(
      x: (picture.bounds.width - size.width) / 2, y: (picture.bounds.height - size.height) / 2,
      width: size.width, height: size.height)
  }
  private let picture = NSImageView()
  private let title = NSTextField(labelWithString: "iPhone")
  private let status = NSTextField(labelWithString: "Connecting to")
  private let mac = NSTextField(labelWithString: "")
  private let placeholder = NSTextField(labelWithString: "Getting video…")
  private let dot = NSView()
  private var token = 0
  private var seq = "0"
  private var data: Data?
  private var task: URLSessionDataTask?
  private var last = Date.distantPast
  private var timer: Timer?
  private var nextCheck = Date.distantPast
  private let session = URLSession(configuration: .ephemeral)
  var isVisible: Bool { window.isVisible }
  override init() {
    super.init()
    let avail = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1200, height: 800)
    let h = min(614, floor((avail.height - 110) * 0.85))
    let w = ceil(h * 0.465)
    let root = NSVisualEffectView(frame: NSRect(x: 0, y: 0, width: w + 16, height: h + 80))
    root.material = .hudWindow
    root.state = .active
    root.wantsLayer = true
    root.appearance = NSAppearance(named: .darkAqua)
    root.layer?.cornerRadius = 24
    root.layer?.masksToBounds = true
    root.layer?.borderWidth = 0.65
    root.layer?.borderColor = NSColor.white.withAlphaComponent(0.22).cgColor
    window.contentView = root
    window.isReleasedWhenClosed = false
    window.level = .floating
    window.isMovableByWindowBackground = true
    window.hasShadow = true
    window.backgroundColor = .clear
    window.isOpaque = false
    window.hidesOnDeactivate = false
    window.isFloatingPanel = true
    window.delegate = self
    window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    window.sharingType = .none
    window.setFrame(
      NSRect(x: avail.maxX - w - 34, y: avail.midY - (h + 80) / 2, width: w + 16, height: h + 80),
      display: false)
    picture.frame = NSRect(x: 8, y: 37, width: w, height: h)
    picture.imageScaling = .scaleProportionallyUpOrDown
    picture.wantsLayer = true
    picture.layer?.backgroundColor = NSColor.black.cgColor
    picture.layer?.cornerRadius = 18
    picture.layer?.masksToBounds = true
    let close = NSButton(
      image: NSImage(systemSymbolName: "xmark", accessibilityDescription: "Close mirror")!, target: self,
      action: #selector(hide))
    close.isBordered = false
    close.frame = NSRect(x: w - 17, y: h + 46, width: 22, height: 22)
    close.toolTip = "Close mirror"
    title.frame = NSRect(x: 18, y: h + 50, width: w - 123, height: 17)
    title.font = .systemFont(ofSize: 13, weight: .semibold)
    title.lineBreakMode = .byTruncatingTail
    status.frame = NSRect(x: w - 90, y: h + 50, width: 70, height: 16)
    status.font = .systemFont(ofSize: 11, weight: .medium)
    status.textColor = .secondaryLabelColor
    dot.frame = NSRect(x: w - 102, y: h + 55, width: 6, height: 6)
    dot.wantsLayer = true
    dot.layer?.cornerRadius = 3
    placeholder.frame = NSRect(x: 8, y: h / 2 + 29, width: w, height: 18)
    placeholder.alignment = .center
    placeholder.font = .systemFont(ofSize: 13)
    placeholder.textColor = .secondaryLabelColor
    mac.frame = NSRect(x: 17, y: 10, width: w - 18, height: 17)
    mac.font = .systemFont(ofSize: 12, weight: .medium)
    mac.textColor = .secondaryLabelColor
    mac.lineBreakMode = .byTruncatingTail
    [picture, close, title, status, dot, placeholder, mac].forEach { root.addSubview($0) }
  }
  @objc func hide() {
    token += 1
    task?.cancel()
    task = nil
    timer?.invalidate()
    timer = nil
    reset("Preview closed")
    window.orderOut(nil)
  }
  private func reset(_ text: String) {
    paint([])
    bundle = nil
    picture.image = nil
    data = nil
    seq = "0"
    placeholder.stringValue = text
    placeholder.isHidden = false
    status.stringValue = "Paused"
    title.stringValue = "iPhone"
    dot.layer?.backgroundColor = NSColor.systemGray.cgColor
  }
  func show() {
    guard !isVisible else { return }
    reset("Connecting to iPhone…")
    token += 1
    last = Date()
    nextCheck = .distantPast
    window.orderFrontRegardless()
    refresh()
    fetch(token)
    timer = Timer.scheduledTimer(withTimeInterval: 0.35, repeats: true) { [weak self] _ in
      self?.refresh()
    }
  }
  private func refresh() {
    if Date().timeIntervalSince(last) > 1.1 && picture.image != nil { reset("Waiting for video…") }
    mac.stringValue =
      "Mac    ·   " + (NSWorkspace.shared.frontmostApplication?.localizedName ?? "—")
    if Date() >= nextCheck && picture.image != nil {
      nextCheck = Date(timeIntervalSinceNow: 2)
      let stamp = token
      controller.post("context") { [weak self] obj in
        guard let self, self.token == stamp, self.picture.image != nil else { return }
        if let id = obj["bundle"] as? String {
          if let old = self.bundle, old != id { self.paint([]) }
          self.bundle = id
        }
        if let name = obj["phone"] as? String { self.title.stringValue = "iPhone  · " + name }
      }
    }
  }
  private func fetch(_ stamp: Int) {
    guard stamp == token, window.isVisible else { return }
    var req = URLRequest(
      url: URL(string: controller.origin + "/api/frame")!,
      cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 1.2)
    req.httpMethod = "POST"
    req.setValue(controller.origin, forHTTPHeaderField: "Origin")
    req.setValue("local", forHTTPHeaderField: "X-VeloTap")
    req.setValue(seq, forHTTPHeaderField: "X-After-Frame")
    task = session.dataTask(with: req) { [weak self] bytes, response, _ in
      let http = response as? HTTPURLResponse
      DispatchQueue.main.async {
        guard let self, self.token == stamp else { return }
        var delay = 0.005
        if let bytes, http?.statusCode == 200,
          let index = http?.value(forHTTPHeaderField: "X-Frame")
        {
          if bytes != self.data, let img = NSImage(data: bytes) {
            self.picture.image = img
            self.fit()
            self.data = bytes
          }
          self.seq = index
          self.last = Date()
          self.placeholder.isHidden = true
          self.dot.layer?.backgroundColor = NSColor.systemGreen.cgColor
          self.status.stringValue = "USB Realtime"
        } else if http?.statusCode != 204 {
          self.reset(http?.statusCode == 423 ? "Preview paused. Check iPhone" : "Waiting for USB connection…")
          delay = 0.32
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in self?.fetch(stamp)
        }
      }
    }
    task?.resume()
  }
}
