import AppKit
import ApplicationServices

// A small first-run guide. The app icon is an NSDraggingSource: dropping it
// into the System Settings permission list grants the permission without
// pressing the list's plus button. Polling closes the guide when macOS has
// accepted the grant.
@MainActor final class PermissionGuide: NSObject, NSWindowDelegate {
  enum Kind {
    case accessibility, screenRecording

    var name: String { self == .accessibility ? "Accessibility" : "Screen Recording" }
    var localizedName: String { self == .accessibility ? "辅助功能" : "屏幕录制" }
    var settingsURL: String {
      self == .accessibility
        ? "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        : "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
    }
    var granted: Bool {
      self == .accessibility ? AXIsProcessTrusted() : CGPreflightScreenCaptureAccess()
    }
  }

  static let shared = PermissionGuide()
  private var panel: NSPanel?
  private var timer: Timer?
  private var current: Kind?
  private var openedSettings = false
  private var setupPanel: NSPanel?
  private var setupTimer: Timer?
  private var setupStatus: [NSTextField] = []
  private var setupActions: [NSButton] = []

  func presentMissing() {
    guard panel == nil else { return }
    if Kind.accessibility.granted && Kind.screenRecording.granted { closeSetup() }
    else { showSetup() }
  }

  // The hub is the first-class settings surface. Each permission is its own
  // card with its own status and "configure" action; the floating drag guide
  // is only opened for one specific permission from its card.
  func showSetup() {
    if let panel = setupPanel {
      refreshSetup()
      panel.orderFrontRegardless()
      NSApp.activate(ignoringOtherApps: true)
      return
    }
    let width: CGFloat = 700
    let height: CGFloat = 440
    let panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: width, height: height),
      styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
    panel.title = "TapAcross Setup"
    panel.isReleasedWhenClosed = false
    panel.hidesOnDeactivate = false
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    panel.center()
    let root = NSVisualEffectView(frame: NSRect(x: 0, y: 0, width: width, height: height))
    root.material = .windowBackground
    root.blendingMode = .behindWindow
    root.state = .active
    panel.contentView = root

    let title = NSTextField(labelWithString: "TapAcross Setup")
    title.font = .systemFont(ofSize: 24, weight: .bold)
    title.frame = NSRect(x: 28, y: height - 58, width: width - 56, height: 32)
    root.addSubview(title)
    let intro = NSTextField(
      wrappingLabelWithString: "逐项完成两个 macOS 权限：点“去配置…”，按提示把 TapAcross 拖入系统设置，并打开开关。")
    intro.font = .systemFont(ofSize: 13)
    intro.textColor = .secondaryLabelColor
    intro.frame = NSRect(x: 28, y: height - 86, width: width - 56, height: 22)
    root.addSubview(intro)

