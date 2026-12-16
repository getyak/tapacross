import Foundation
import Security

enum SpeechMode: String, CaseIterable {
  case realtime, local, parallel

  static func read(_ prefs: UserDefaults = .standard) -> Self {
    if let raw = prefs.string(forKey: "SpeechMode"), let mode = Self(rawValue: raw) { return mode }
    return prefs.bool(forKey: "LocalTranscriptionOnly") ? .local : .realtime
  }
  func save(_ prefs: UserDefaults = .standard) {
    prefs.set(rawValue, forKey: "SpeechMode")
    prefs.set(self == .local, forKey: "LocalTranscriptionOnly")
  }
  var label: String {
    switch self {
    case .realtime: return "OpenAI Realtime · Single"
    case .local: return "Local · SenseVoice"
    case .parallel: return "Parallel · OpenAI + Local"
    }
  }
  var warmPath: String { self == .realtime ? "warm/context" : "warm" }
  func preparation(turn: String?, ticket: String) -> String {
    guard let turn, self != .local else { return "prepare/" + ticket }
    return (self == .realtime ? "live/single/" : "live/prepare/") + turn + "/" + ticket
  }
}

enum TranscriptionKey {
  private static let query: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "local.sidehand.openai",
    kSecAttrAccount as String: "transcription",
  ]
  static func read() -> String? {
    var request = query
    request[kSecReturnData as String] = true
    var result: CFTypeRef?
    guard SecItemCopyMatching(request as CFDictionary, &result) == errSecSuccess,
      let data = result as? Data
    else { return nil }
    return String(data: data, encoding: .utf8)
  }
  static func save(_ bytes: Data, replace: Bool = false) -> Bool {
    guard
      let value = String(data: bytes, encoding: .utf8)?.trimmingCharacters(
        in: .whitespacesAndNewlines),
      value.hasPrefix("sk-"), value.count > 20, !value.contains(where: { $0.isWhitespace })
    else { return false }
    let fields = [kSecValueData as String: Data(value.utf8)]
    let result = SecItemAdd(query.merging(fields) { _, b in b } as CFDictionary, nil)
    if result == errSecDuplicateItem && replace {
      return SecItemUpdate(query as CFDictionary, fields as CFDictionary) == errSecSuccess
    }
    return result == errSecSuccess
  }
  static func remove() -> Bool {
    let status = SecItemDelete(query as CFDictionary)
    return status == errSecSuccess || status == errSecItemNotFound
  }
}

// One microphone turn can span multiple committed audio buffers after a pause.
// Only the local endpoint decides whether the complete utterance is ready.
struct LiveTranscript {
  struct Part {
    var id: String?
    var committed = false
    var draft = ""
    var final: String?
  }
  private(set) var parts = [Part]()
  private var bound = 0
  private(set) var failed = false
  mutating func begin() { parts.append(Part()) }
  mutating func commit() {
    guard let last = parts.indices.last else { return }
    parts[last].committed = true
  }
  var unacknowledged: Int { parts.filter { $0.committed }.count - bound }
  var draft: String { parts.map { $0.final ?? $0.draft }.joined() }
  var final: String? {
    guard !failed, !parts.isEmpty, bound == parts.count,
      parts.allSatisfy({ $0.committed && $0.final != nil })
    else { return nil }
    return draft.trimmingCharacters(in: .whitespacesAndNewlines)
  }
  mutating func receive(_ message: [String: Any]) {
    guard let type = message["type"] as? String else { return }
    if type == "error" {
      failed = true
      return
    }
    guard let id = message["item_id"] as? String, !id.isEmpty else { return }
    if type == "input_audio_buffer.committed" {
      guard bound < parts.count, parts[bound].committed,
        parts[bound].id == nil || parts[bound].id == id,
        !parts.prefix(bound).contains(where: { $0.id == id })
      else {
        failed = true
        return
      }
      parts[bound].id = id
      bound += 1
      return
    }
    let prefix = "conversation.item.input_audio_transcription."
    guard type.hasPrefix(prefix) else { return }
    let slot: Int
    if let known = parts.firstIndex(where: { $0.id == id }) {
      slot = known
    } else if bound < parts.count, parts[bound].id == nil, type == prefix + "delta" {
      slot = bound
      parts[slot].id = id
    } else {
      return
    }
    guard parts[slot].final == nil else { return }
    switch type {
    case prefix + "delta": parts[slot].draft += message["delta"] as? String ?? ""
    case prefix + "completed":
      guard let text = message["transcript"] as? String,
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
      else {
        failed = true
        return
      }
      parts[slot].final = text
    case prefix + "failed": failed = true
    default: break
    }
  }
}

