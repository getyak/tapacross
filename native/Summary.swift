import AppKit

/// A persistent, selectable transcript summary without taking focus from the player.
final class VideoSummary: NSObject {
  let window = NSPanel(
    contentRect: .zero, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered,
    defer: false)
  @objc func hide() { window.orderOut(nil) }
  func show(title: String, text: String) {
    let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1280, height: 800)
    let w = min(380, screen.width - 32)
    let h = min(512, screen.height - 80)
    let root = NSVisualEffectView(frame: NSRect(x: 0, y: 0, width: w, height: h))
    root.material = .popover
    root.state = .active
    root.wantsLayer = true
    root.layer?.cornerRadius = 20
    root.layer?.masksToBounds = true
    root.layer?.borderWidth = 0.65
    root.layer?.borderColor = NSColor.secondaryLabelColor.withAlphaComponent(0.22).cgColor
    window.contentView = root
    window.isReleasedWhenClosed = false
    window.level = .floating
    window.hidesOnDeactivate = false
    window.isMovableByWindowBackground = true
    window.hasShadow = true
    window.backgroundColor = .clear
    window.isOpaque = false
    window.setFrame(
      NSRect(x: screen.maxX - w - 18, y: screen.midY - h / 2, width: w, height: h), display: true)
    let badge = NSImageView(
      image: NSImage(systemSymbolName: "play.rectangle.fill", accessibilityDescription: nil)!)
    badge.contentTintColor = .systemRed
    badge.frame = NSRect(x: 21, y: h - 39, width: 20, height: 20)
    root.addSubview(badge)
    let source = NSTextField(labelWithString: "YouTube  ·  字幕摘要")
    source.font = .systemFont(ofSize: 13, weight: .medium)
    source.textColor = .secondaryLabelColor
    source.frame = NSRect(x: 46, y: h - 39, width: w - 90, height: 19)
    root.addSubview(source)
    let close = NSButton(
      image: NSImage(systemSymbolName: "xmark.circle.fill", accessibilityDescription: "关闭摘要")!,
      target: self, action: #selector(hide))
    close.isBordered = false
    close.contentTintColor = .secondaryLabelColor
    close.frame = NSRect(x: w - 44, y: h - 41, width: 24, height: 24)
    root.addSubview(close)
    let heading = NSTextField(
      wrappingLabelWithString: title.replacingOccurrences(of: " - YouTube", with: ""))
    heading.font = .systemFont(ofSize: 18, weight: .semibold)
    heading.maximumNumberOfLines = 2
    heading.lineBreakMode = .byWordWrapping
    heading.toolTip = title
    let headerHeight = min(
      50, ceil(heading.sizeThatFits(NSSize(width: w - 40, height: 500)).height))
    heading.frame = NSRect(x: 19, y: h - 54 - headerHeight, width: w - 40, height: headerHeight)
    root.addSubview(heading)
    let scroll = NSScrollView(
      frame: NSRect(x: 16, y: 18, width: w - 32, height: h - headerHeight - 92))
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.drawsBackground = false
    let body = NSTextView(frame: scroll.contentView.bounds)
    body.drawsBackground = false
    body.isEditable = false
    body.isSelectable = true
    body.isVerticallyResizable = true
    body.textContainer?.widthTracksTextView = true
    let style = NSMutableParagraphStyle()
    style.lineSpacing = 5
    style.paragraphSpacing = 9
    let content = text.replacingOccurrences(
      of: #"(?m)^[-*] (?=\d)"#, with: "", options: .regularExpression
    ).replacingOccurrences(of: "**", with: "").replacingOccurrences(
      of: "\n\n", with: "\n")
    let rich = NSMutableAttributedString(
      string: content,
      attributes: [
        .font: NSFont.systemFont(ofSize: 15), .foregroundColor: NSColor.labelColor,
        .paragraphStyle: style,
      ])
    let time = try! NSRegularExpression(pattern: #"\b(?:\d+:)?\d{1,3}:\d{2}\b"#)
    for m in time.matches(in: content, range: NSRange(location: 0, length: rich.length)) {
      rich.addAttributes(
        [
          .font: NSFont.monospacedDigitSystemFont(ofSize: 14, weight: .semibold),
          .foregroundColor: NSColor.systemBlue,
        ], range: m.range)
    }
    body.textStorage?.setAttributedString(rich)
    scroll.documentView = body
    root.addSubview(scroll)
    body.sizeToFit()
    body.scrollToBeginningOfDocument(nil)
    window.orderFrontRegardless()
  }
}