    func addCard(_ kind: Kind, _ top: CGFloat, _ index: Int) {
      let card = NSView(frame: NSRect(x: 24, y: top, width: width - 48, height: 125))
      card.wantsLayer = true
      card.layer?.backgroundColor = NSColor.controlBackgroundColor.cgColor
      card.layer?.cornerRadius = 12
      card.layer?.borderWidth = 1
      card.layer?.borderColor = NSColor.separatorColor.cgColor
      root.addSubview(card)
      let heading = NSTextField(labelWithString: "\(index + 1). \(kind.localizedName)")
      heading.font = .systemFont(ofSize: 16, weight: .semibold)
      heading.frame = NSRect(x: 18, y: 80, width: 280, height: 24)
      card.addSubview(heading)
      let status = NSTextField(labelWithString: "")
      status.font = .systemFont(ofSize: 13, weight: .medium)
      status.frame = NSRect(x: 290, y: 82, width: 180, height: 20)
      card.addSubview(status)
      let description = NSTextField(labelWithString: index == 0
        ? "读取窗口控件树，并允许点击、输入和按键。Mac 自动化必需。"
        : "读取窗口截图并做 OCR。微信等没有辅助功能树的 app 需要它。")
      description.font = .systemFont(ofSize: 12)
      description.textColor = .secondaryLabelColor
      description.frame = NSRect(x: 18, y: 44, width: card.bounds.width - 36, height: 20)
      card.addSubview(description)
      let action = NSButton(title: "去配置…", target: self, action: #selector(configurePermission(_:)))
      action.bezelStyle = .rounded
      action.tag = index
      action.frame = NSRect(x: card.bounds.width - 130, y: 12, width: 112, height: 30)
      action.autoresizingMask = [.minXMargin]
      card.addSubview(action)
      setupStatus.append(status)
      setupActions.append(action)
    }
    addCard(.accessibility, height - 225, 0)
    addCard(.screenRecording, height - 370, 1)

    let footer = NSTextField(labelWithString: "两项都显示“已授权”后就可以正常使用 TapAcross。")
    footer.font = .systemFont(ofSize: 12)
    footer.textColor = .secondaryLabelColor
    footer.frame = NSRect(x: 28, y: 20, width: width - 56, height: 18)
    root.addSubview(footer)

    setupPanel = panel
    refreshSetup()
    panel.orderFrontRegardless()
    NSApp.activate(ignoringOtherApps: true)
    let timer = Timer(
      timeInterval: 0.8, target: self, selector: #selector(pollSetup), userInfo: nil, repeats: true)
    setupTimer = timer
    RunLoop.main.add(timer, forMode: .common)
  }

  @objc private func configurePermission(_ sender: NSButton) {
    show(sender.tag == 0 ? .accessibility : .screenRecording)
  }

  private func refreshSetup() {
    for (index, label) in setupStatus.enumerated() {
      let granted = (index == 0 ? Kind.accessibility : Kind.screenRecording).granted
      label.stringValue = granted ? "● 已授权" : "○ 未授权"
      label.textColor = granted ? .systemGreen : .systemOrange
      let action = setupActions[index]
      action.title = granted ? "已授权" : "去配置…"
      action.isEnabled = !granted
    }
  }

  @objc private func pollSetup() {
    guard setupPanel != nil else { return }
    refreshSetup()
  }

  private func closeSetup() {
    setupTimer?.invalidate()
    setupTimer = nil
    setupPanel?.orderOut(nil)
    setupPanel = nil
    setupStatus = []
    setupActions = []
  }

  func show(_ kind: Kind) {
    guard !kind.granted else { showSetup(); return }
    setupPanel?.orderOut(nil)
    close()
    current = kind
    openedSettings = false
    let width: CGFloat = 620
    let height: CGFloat = 166
    let panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: width, height: height),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.title = "TapAcross Setup"
    panel.isFloatingPanel = true
    panel.level = .floating
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.hasShadow = true
    panel.isReleasedWhenClosed = false
    panel.hidesOnDeactivate = false
    panel.isMovableByWindowBackground = false
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    panel.delegate = self

    let root = NSView(frame: NSRect(x: 0, y: 0, width: width, height: height))
    let surface = GuideDragSurface(frame: root.bounds, url: Bundle.main.bundleURL)
    surface.material = .popover
    surface.blendingMode = .behindWindow
    surface.state = .active
    surface.wantsLayer = true
    surface.layer?.cornerRadius = 16
    surface.layer?.masksToBounds = true
    surface.autoresizingMask = [.width, .height]
    root.addSubview(surface)

    let headline = NSTextField(wrappingLabelWithString:
      "将 TapAcross 拖入系统设置的列表中，以允许“\(kind.localizedName)”。")
    headline.font = .systemFont(ofSize: 15, weight: .semibold)
    headline.frame = NSRect(x: 20, y: 110, width: width - 110, height: 30)
    headline.autoresizingMask = [.width]
    surface.addSubview(headline)

    let arrow = NSImageView()
    arrow.image = NSImage(
      systemSymbolName: "arrow.up.circle.fill", accessibilityDescription: "向系统设置列表拖拽")!
    arrow.contentTintColor = .systemBlue
    arrow.frame = NSRect(x: width - 70, y: 100, width: 44, height: 44)
    arrow.autoresizingMask = [.minXMargin]
    surface.addSubview(arrow)

    let detail = NSTextField(wrappingLabelWithString:
      "拖进列表后，把对应的开关打开为蓝色。授权成功后本提示会自动关闭。")
    detail.font = .systemFont(ofSize: 12)
    detail.textColor = .secondaryLabelColor
    detail.frame = NSRect(x: 20, y: 86, width: width - 40, height: 20)
    detail.autoresizingMask = [.width]
    surface.addSubview(detail)

    let drag = GuideAppView(url: Bundle.main.bundleURL)
    drag.frame = NSRect(x: 20, y: 24, width: 245, height: 48)
    drag.toolTip = "拖到系统设置的权限列表中"
    surface.addSubview(drag)

    let settings = NSButton(title: "打开系统设置", target: self, action: #selector(reopenSettings))
    settings.bezelStyle = .rounded
    settings.frame = NSRect(x: width - 270, y: 30, width: 140, height: 32)
    settings.autoresizingMask = [.minXMargin]
    surface.addSubview(settings)

    let close = NSButton(title: "稍后", target: self, action: #selector(dismiss))
    close.bezelStyle = .rounded
    close.frame = NSRect(x: width - 120, y: 30, width: 100, height: 32)
    close.autoresizingMask = [.minXMargin]
    surface.addSubview(close)

    surface.onDragEnd = { [weak self] _ in
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { [weak self] in
        guard let self, let current = self.current, !current.granted else { return }
        detail.stringValue = "已收到拖拽。请点击列表里 Sidehand.app 右侧的开关，把它打开为蓝色。"
        detail.textColor = .labelColor
      }
    }

    panel.contentView = root
    if let screen = NSScreen.main ?? NSScreen.screens.first {
      let visible = screen.visibleFrame
      let origin = NSPoint(
        x: visible.midX - width / 2,
        y: visible.minY + 28)
      panel.setFrameOrigin(origin)
    }
    panel.orderFrontRegardless()
    self.panel = panel

    let timer = Timer(
      timeInterval: 0.7, target: self, selector: #selector(poll), userInfo: nil, repeats: true)
    self.timer = timer
    RunLoop.main.add(timer, forMode: .common)
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [weak self] in self?.reopenSettings() }
  }

  @objc private func reopenSettings() {
    guard let current else { return }
    if let url = URL(string: current.settingsURL) { NSWorkspace.shared.open(url) }
    openedSettings = true
  }

  @objc private func poll() {
    guard let current else { return }
    if current.granted {
      close()
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in
        self?.presentMissing()
      }
    }
  }

  @objc private func dismiss() { close() }

  private func close() {
    timer?.invalidate()
    timer = nil
    panel?.orderOut(nil)
    panel = nil
    current = nil
  }

  func windowWillClose(_ notification: Notification) {
    timer?.invalidate()
    timer = nil
    panel = nil
    current = nil
  }
}

private final class GuideAppView: NSView, NSDraggingSource {
  private let url: URL
  private let icon: NSImage