// Retire completed local turns without closing a healthy WebSocket. Commit
// acknowledgements are ordered, final transcripts can arrive out of order.
struct RetiredItems {
  private var awaiting = 0
  private var ids = Set<String>()
  mutating func retire(_ transcript: LiveTranscript) {
    for part in transcript.parts where part.committed && part.final == nil {
      if let id = part.id { ids.insert(id) }
    }
    awaiting += transcript.unacknowledged
  }
  mutating func consumes(_ event: [String: Any]) -> Bool {
    guard let id = event["item_id"] as? String, let type = event["type"] as? String else {
      return false
    }
    if type == "input_audio_buffer.committed", awaiting > 0 {
      awaiting -= 1
      ids.insert(id)
      return true
    }
    if ids.contains(id) {
      if type.hasSuffix(".completed") || type.hasSuffix(".failed") { ids.remove(id) }
      return true
    }
    // Until the previous commit is acknowledged, a new unbound delta
    // cannot safely be attributed to this turn. The full final still follows.
    return awaiting > 0 && type.hasSuffix(".delta")
  }
}

@MainActor final class LiveTranscription {
  typealias Packet = [String: Any]
  static let model = "gpt-live-transcribe"
  static let endpoint = URL(string: "wss://api.openai.com/v1/realtime?intent=transcription")!
  static func configuration(keywords: [String]) -> Packet {
    var options: Packet = ["model": model, "delay": "minimal", "languages": ["zh", "en"]]
    if !keywords.isEmpty { options["keywords"] = keywords }
    let input: Packet = [
      "format": ["type": "audio/pcm", "rate": 24000] as Packet,
      "turn_detection": NSNull(), "transcription": options,
    ]
    return [
      "type": "session.update",
      "session": ["type": "transcription", "audio": ["input": input]] as Packet,
    ]
  }

