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
  private var trackingTask: Task<Void, Never>?
  private func refreshTrackedControl(_ mark: Int) {
    post("panel/watch") { [weak self] reply in
      guard let self, self.listening, self.generation == mark else { return }
      self.speech.trackingControls =
        (self.speechMode != .realtime || self.live == nil) && reply["tracking"] as? Bool == true
    }
  }
  private func trackControls() {
    trackingTask?.cancel()
    let mark = generation
    trackingTask = Task { [weak self] in
      while let self, self.listening, self.generation == mark, !Task.isCancelled {
        self.refreshTrackedControl(mark)
        do { try await Task.sleep(nanoseconds: 2_000_000_000) } catch { return }
      }
    }
  }
  private var previewTask: Task<Void, Never>?
  private var previewRevision = 0
  private var speechMode = SpeechMode.read()
  private let recognitionMenu = NSMenu(title: "Speech recognition")
  private func selectRecognition(_ mode: SpeechMode) {
    speechMode = mode
    mode.save()
    for item in recognitionMenu.items {
      item.state = item.representedObject as? String == mode.rawValue ? .on : .off
    }
  }
  @objc private func changeRecognition(_ item: NSMenuItem) {
    guard let raw = item.representedObject as? String, let mode = SpeechMode(rawValue: raw),
      mode != speechMode
    else { return }
    let resume = listening && !speech.manual
    if listening { stop() }
    selectRecognition(mode)
    if resume { startListening(manual: false) } else { brief(mode.label) }
  }
  @objc private func configureLive() {
    if listening { stop() }
    let dialog = NSAlert()
    dialog.messageText = "OpenAI Realtime transcription"
    dialog.informativeText =
      "OpenAI Realtime falls back to local transcription on connection failure. Parallel mode runs both and may request a full second transcription on disagreement. Cloud audio is billed by usage. Local mode and manual recordings stay on this Mac."
    let field = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 315, height: 24))
    field.placeholderString = "Enter a new OpenAI API Key"
    dialog.accessoryView = field
    dialog.window.initialFirstResponder = field
    dialog.addButton(withTitle: "Save and use")
    dialog.addButton(withTitle: "Cancel")
    dialog.addButton(withTitle: "Remove key")
    let choice = dialog.runModal()
    defer { field.stringValue = "" }
    if choice == .alertFirstButtonReturn {
      guard TranscriptionKey.save(Data(field.stringValue.utf8), replace: true) else {
        brief("Check the key and Keychain access")
        return
      }
      selectRecognition(.realtime)
      brief("Realtime configured")
    } else if choice == .alertThirdButtonReturn {
      if TranscriptionKey.remove() {
        selectRecognition(.local)
        brief("Key removed. Using local transcription.")
      } else {
        brief("Could not remove the key")
      }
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
    guard speechMode != .local else { return }
    let stamp = generation
    Task { [weak self] in
      let key = await Task.detached(priority: .userInitiated) { TranscriptionKey.read() }.value
      guard let self, self.generation == stamp, self.listening, self.speechMode != .local else {
        return
      }
      guard let key else {
        self.post("warm")
        self.indicate("Missing OpenAI key · Using local transcription")
        return
      }
      self.connectLive(key)
    }
  }
  private func connectLive(_ key: String) {
    if !speech.speaking { indicate("Connecting to Realtime · Local ready") }
    let terms =
      (UserDefaults.standard.stringArray(forKey: "TranscriptionKeywords") ?? [])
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
      self.indicate("Transcript · " + String(text.suffix(30)))
      self.speech.revokeControl()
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
            self.indicate("Preview · " + answer)
          } else if result["prepared"] as? Bool == true {
            self.indicate("Ready · " + String(text.suffix(30)))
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
      self.finish(["error": "Confirmation timed out. Check the result."])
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
    dialog.messageText = "TapAcross · Last response"
    dialog.informativeText = responseText
    dialog.addButton(withTitle: "Close")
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
      post("warm/context")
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
  private var voiceOnset = 0.0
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
      DispatchQueue.main.async { reply?(obj ?? ["error": "Connection lost. Check the result."]) }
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
  // Finder and Spotlight send a reopen event to the running menu bar app.
  // A status panel or sidebar may still be visible when the input is hidden.
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows _: Bool) -> Bool {
    if let dialog = sender.modalWindow {
      dialog.makeKeyAndOrderFront(nil)
      return false
    }
    sender.unhide(nil)
    if listening || working {
      panel.orderFrontRegardless()
    } else {
      show()
      panel.makeKeyAndOrderFront(nil)
      panel.makeFirstResponder(field)
    }
    return false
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
    field.placeholderString = "Ask anything…"
    field.font = .systemFont(ofSize: 14)
    field.target = self
    field.action = #selector(enter)
    field.cell?.isScrollable = true
    field.usesSingleLineMode = true
    headline.font = .systemFont(ofSize: 12, weight: .medium)
    headline.lineBreakMode = .byTruncatingTail
    button(deskButton, "sidebar.right", "Reader and board", #selector(toggleDesk))
    button(phoneButton, "iphone", "Show or hide iPhone", #selector(toggleMirror))
    button(mic, "mic", "Click to listen continuously. Hold ⌥ and click to record one request.", #selector(toggleMic))
    button(close, "xmark.circle.fill", "Hide TapAcross", #selector(toggle))
    close.wantsLayer = true
    close.layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
    close.layer?.cornerRadius = 9
    close.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: "Hide")?
      .withSymbolConfiguration(.init(pointSize: 9, weight: .semibold))
    button(halt, "stop.circle.fill", "Stop", #selector(stop))
    halt.contentTintColor = .labelColor
    button(submit, "arrow.up.circle.fill", "Submit recording", #selector(sendRecording))
    submit.contentTintColor = .systemBlue
    submit.keyEquivalent = "\r"
    [field, headline, mic, halt, submit, phoneButton, deskButton].forEach { bar.addSubview($0) }
    [orb, bar, close].forEach { root.addSubview($0) }
    item.button?.image = NSImage(
      systemSymbolName: "waveform.circle", accessibilityDescription: "TapAcross")
    let menu = NSMenu()
    for (name, sel) in [
      ("Toggle TapAcross    ⌃⌥Space", #selector(toggle)), ("Toggle listening", #selector(toggleMic)),
      ("Record and submit manually", #selector(manualMic)), ("Show or hide iPhone", #selector(toggleMirror)),
      ("Read phone screen", #selector(scanPhone)), ("Reader and board", #selector(toggleDesk)),
      ("Last response", #selector(lastReply)),
      ("New conversation", #selector(freshSession)),
      ("Permission guide…", #selector(showPermissionGuide)),
      ("Open console", #selector(consolePage)), ("Stop", #selector(stop)), ("Quit TapAcross", #selector(quit)),
    ] {
      let action = menu.addItem(withTitle: name, action: sel, keyEquivalent: "")
      action.target = self
    }
    for mode in SpeechMode.allCases {
      let choice = recognitionMenu.addItem(
        withTitle: mode.label, action: #selector(changeRecognition(_:)), keyEquivalent: "")
      choice.target = self
      choice.representedObject = mode.rawValue
      choice.state = mode == speechMode ? .on : .off
    }
    let picker = NSMenuItem(title: "Speech recognition", action: nil, keyEquivalent: "")
    picker.submenu = recognitionMenu
    menu.insertItem(picker, at: 3)
    menu.insertItem(
      withTitle: "Configure OpenAI Realtime…", action: #selector(configureLive), keyEquivalent: "", at: 4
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
    if registered != noErr { menu.items[0].title = "Toggle TapAcross" }
    speech.level = { [weak self] v in self?.orb.amount = v }
    speech.onVoice = { [weak self] in
      guard let self else { return }
      self.voiceOnset = ProcessInfo.processInfo.systemUptime - 0.064
      self.post("warm/scene")
      self.post(self.speechMode.warmPath)
      self.refreshTrackedControl(self.generation)
    }
    speech.onLeadingAudio = { [weak self] prefix in
      guard let self, self.speechMode != .realtime, self.partials.isEmpty else { return }
      self.post("panel/prefix", prefix, "audio/wav")
    }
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
      // A tentative local pause is not a cloud utterance boundary.
      let chunkTime = ProcessInfo.processInfo.systemUptime
      let onset = self.voiceOnset
      let last = self.speech.lastSound
      let path = self.speechMode.preparation(turn: self.utterance, ticket: id)
      self.post(path, packet, "audio/wav") { [weak self] reply in
        guard let self, mark == self.generation, self.active.remove(id) != nil else { return }
        let times = ["speech_ms": Int(max(0, last - onset) * 1000),
                     "chunk_ms": Int(max(0, chunkTime - last) * 1000),
                     "response_ms": Int(max(0, ProcessInfo.processInfo.systemUptime - last) * 1000)]
        if let data = try? JSONSerialization.data(withJSONObject: times) {
          self.post("timings/" + id, data)
        }
        // An empty noise burst must not replace a pending reply.
        if reply["error"] != nil && (!self.active.isEmpty || self.working) { return }
        self.finish(reply)
      }
      if self.speechMode == .local && self.partials.isEmpty {
        Task { [weak self] in
          try? await Task.sleep(nanoseconds: 30_000_000)
          guard let self, self.generation == mark, self.speech.ticket == id else { return }
          self.post("draft/candidate/" + id) { [weak self] reply in
            if self?.generation == mark && reply["ready"] as? Bool == true {
              self?.speech.draftReady(id)
            }
          }
        }
      }
      if self.speech.trackingControls && self.partials.isEmpty
        && (self.speechMode != .realtime || self.utterance == nil)
      {
        Task { [weak self] in
          try? await Task.sleep(nanoseconds: 30_000_000)
          guard let self, self.generation == mark, self.speech.ticket == id else { return }
          self.post("panel/candidate/" + id) { [weak self] reply in
            guard let self, self.generation == mark, let text = reply["candidate"] as? String,
              self.live?.compatibleControl(text) != false
            else { return }
            self.speech.controlReady(id)
          }
        }
      }
    }
    speech.end = { [weak self] key, confirm, last in
      guard let self else { return }
      guard confirm else {
        self.post("end/" + key, Data("cancel".utf8), "text/plain")
        return
      }
      let gate = Int(max(0, ProcessInfo.processInfo.systemUptime - last) * 1000)
      if let data = try? JSONSerialization.data(withJSONObject: ["gate_ms": gate]) {
        self.post("timings/" + key, data)
      }
      let recording =
        self.speechMode == .parallel && self.utterance != nil && self.partials.isEmpty
        ? Speech.wav(self.speech.samples) : nil
      self.partials.removeAll()
      self.active.insert(key)
      self.monitor()
      if let client = self.live, let turn = self.utterance {
        let mark = self.generation
        // The response can win only once, after the speech gate and
        // while the full local ticket still belongs to this utterance.
        if self.speechMode == .parallel {
          self.post("live/open/" + turn + "/" + key) { [weak self, weak client] result in
            guard let text = result["candidate"] as? String else { return }
            client?.acceptLocalOpen(turn: turn, text: text, recording: recording) { [weak self] in
              guard let self, self.generation == mark, self.active.remove(key) != nil else {
                return
              }
              self.post("end/" + key, Data("cancel".utf8), "text/plain")
              if self.utterance == turn {
                self.utterance = nil
                self.previewTask?.cancel()
                self.finish(["error": "Transcripts differ. Please repeat."])
              }
            }
          }
        }
        client.finish(
          streamOnly: self.speechMode == .realtime,
          agreement: { [weak self, weak client] text in
            guard let self, let body = try? JSONSerialization.data(withJSONObject: ["text": text])
            else { return }
            self.post("live/agree/" + turn + "/" + key, body) { [weak client] result in
              if result["agreed"] as? Bool == true {
                client?.acceptAgreement(turn: turn, text: text)
              }
            }
          }
        ) { [weak self] text in
          guard let self, self.generation == mark, self.active.contains(key) else { return }
          if self.utterance == turn {
            self.utterance = nil
            self.previewTask?.cancel()
            self.indicate(
              text.map { "Heard · " + String($0.suffix(30)) }
                ?? (self.speechMode == .realtime ? "Realtime unavailable · Using local speech" : "Transcribing locally"))
          }
          self.release(key, transcript: text, early: self.live?.delivered == true)
        }
      } else {
        self.indicate("Listening")
        self.release(key, transcript: nil)
      }
    }
    if let idx = CommandLine.arguments.firstIndex(of: "--proof"),
      CommandLine.arguments.count > idx + 1
    {
      let folder = CommandLine.arguments[idx + 1]
      show()
      capture(folder + "/idle.png")
      indicate("Open Stopwatch on my iPhone")
      capture(folder + "/active.png")
      NSApp.terminate(nil)
      return
    }
    if CommandLine.arguments.contains("--demo") {
      testing = true
      show()
      field.stringValue = "Open Calculator on Mac and Stopwatch on my iPhone"
      enter()
      return
    }
    show()
    desk.connect()
    if CommandLine.arguments.contains("--show-phone") { mirror.show() }
    DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
      PermissionGuide.shared.presentMissing()
    }
    post("info") { [weak self] reply in
      guard let self, reply["service"] as? String != "sidehand" else { return }
      if reply["profiles"] != nil {
        self.finish(["error": "Close the older service first"])
        return
      }
      do {
        try self.runtime.start()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
          self.post("info") { r in
            if r["service"] as? String != "sidehand" { self.finish(["error": "Service unavailable. Check the port."]) }
          }
        }
      } catch { self.finish(["error": "Cannot start the local service"]) }
    }
  }
  @objc func showPermissionGuide() { PermissionGuide.shared.showSetup() }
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
      if self.listening { self.indicate("Listening") } else { self.show() }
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
          "op": "read", "title": meta?["title"] as? String ?? "TapAcross response",
          "source": meta == nil ? "TapAcross" : "YouTube · " + (meta?["id"] as? String ?? ""),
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
    let text = error ?? result["answer"] as? String ?? (summary.isEmpty ? "Check the result" : summary)
    responseText = text
    indicate(
      text.replacingOccurrences(of: "**", with: "").replacingOccurrences(of: "\n", with: " "))
    if result["speech"] as? Bool == true, let heard = result["command"] as? String {
      headline.toolTip = "Heard " + heard + " · " + headline.stringValue
    }
    let stamp = revision
    DispatchQueue.main.asyncAfter(deadline: .now() + (error == nil ? 4.0 : 5.0)) { [weak self] in
      guard let self, self.revision == stamp else { return }
      if self.listening { self.indicate("Listening") } else { self.show() }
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
    trackingTask?.cancel()
    trackingTask = nil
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
      finish(["error": overflow ? "Recording exceeded  16  seconds. No action taken." : "No speech detected. No action taken."])
      return
    }
    working = true
    indicate("Processing recording")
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
          self.finish(["error": "Allow microphone access for TapAcross"])
          return
        }
        do {
          try self.speech.start()
          self.speech.manual = manual
          self.voiceClock = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep], reason: "Continuous listening")
          self.post(manual ? "warm" : self.speechMode.warmPath)
          self.listening = true
          if !manual {
            self.startLive()
            self.trackControls()
          }
          self.indicate(manual ? "When done, press ↑ to submit" : self.speechMode.label)
        } catch { self.finish(["error": "Microphone unavailable"]) }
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