  init(url: URL) {
    self.url = url
    self.icon = NSWorkspace.shared.icon(forFile: url.path)
    super.init(frame: .zero)
    wantsLayer = true
    layer?.backgroundColor = NSColor.controlBackgroundColor.cgColor
    layer?.cornerRadius = 9
    layer?.borderWidth = 1
    layer?.borderColor = NSColor.separatorColor.cgColor
    let imageView = NSImageView(image: icon)
    imageView.frame = NSRect(x: 10, y: 8, width: 32, height: 32)
    addSubview(imageView)
    let label = NSTextField(labelWithString: "TapAcross")
    label.font = .systemFont(ofSize: 14, weight: .medium)
    label.frame = NSRect(x: 52, y: 14, width: 175, height: 20)
    addSubview(label)
    setAccessibilityElement(true)
    setAccessibilityRole(.button)
    setAccessibilityLabel("TapAcross — drag to the permission list")
  }

  required init?(coder: NSCoder) { return nil }
  override var acceptsFirstResponder: Bool { true }
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  // The icon and label are subviews. Returning self from hitTest makes the
  // whole card (icon, text and empty area) a drag source.
  override func hitTest(_ point: NSPoint) -> NSView? { super.hitTest(point) == nil ? nil : self }
  override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
  override func mouseDown(with event: NSEvent) {
    window?.makeFirstResponder(self)
    NSCursor.openHand.set()
  }
  override func mouseDragged(with event: NSEvent) {
    let item = NSDraggingItem(pasteboardWriter: url as NSURL)
    item.setDraggingFrame(NSRect(x: 10, y: 8, width: 32, height: 32), contents: icon)
    beginDraggingSession(with: [item], event: event, source: self)
  }
  func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation { .copy }
  func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { true }
}

// The whole card — headline, icon, blank space — is a drag source. Only
// NSButton subviews keep their normal click handling. This avoids the common
// AppKit trap where dragging a label moves the window or does nothing.
private final class GuideDragSurface: NSVisualEffectView, NSDraggingSource {
  private let url: URL
  private let icon: NSImage
  var onDragEnd: ((NSDragOperation) -> Void)?

  init(frame: NSRect, url: URL) {
    self.url = url
    self.icon = NSWorkspace.shared.icon(forFile: url.path)
    super.init(frame: frame)
  }

  required init?(coder: NSCoder) { return nil }
  override func hitTest(_ point: NSPoint) -> NSView? {
    guard let hit = super.hitTest(point) else { return nil }
    if hit is NSButton { return hit }
    return self
  }
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
  override func mouseDown(with event: NSEvent) {
    window?.makeFirstResponder(self)
    NSCursor.openHand.set()
  }
  override func mouseDragged(with event: NSEvent) {
    let item = NSDraggingItem(pasteboardWriter: url as NSURL)
    item.setDraggingFrame(NSRect(x: 20, y: 24, width: 36, height: 36), contents: icon)
    beginDraggingSession(with: [item], event: event, source: self)
  }
  func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation { .copy }
  func draggingSession(
    _ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation
  ) {
    onDragEnd?(operation)
  }
  func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { true }
}