  // 16 kHz mono -> 24 kHz mono, carrying the phase across the 512-sample blocks.
  struct Resampler {
    var previous: Int32?
    mutating func encode(_ pcm: [Int16]) -> Data {
      precondition(pcm.count.isMultiple(of: 2))
      var result = [Int16]()
      result.reserveCapacity(pcm.count * 3 / 2)
      for i in stride(from: 0, to: pcm.count, by: 2) {
        let a = Int32(pcm[i])
        let b = Int32(pcm[i + 1])
        result.append(Int16(previous ?? a))
        result.append(Int16(((previous ?? a) + 2 * a) / 3))
        result.append(Int16((2 * a + b) / 3))
        previous = b
      }
      return result.withUnsafeBytes { Data($0) }
    }
  }
  var display: ((String, String) -> Void)?
  var status: ((String) -> Void)?
  var ready: (() -> Void)?
  private let key: String
  private let keywords: [String]
  private let session = URLSession(configuration: .ephemeral)
  private var socket: URLSessionWebSocketTask?
  private(set) var delivered = false
  private var stableOffer: Task<Void, Never>?
  private var streamOnly = false
  private var changedAt = ContinuousClock.now
  private var agreement: ((String) -> Void)?
  private var sending = false
  private var queue = [String]()
  private var transcript = LiveTranscript()
  private var converter = Resampler()
  private var turn: String?
  private var pending: ((String?) -> Void)?
  private var timeout: Task<Void, Never>?
  private var review: Task<Void, Never>?
  private var reject: (() -> Void)?
  private var localCandidate: String?
  private var retired = RetiredItems()
  private var configured = false
  private var preroll = [Int16]()
  private var reconnect: Task<Void, Never>?
  private var retrySeconds: UInt64 = 1
  private var segment = false
  private var broken = false
  private var enabled = true
  init(key: String, keywords: [String] = []) {
    self.key = key
    self.keywords = keywords
  }
  func connect() {
    guard enabled, socket == nil, reconnect == nil else { return }
    var request = URLRequest(url: Self.endpoint)
    request.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
    let ws = session.webSocketTask(with: request)
    socket = ws
    ws.resume()
    enqueue(Self.configuration(keywords: keywords))
    receive(ws)
  }
  private func enqueue(_ message: Packet) {
    guard socket != nil, let data = try? JSONSerialization.data(withJSONObject: message) else {
      return
    }
    queue.append(String(decoding: data, as: UTF8.self))
    drain()
  }
  private func drain() {
    guard !sending, let ws = socket, !queue.isEmpty else { return }
    sending = true
    let text = queue.removeFirst()
    ws.send(.string(text)) { [weak self, weak ws] error in
      Task { @MainActor in
        guard let self, let ws, self.socket === ws else { return }
        self.sending = false
        if error != nil { self.fail() } else { self.drain() }
      }
    }
  }
  private func receive(_ ws: URLSessionWebSocketTask) {
    ws.receive { [weak self, weak ws] response in
      Task { @MainActor in
        guard let self, let ws, self.socket === ws else { return }
        let data: Data
        switch response {
        case .success(.string(let text)): data = Data(text.utf8)
        case .success(.data(let bytes)): data = bytes
        default:
          self.fail()
          return
        }
        guard let event = try? JSONSerialization.jsonObject(with: data) as? Packet else {
          self.fail()
          return
        }
        self.handle(event)
        if self.socket === ws { self.receive(ws) }
      }
    }
  }
  private func handle(_ event: Packet) {
    let type = event["type"] as? String
    if type == "session.updated" || type == "transcription_session.updated" {
      configured = true
      retrySeconds = 1
      if !preroll.isEmpty && !broken {
        let buffered = preroll
        preroll.removeAll()
        append(buffered)
      }
      status?("Realtime connected")
      ready?()
      return
    }
    if type == "error" {
      fail()
      return
    }
    guard !retired.consumes(event), let turn else { return }
    let old = transcript.draft
    transcript.receive(event)
    if transcript.failed {
      fail()
      return
    }
    if old != transcript.draft { changedAt = .now }
    if old != transcript.draft && !delivered { display?(turn, transcript.draft) }
    if let localCandidate, Self.matchesOpen(transcript.draft, localCandidate) {
      resolve(nil)
      return
    }
    if let text = transcript.final, pending != nil || delivered {
      if let localCandidate, !Self.sameWords(localCandidate, text) { return }
      resolve(text)
    } else if old != transcript.draft {
      propose()
    }
  }
  func begin(_ id: String) {
    if turn != nil {
      pause()
      fallback()
    }
    turn = id
    broken = false
    converter = Resampler()
    connect()
  }
  func append(_ pcm: [Int16]) {
    guard enabled, !broken, turn != nil, pending == nil else { return }
    guard configured else {
      // Do not count handshake time as network backpressure. Keep at most
      // one local ASR window and drop unsent audio when its ticket ends.
      if preroll.count + pcm.count <= 256_000 {
        preroll += pcm
      } else {
        preroll.removeAll()
        broken = true
      }
      return
    }
    if !segment {
      transcript.begin()
      segment = true
    }
    if queue.count > 96 {
      fail()
      return
    }
    let data = converter.encode(pcm)
    enqueue(["type": "input_audio_buffer.append", "audio": data.base64EncodedString()])
  }
  func pause() {
    guard segment, !broken else { return }
    segment = false
    transcript.commit()
    enqueue(["type": "input_audio_buffer.commit"])
  }
  // Only one uninterrupted segment can use agreement. Corrections and multi-part
  // commands wait for all final items, even if the first part looked actionable.
  private func propose() {
    guard pending != nil, transcript.parts.count == 1,
      !transcript.draft.isEmpty, !broken
    else { return }
    guard streamOnly else {
      agreement?(transcript.draft)
      return
    }
    // Count stability already observed during speech. A correction or final
    // invalidates this proposal even if the network callback is still pending.
    stableOffer?.cancel()
    let text = transcript.draft
    let id = turn
    let deadline = changedAt + .milliseconds(65)
    stableOffer = Task { [weak self] in
      do { try await Task.sleep(until: deadline, clock: .continuous) } catch { return }
      guard let self, self.turn == id, self.pending != nil, !self.broken,
        self.transcript.parts.count == 1, self.transcript.draft == text
      else { return }
      self.agreement?(text)
    }
  }
  // An open offer comes only from the full local recording and two model
  // votes. A contrary cloud draft vetoes the shortcut. It never supplies
  // the app name or authorizes a general-purpose agent action.
  func compatibleControl(_ text: String) -> Bool {
    Self.compatible(transcript.draft, with: text)
  }
  static func compatible(_ draft: String, with full: String) -> Bool {
    func normalized(_ s: String) -> String {
      s.lowercased().filter { !$0.isWhitespace }.trimmingCharacters(
        in: CharacterSet(charactersIn: "。．."))
    }
    let partial = normalized(draft)
    let complete = normalized(full)
    return !complete.isEmpty && (partial.isEmpty || complete.hasPrefix(partial))
  }
  static func sameWords(_ a: String, _ b: String) -> Bool {
    compatible(a, with: b) && compatible(b, with: a)
  }

