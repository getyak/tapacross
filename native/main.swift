import AVFoundation
import AppKit
import Carbon

// Setup reads only from stdin. The key never appears in argv or child environments.
if CommandLine.arguments.contains("--configure-transcription") {
  let bytes = FileHandle.standardInput.readDataToEndOfFile()
  guard TranscriptionKey.save(bytes), let stored = TranscriptionKey.read(),
    stored == String(data: bytes, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines)
  else { exit(1) }
  exit(0)
}

if CommandLine.arguments.contains("--worker") {
  Desktop.serve()
  exit(0)
}

final class Bar: NSPanel {
  override var canBecomeKey: Bool { true }
  override var canBecomeMain: Bool { false }
  override func cancelOperation(_ sender: Any?) { controller.stop() }
}
typealias Reply = [String: Any]
@MainActor final class Controller: NSObject, NSApplicationDelegate, NSTextFieldDelegate {
  let panel = Bar(
    contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered,
    defer: false)
  let bar = NSVisualEffectView()
  let orb = Orb(frame: NSRect(x: 0, y: 24, width: 58, height: 58))
  let field = NSTextField()
  let headline = NSTextField(labelWithString: "")
  let mic = NSButton()
  let close = NSButton()
  let halt = NSButton()
  let submit = NSButton()
  let phoneButton = NSButton()
  lazy var mirror = Mirror()
  let deskButton = NSButton()
  lazy var desk = Desk()
  @objc func scanPhone() { desk.scan() }
  @objc func toggleDesk() { desk.toggle() }
  @objc func toggleMirror() {
    if mirror.isVisible {
      mirror.hide()
    } else {
      mirror.show()
      desk.align()
    }
  }
  let speech = Speech()
  let runtime = Runtime()
  private var live: LiveTranscription?
  private var utterance: String?
  private var previewTask: Task<Void, Never>?
  private var previewRevision = 0
  private var localOnly: Bool {
    get { UserDefaults.standard.bool(forKey: "LocalTranscriptionOnly") }
    set { UserDefaults.standard.set(newValue, forKey: "LocalTranscriptionOnly") }
  }
  private let offlineItem = NSMenuItem(
    title: "只用本机语音识别", action: #selector(toggleOffline), keyEquivalent: "")
  @objc private func toggleOffline() {
    if listening { stop() }
    localOnly.toggle()
    offlineItem.state = localOnly ? .on : .off
  }
  @objc private func configureLive() {
    if listening { stop() }
    let dialog = NSAlert()
    dialog.messageText = "OpenAI 实时听写"
    dialog.informativeText = "连续听写时，语音片段将发送至 OpenAI，按 API 用量计费。手动录音仍在本机识别。密钥只保存在本机登录钥匙串。"
    let field = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 315, height: 24))
    field.placeholderString = "输入新的 OpenAI API Key"
    dialog.accessoryView = field
    dialog.window.initialFirstResponder = field
    dialog.addButton(withTitle: "保存并使用")
    dialog.addButton(withTitle: "取消")
    dialog.addButton(withTitle: "移除密钥")
    let choice = dialog.runModal()
    defer { field.stringValue = "" }
    if choice == .alertFirstButtonReturn {
      guard TranscriptionKey.save(Data(field.stringValue.utf8), replace: true) else {
        brief("未保存，请检查密钥或钥匙串权限")
        return
      }
      localOnly = false
      offlineItem.state = .off
      brief("已配置实时听写")
    } else if choice == .alertThirdButtonReturn {
      brief(TranscriptionKey.remove() ? "已移除本机密钥" : "未能移除密钥")
    }
  }

  private func closeLive() {
    previewTask?.cancel()
    previewRevision += 1
    utterance = nil
    live?.stop()
    live = nil
  }

  private func startLive() {
    guard !localOnly, let key = TranscriptionKey.read() else { return }
    let terms =
      (UserDefaults.standard.stringArray(forKey: "TranscriptionKeywords") ?? [
        "TikTok", "Tormie", "YouTube", "Skydive", "GitHub", "Claude", "iPhone", "TapAcross",
      ])
      .filter {
        !$0.isEmpty && $0.rangeOfCharacter(from: CharacterSet(charactersIn: "<>\n\r")) == nil
      }
    let client = LiveTranscription(key: key, keywords: terms)
    live = client
    client.status = { [weak self, weak client] status in
      guard let self, self.live === client, self.listening, self.utterance == nil else { return }
      self.indicate(status)
    }
    client.display = { [weak self] turn, text in
      guard let self, self.utterance == turn, self.listening else { return }
      self.indicate("听写 · " + String(text.suffix(30)))
      self.previewRevision += 1
      let stamp = self.previewRevision
      self.previewTask?.cancel()
      self.previewTask = Task { [weak self] in
        do { try await Task.sleep(nanoseconds: 65_000_000) } catch { return }
        guard let self, stamp == self.previewRevision, self.utterance == turn,
          let data = try? JSONSerialization.data(withJSONObject: ["text": text])
        else { return }
        self.post("live/preview/" + turn, data) { [weak self] result in
          guard let self, self.utterance == turn, self.previewRevision == stamp else { return }
          if let answer = result["read"] as? String {
            self.indicate("预览 · " + answer)
          } else if result["prepared"] as? Bool == true {
            self.indicate("已准备 · " + String(text.suffix(30)))
          }
        }
      }
    }
    client.connect()
  }

  private func release(_ id: String, transcript: String?, early: Bool = false) {
    let endpoint: String
    let body: Data
    let type: String
    if let text = transcript, !text.isEmpty {
      endpoint = "live/final/" + id
      body = try! JSONSerialization.data(withJSONObject: ["text": text, "early": early] as Reply)
      type = "application/json"
    } else {
      endpoint = "end/" + id
      body = Data("confirm".utf8)
      type = "text/plain"
    }
    post(endpoint, body, type) { [weak self] res in
      guard let self, res["accepted"] as? Bool != true, self.active.remove(id) != nil else {
        return
      }
      self.finish(["error": "语音确认超时，请核对结果"])
    }
  }
  var testing = false
  var lastWarm = 0.0
  private var latestEpoch = 0
  var currentEpoch: Int { latestEpoch }
  private var tracking = 0
  private var responseText = ""
  private var appliedMirror: String?
  private var seenStatus = ""
  private var voiceClock: NSObjectProtocol?
  private var partials = [Data]()
  private func mirrorUpdate(_ reply: Reply) {
    guard let show = reply["mirror"] as? Bool else { return }
    let epoch = reply["epoch"] as? Int ?? latestEpoch
    let key = String(epoch) + String(show)
    guard appliedMirror != key else { return }
    appliedMirror = key
    if show {
      mirror.show()
      desk.align()
    } else {
      mirror.hide()
    }
  }
  func monitor() {
    desk.begin()
    tracking += 1
    let stamp = tracking
    func poll() {
      guard stamp == tracking else { return }
      post("status") { [weak self] status in
        guard let self, stamp == self.tracking else { return }
        if let epoch = status["epoch"] as? Int, epoch >= self.latestEpoch,
          let phase = status["phase"] as? String,
          ["thinking", "acting", "observed", "responding"].contains(phase),
          let message = status["message"] as? String
        {
          self.latestEpoch = epoch
          self.mirrorUpdate(status)
          if self.seenStatus != message {
            self.indicate(message)
            self.seenStatus = message
          }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { poll() }
      }
    }
    seenStatus = ""
    poll()
  }
  @objc func lastReply() {
    guard !responseText.isEmpty else { return }
    let dialog = NSAlert()
    dialog.messageText = "搭手 · 最近回复"
    dialog.informativeText = responseText
    dialog.addButton(withTitle: "关闭")
    dialog.runModal()
  }
  @objc func freshSession() {
    stop()
    responseText = ""
    desk.hide()
    post("reset") { [weak self] _ in self?.show() }
  }
  func releaseClock() {
    if let token = voiceClock {
      ProcessInfo.processInfo.endActivity(token)
      voiceClock = nil
    }
  }
  func controlTextDidChange(_ obj: Notification) {
    let now = ProcessInfo.processInfo.systemUptime
    if now - lastWarm > 2 {
      lastWarm = now
      post("warm")
    }
  }
  func applicationWillTerminate(_ notification: Notification) {
    closeLive()
    speech.stop()
    releaseClock()
    if desk.book.edited { desk.book.save() }
    runtime.stop()
  }
  let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
  var key: EventHotKeyRef?
  var generation = 0
  var revision = 0
  var anim: Timer?
  var active = Set<String>()
  var listening = false
  var working = false
  nonisolated var origin: String { "http://127.0.0.1:18280" }
  nonisolated func post(
    _ path: String, _ body: Data = Data(), _ type: String = "application/json",
    _ reply: ((Reply) -> Void)? = nil
  ) {
    var req = URLRequest(url: URL(string: origin + "/api/" + path)!)
    req.httpMethod = "POST"
    req.httpBody = body
    req.timeoutInterval = 3600
    req.setValue(origin, forHTTPHeaderField: "Origin")
    req.setValue("local", forHTTPHeaderField: "X-VeloTap")
    req.setValue(type, forHTTPHeaderField: "Content-Type")
    URLSession.shared.dataTask(with: req) { data, _, _ in
      let obj = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? Reply }
      DispatchQueue.main.async { reply?(obj ?? ["error": "连接中断，请检查执行结果"]) }
    }.resume()
  }
  func button(_ b: NSButton, _ icon: String, _ hint: String, _ sel: Selector) {
    b.image = NSImage(systemSymbolName: icon, accessibilityDescription: hint)
    b.toolTip = hint
    b.target = self
    b.action = sel
    b.isBordered = false
    b.imagePosition = .imageOnly
    b.contentTintColor = .secondaryLabelColor
  }
  func applicationDidFinishLaunching(_ notification: Notification) {
    panel.level = .floating
    panel.backgroundColor = .clear
    panel.isOpaque = false
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
    panel.hidesOnDeactivate = false
    panel.hasShadow = true
    panel.isFloatingPanel = true
    panel.isMovableByWindowBackground = true
    let root = NSView(frame: NSRect(x: 0, y: 0, width: 306, height: 54))
    root.wantsLayer = true
    panel.contentView = root
    bar.material = .popover
    bar.blendingMode = .behindWindow
    bar.state = .active
    bar.wantsLayer = true
    bar.layer?.masksToBounds = true
    field.delegate = self
    field.isBordered = false
    field.focusRingType = .none
    field.drawsBackground = false
    field.placeholderString = "想让我做什么？"
    field.font = .systemFont(ofSize: 14)
    field.target = self
    field.action = #selector(enter)
    field.cell?.isScrollable = true
    field.usesSingleLineMode = true
    headline.font = .systemFont(ofSize: 12, weight: .medium)
    headline.lineBreakMode = .byTruncatingTail
    button(deskButton, "sidebar.right", "阅读栏和白板", #selector(toggleDesk))
    button(phoneButton, "iphone", "显示或隐藏 iPhone", #selector(toggleMirror))
    button(mic, "mic", "点按连续听，按住 ⌥ 点击录整句", #selector(toggleMic))
    button(close, "xmark.circle.fill", "收起搭手", #selector(toggle))
    close.wantsLayer = true
    close.layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
    close.layer?.cornerRadius = 9
    close.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: "收起")?
      .withSymbolConfiguration(.init(pointSize: 9, weight: .semibold))
    button(halt, "stop.circle.fill", "停止", #selector(stop))
    halt.contentTintColor = .labelColor
    button(submit, "arrow.up.circle.fill", "提交整句", #selector(sendRecording))
    submit.contentTintColor = .systemBlue
    submit.keyEquivalent = "\r"
    [field, headline, mic, halt, submit, phoneButton, deskButton].forEach { bar.addSubview($0) }
    [orb, bar, close].forEach { root.addSubview($0) }
    item.button?.image = NSImage(
      systemSymbolName: "waveform.circle", accessibilityDescription: "搭手")
    let menu = NSMenu()
    for (name, sel) in [
      ("显示或收起搭手    ⌃⌥空格", #selector(toggle)), ("开始或结束语音", #selector(toggleMic)),
      ("录完整句，手动提交", #selector(manualMic)), ("显示或隐藏 iPhone", #selector(toggleMirror)),
      ("读取手机当前页", #selector(scanPhone)), ("阅读栏和白板", #selector(toggleDesk)),
      ("查看最近回复", #selector(lastReply)),
      ("新对话", #selector(freshSession)),
      ("打开控制台", #selector(consolePage)), ("停止", #selector(stop)), ("退出悬浮窗", #selector(quit)),
    ] {
      let action = menu.addItem(withTitle: name, action: sel, keyEquivalent: "")
      action.target = self
    }
    offlineItem.target = self
    offlineItem.state = localOnly ? .on : .off
    menu.insertItem(offlineItem, at: 3)
    menu.insertItem(
      withTitle: "配置 OpenAI 实时听写…", action: #selector(configureLive), keyEquivalent: "", at: 4
    ).target = self
    item.menu = menu
    var event = EventTypeSpec(
      eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
    InstallEventHandler(
      GetApplicationEventTarget(),
      { _, _, _ in
        controller.toggle()
        return noErr
      }, 1, &event, nil, nil)
    let registered = RegisterEventHotKey(
      UInt32(kVK_Space), UInt32(controlKey | optionKey),
      EventHotKeyID(signature: 0x5348_4431, id: 1), GetApplicationEventTarget(), 0, &key)
    if registered != noErr { menu.items[0].title = "显示或收起搭手" }
    speech.level = { [weak self] v in self?.orb.amount = v }
    speech.onVoice = { [weak self] in self?.post("warm") }
    speech.onSpeechStart = { [weak self] in
      guard let self, let client = self.live else { return }
      let id = UUID().uuidString
      client.begin(id)
      self.utterance = id
    }
    speech.onPCM = { [weak self] pcm in self?.live?.append(pcm) }
    speech.onSection = { [weak self] chunk in self?.partials.append(chunk) }
    speech.onChunk = { [weak self] data, id in
      guard let self else { return }
      let mark = self.generation
      let packet =
        self.partials.isEmpty ? data : self.partials.reduce(into: Data()) { $0.append($1) } + data
      self.live?.pause()
      let path = self.utterance.map { "live/prepare/" + $0 + "/" + id } ?? ("prepare/" + id)
      self.post(path, packet, "audio/wav") { [weak self] reply in
        guard let self, mark == self.generation, self.active.remove(id) != nil else { return }
        // An empty noise burst must not replace a pending reply.
        if reply["error"] != nil && (!self.active.isEmpty || self.working) { return }
        self.finish(reply)
      }
    }
    speech.end = { [weak self] key, confirm, _ in
      guard let self else { return }
      guard confirm else {
        self.post("end/" + key, Data("cancel".utf8), "text/plain")
        return
      }
      self.partials.removeAll()
      self.active.insert(key)
      self.monitor()
      if let client = self.live, let turn = self.utterance {
        let mark = self.generation
        client.finish(agreement: { [weak self, weak client] text in
          guard let self, let body = try? JSONSerialization.data(withJSONObject: ["text": text])
          else { return }
          self.post("live/agree/" + turn + "/" + key, body) { [weak client] result in
            if result["agreed"] as? Bool == true { client?.acceptAgreement(turn: turn, text: text) }
          }
        }) { [weak self] text in
          guard let self, self.generation == mark, self.active.contains(key) else { return }
          if self.utterance == turn {
            self.utterance = nil
            self.previewTask?.cancel()
            self.indicate(text.map { "听到 · " + String($0.suffix(30)) } ?? "本机识别中")
          }
          self.release(key, transcript: text, early: self.live?.delivered == true)
        }
      } else {
        self.indicate("正在听你说")
        self.release(key, transcript: nil)
      }
    }
    if let idx = CommandLine.arguments.firstIndex(of: "--proof"),
      CommandLine.arguments.count > idx + 1
    {
      let folder = CommandLine.arguments[idx + 1]
      show()
      capture(folder + "/idle.png")
      indicate("手机打开秒表")
      capture(folder + "/active.png")
      NSApp.terminate(nil)
      return
    }
    if CommandLine.arguments.contains("--demo") {
      testing = true
      show()
      field.stringValue = "电脑打开计算器，同时手机打开秒表"
      enter()
      return
    }
    show()
    desk.connect()
    if CommandLine.arguments.contains("--show-phone") { mirror.show() }
    post("info") { [weak self] reply in
      guard let self, reply["service"] as? String != "sidehand" else { return }
      if reply["profiles"] != nil {
        self.finish(["error": "请先关闭旧版服务"])
        return
      }
      do {
        try self.runtime.start()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
          self.post("info") { r in
            if r["service"] as? String != "sidehand" { self.finish(["error": "服务未启动，请检查端口"]) }
          }
        }
      } catch { self.finish(["error": "无法启动本地服务"]) }
    }
  }
  func capture(_ path: String) {
    guard let v = panel.contentView else { return }
    v.layoutSubtreeIfNeeded()
    v.displayIfNeeded()
    if let bitmap = v.bitmapImageRepForCachingDisplay(in: v.bounds) {
      v.cacheDisplay(in: v.bounds, to: bitmap)
      try? bitmap.representation(using: .png, properties: [:])?.write(
        to: URL(fileURLWithPath: path))
    }
  }
  func place(_ width: CGFloat, _ height: CGFloat) {
    let screen = panel.screen ?? NSScreen.main!
    let bounds = screen.visibleFrame
    let x = panel.isVisible ? panel.frame.midX : bounds.midX
    let top = panel.isVisible ? panel.frame.maxY : bounds.maxY - 12
    panel.setFrame(
      NSRect(
        x: min(max(x - width / 2, bounds.minX), bounds.maxX - width), y: top - height, width: width,
        height: height), display: true)
  }
  func show() {
    revision += 1
    anim?.invalidate()
    anim = nil
    place(306, 54)
    phoneButton.isHidden = false
    submit.isHidden = true
    orb.isHidden = true
    headline.isHidden = true
    halt.isHidden = true
    close.isHidden = false
    field.isHidden = false
    mic.isHidden = false
    bar.frame = NSRect(x: 8, y: 3, width: 290, height: 44)
    bar.layer?.cornerRadius = 22
    bar.layer?.borderWidth = 1.2
    bar.layer?.borderColor = NSColor.systemBlue.withAlphaComponent(0.32).cgColor
    field.frame = NSRect(x: 18, y: 12, width: 163, height: 20)
    deskButton.frame = NSRect(x: 187, y: 7, width: 30, height: 30)
    phoneButton.frame = NSRect(x: 220, y: 7, width: 30, height: 30)
    mic.frame = NSRect(x: 250, y: 7, width: 30, height: 30)
    close.frame = NSRect(x: 2, y: 33, width: 18, height: 18)
    if !panel.isVisible || panel.isKeyWindow {
      panel.makeKeyAndOrderFront(nil)
      panel.makeFirstResponder(field)
    } else {
      panel.orderFrontRegardless()
    }
  }
  func brief(_ text: String) {
    indicate(text)
    let stamp = revision
    DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
      guard let self, self.revision == stamp, !self.working else { return }
      if self.listening { self.indicate("正在听") } else { self.show() }
    }
  }
  func indicate(_ text: String) {
    revision += 1
    phoneButton.isHidden = true
    field.isHidden = true
    mic.isHidden = true
    close.isHidden = true
    headline.isHidden = false
    halt.isHidden = false
    orb.isHidden = false
    headline.stringValue = text
    headline.toolTip = text
    let extra: CGFloat = speech.manual ? 26 : 0
    submit.isHidden = !speech.manual
    let w = min(364, max(113, ceil(headline.intrinsicContentSize.width) + 71 + extra))
    deskButton.frame = NSRect(x: w - 52, y: 2, width: 23, height: 23)
    submit.frame = NSRect(x: w - 78, y: 2, width: 23, height: 23)
    place(w + 10, 88)
    bar.frame = NSRect(x: 5, y: 2, width: w, height: 27)
    bar.layer?.cornerRadius = 13.5
    bar.layer?.borderWidth = 0.6
    bar.layer?.borderColor = NSColor.white.withAlphaComponent(0.42).cgColor
    headline.frame = NSRect(x: 12, y: 6, width: w - 66 - extra, height: 16)
    halt.frame = NSRect(x: w - 26, y: 2, width: 23, height: 23)
    orb.frame.origin = NSPoint(x: (w + 10 - 58) / 2, y: 26)
    if anim == nil {
      anim = Timer.scheduledTimer(withTimeInterval: 1 / 24, repeats: true) { [weak self] _ in
        self?.orb.needsDisplay = true
      }
    }
    panel.orderFrontRegardless()
  }
  func finish(_ result: Reply) {
    if result["superseded"] as? Bool == true { return }
    tracking += 1
    working = false
    mirrorUpdate(result)
    if result["presented"] as? Bool != true,
      let text = result["answer"] as? String, !text.isEmpty, result["stopped"] as? Bool != true
    {
      let meta = result["sidebar"] as? Reply
      let launchFailed =
        (result["events"] as? [Reply])?.last(where: { $0["op"] as? String == "open" })?["verified"]
        as? Bool == false
      let clipped =
        (text as NSString).size(withAttributes: [
          .font: headline.font ?? NSFont.systemFont(ofSize: 13)
        ]).width > 290
      if meta != nil || text.count > 85 || (launchFailed && clipped) {
        desk.receive([
          "op": "read", "title": meta?["title"] as? String ?? "搭手回复",
          "source": meta == nil ? "搭手" : "YouTube · " + (meta?["id"] as? String ?? ""),
          "text": text,
        ])
      }
    }
    if testing {
      print(String(data: try! JSONSerialization.data(withJSONObject: result), encoding: .utf8)!)
      NSApp.terminate(nil)
      return
    }
    if result["stopped"] as? Bool == true {
      stop()
      return
    }
    let records = result["steps"] as? [Reply] ?? [result]
    let summary = records.compactMap { row -> String? in
      guard let target = row["target"] as? String ?? row["opened"] as? String else { return nil }
      return (row["device"] as? String ?? "") + " " + target
    }.joined(separator: " · ")
    let error = result["error"] as? String
    let text = error ?? result["answer"] as? String ?? (summary.isEmpty ? "请检查执行结果" : summary)
    responseText = text
    indicate(
      text.replacingOccurrences(of: "**", with: "").replacingOccurrences(of: "\n", with: " "))
    if result["speech"] as? Bool == true, let heard = result["command"] as? String {
      headline.toolTip = "听到「" + heard + "」  ·  " + headline.stringValue
    }
    let stamp = revision
    DispatchQueue.main.asyncAfter(deadline: .now() + (error == nil ? 4.0 : 5.0)) { [weak self] in
      guard let self, self.revision == stamp else { return }
      if self.listening { self.indicate("正在听") } else { self.show() }
    }
  }
  @objc func enter() {
    let text = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty, !working else { return }
    field.stringValue = ""
    submitText(text, label: text)
  }
  func submitText(_ text: String, label: String) {
    let mark = generation
    working = true
    indicate(label)
    monitor()
    post("text", try! JSONSerialization.data(withJSONObject: ["text": text]), "application/json") {
      [weak self] reply in
      guard let self, self.generation == mark else { return }
      self.finish(reply)
    }
  }
  func control(_ control: NSControl, textView: NSTextView, doCommandBy cmd: Selector) -> Bool {
    if cmd == #selector(NSResponder.cancelOperation(_:)) {
      stop()
      panel.orderOut(nil)
      return true
    }
    return false
  }
  @objc func stop() {
    generation += 1
    tracking += 1
    active.removeAll()
    closeLive()
    partials.removeAll()
    listening = false
    working = false
    releaseClock()
    speech.stop()
    mirror.hide()
    desk.cancel()
    post("stop")
    show()
  }
  @objc func toggle() {
    if panel.isVisible {
      stop()
      panel.orderOut(nil)
    } else {
      show()
    }
  }
  @objc func sendRecording() {
    guard listening, speech.manual else { return }
    let data = speech.takeRecording()
    let overflow = speech.overflow
    speech.stop()
    listening = false
    releaseClock()
    guard let data else {
      finish(["error": overflow ? "录音超过 16 秒，未执行" : "未听清，未执行"])
      return
    }
    working = true
    indicate("正在处理整句")
    monitor()
    let mark = generation
    post("voice", data, "audio/wav") { [weak self] reply in
      guard let self, self.generation == mark else { return }
      self.finish(reply)
    }
  }
  @objc func manualMic() {
    if listening { stop() }
    startListening(manual: true)
  }
  @objc func toggleMic() {
    if listening {
      stop()
      return
    }
    startListening(manual: NSEvent.modifierFlags.contains(.option))
  }
  func startListening(manual: Bool) {
    guard !working else { return }
    let stamp = generation
    AVCaptureDevice.requestAccess(for: .audio) { granted in
      DispatchQueue.main.async {
        guard self.generation == stamp, !self.listening else { return }
        guard granted else {
          self.finish(["error": "请允许搭手使用麦克风"])
          return
        }
        do {
          try self.speech.start()
          self.speech.manual = manual
          self.voiceClock = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep], reason: "持续聆听语音")
          self.post("warm")
          self.listening = true
          if !manual { self.startLive() }
          self.indicate(manual ? "说完点 ↑ 提交" : (self.live == nil ? "本机听写" : "实时听写连接中"))
        } catch { self.finish(["error": "麦克风不可用"]) }
      }
    }
  }
  @objc func consolePage() { NSWorkspace.shared.open(URL(string: origin + "/")!) }
  @objc func quit() {
    stop()
    NSApp.terminate(nil)
  }
}
let app = NSApplication.shared
let controller = MainActor.assumeIsolated { Controller() }
app.setActivationPolicy(.accessory)
app.delegate = controller
app.run()