  // Only the pronunciation of a single Han character outside the exact
  // Latin target may differ. No edit distance or fuzzy app-name lookup.
  static func matchesOpen(_ draft: String, _ local: String) -> Bool {
    if sameWords(draft, local) { return true }
    func split(_ s: String) -> (String, String) {
      let text = s.lowercased().filter { !$0.isWhitespace }.trimmingCharacters(
        in: CharacterSet(charactersIn: "。．."))
      let suffix = String(
        text.reversed().prefix { $0.isASCII && ($0.isLetter || $0.isNumber) }.reversed())
      return (String(text.dropLast(suffix.count)), suffix)
    }
    let (a, x) = split(draft)
    let (b, y) = split(local)
    guard !x.isEmpty, x == y, a.count == b.count, a.count >= 2 else { return false }
    let diff = zip(a, b).filter { $0 != $1 }
    guard diff.count == 1, let (u, v) = diff.first,
      u.unicodeScalars.allSatisfy({ $0.properties.isIdeographic }),
      v.unicodeScalars.allSatisfy({ $0.properties.isIdeographic }),
      let left = String(u).applyingTransform(.mandarinToLatin, reverse: false),
      let right = String(v).applyingTransform(.mandarinToLatin, reverse: false), left != right
    else { return false }
    return left.folding(options: .diacriticInsensitive, locale: nil)
      == right.folding(options: .diacriticInsensitive, locale: nil)
  }

  // A second, independent decoder only sees the confirmed clip when the
  // local application plan conflicts with the live stream. No app hints.
  func checkRecording(_ wav: Data) async -> String? {
    let boundary = UUID().uuidString
    var req = URLRequest(url: URL(string: "https://api.openai.com/v1/audio/transcriptions")!)
    req.httpMethod = "POST"
    req.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
    req.setValue("multipart/form-data; boundary=" + boundary, forHTTPHeaderField: "Content-Type")
    var body = Data()
    func line(_ s: String) { body.append(contentsOf: (s + "\r\n").utf8) }
    for (name, value) in [
      ("model", "gpt-transcribe"),
      (
        "prompt",
        "English or Mandarin voice commands with app names. Preserve negatives and corrections."
      ),
    ] {
      line("--" + boundary)
      line("Content-Disposition: form-data; name=\"" + name + "\"")
      line("")
      line(value)
    }
    line("--" + boundary)
    line("Content-Disposition: form-data; name=\"file\"; filename=\"utterance.wav\"")
    line("Content-Type: audio/wav")
    line("")
    body.append(wav)
    line("")
    line("--" + boundary + "--")
    req.httpBody = body
    guard let (data, resp) = try? await session.data(for: req),
      (resp as? HTTPURLResponse)?.statusCode == 200,
      let result = try? JSONSerialization.jsonObject(with: data) as? Packet,
      let text = result["text"] as? String,
      !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    else { return nil }
    return text
  }
  func acceptLocalOpen(
    turn id: String, text: String, recording: Data?, onConflict: @escaping () -> Void
  ) {
    guard turn == id, !delivered, pending != nil, !broken, review == nil else { return }
    if Self.compatible(transcript.draft, with: text) || Self.matchesOpen(transcript.draft, text) {
      resolve(nil)
      return
    }
    guard let recording else { return }
    localCandidate = text
    reject = onConflict
    review = Task { [weak self] in
      guard let self else { return }
      let check = await self.checkRecording(recording)
      guard !Task.isCancelled, self.turn == id, self.pending != nil else { return }
      if let check, Self.sameWords(text, check) {
        self.resolve(nil)
      } else if let check, let final = self.transcript.final, Self.sameWords(check, final) {
        self.resolve(final)
      } else {
        self.abandonConflict()
      }
    }
  }
  private func abandonConflict() {
    let cancel = reject
    pending = nil
    resolve(nil)
    cancel?()
  }
  private func fallback() {
    if reject != nil { abandonConflict() } else { resolve(nil) }
  }
  func acceptAgreement(turn id: String, text: String) {
    guard turn == id, !delivered, !broken, let done = pending, !text.isEmpty,
      transcript.parts.count == 1, transcript.draft == text
    else { return }
    pending = nil
    stableOffer?.cancel()
    stableOffer = nil
    agreement = nil
    review?.cancel()
    review = nil
    localCandidate = nil
    reject = nil
    delivered = true
    done(text)
    // Keep draining the same socket until the final arrives. Never dispatch it.
  }
  func finish(
    streamOnly: Bool = false, agreement: ((String) -> Void)? = nil,
    _ done: @escaping (String?) -> Void
  ) {
    guard turn != nil, pending == nil else {
      done(nil)
      return
    }
    pending = done
    self.streamOnly = streamOnly
    self.agreement = agreement
    pause()
    if broken || !configured {
      resolve(nil)
      return
    }
    if let text = transcript.final {
      resolve(text)
      return
    }
    propose()
    timeout = Task { [weak self] in
      do { try await Task.sleep(nanoseconds: 2_500_000_000) } catch { return }
      // A batch review has an independent deadline within the five-second
      // server ticket. Do not discard an in-flight second opinion at 2.5s.
      if self?.review != nil {
        do { try await Task.sleep(nanoseconds: 1_500_000_000) } catch { return }
      }
      self?.fallback()
    }
  }
  private func resolve(_ text: String?) {
    let done = pending
    review?.cancel()
    review = nil
    localCandidate = nil
    reject = nil
    timeout?.cancel()
    timeout = nil
    pending = nil
    stableOffer?.cancel()
    stableOffer = nil
    agreement = nil
    delivered = false
    if configured { retired.retire(transcript) }
    preroll.removeAll()
    turn = nil
    segment = false
    transcript = LiveTranscript()
    done?(text)
  }
  private func resetSocket() {
    socket?.cancel(with: .goingAway, reason: nil)
    socket = nil
    configured = false
    preroll.removeAll()
    retired = RetiredItems()
    queue.removeAll()
    sending = false
  }
  private func fail() {
    resetSocket()
    broken = true
    status?("Realtime unavailable · Local")
    if pending != nil || delivered { fallback() }
    guard enabled else { return }
    let wait = retrySeconds
    retrySeconds = min(wait * 2, 30)
    reconnect = Task { [weak self] in
      do { try await Task.sleep(nanoseconds: wait * 1_000_000_000) } catch { return }
      self?.reconnect = nil
      self?.connect()
    }
  }
  func stop() {
    enabled = false
    reconnect?.cancel()
    reconnect = nil
    resetSocket()
    pending = nil
    resolve(nil)
    session.invalidateAndCancel()
  }
}
