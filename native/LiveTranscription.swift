import Foundation
import Security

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
  private var agreement: ((String) -> Void)?
  private var sending = false
  private var queue = [String]()
  private var transcript = LiveTranscript()
  private var converter = Resampler()
  private var turn: String?
  private var pending: ((String?) -> Void)?
  private var timeout: Task<Void, Never>?
  private var segment = false
  private var broken = false
  private var enabled = true
  init(key: String, keywords: [String] = []) {
    self.key = key
    self.keywords = keywords
  }
  func connect() {
    guard enabled, socket == nil else { return }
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
      status?("实时听写已连接")
      ready?()
      return
    }
    if type == "error" {
      fail()
      return
    }
    guard let turn else { return }
    let old = transcript.draft
    transcript.receive(event)
    if transcript.failed {
      fail()
      return
    }
    if old != transcript.draft && !delivered { display?(turn, transcript.draft) }
    if let text = transcript.final, pending != nil || delivered {
      resolve(text)
    } else if old != transcript.draft {
      propose()
    }
  }
  func begin(_ id: String) {
    if turn != nil {
      resetSocket()
      resolve(nil)
    }
    turn = id
    broken = false
    converter = Resampler()
    connect()
  }
  func append(_ pcm: [Int16]) {
    guard enabled, !broken, turn != nil, pending == nil else { return }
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
    agreement?(transcript.draft)
  }
  func acceptAgreement(turn id: String, text: String) {
    guard turn == id, !delivered, !broken, let done = pending, !text.isEmpty,
      transcript.parts.count == 1, transcript.draft == text
    else { return }
    pending = nil
    agreement = nil
    delivered = true
    done(text)
    // Keep draining the same socket until the final arrives. Never dispatch it.
  }
  func finish(agreement: ((String) -> Void)? = nil, _ done: @escaping (String?) -> Void) {
    guard turn != nil, pending == nil else {
      done(nil)
      return
    }
    pending = done
    self.agreement = agreement
    pause()
    if broken {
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
      self?.fail()
    }
  }
  private func resolve(_ text: String?) {
    let done = pending
    timeout?.cancel()
    timeout = nil
    pending = nil
    agreement = nil
    delivered = false
    turn = nil
    segment = false
    transcript = LiveTranscript()
    done?(text)
  }
  private func resetSocket() {
    socket?.cancel(with: .goingAway, reason: nil)
    socket = nil
    queue.removeAll()
    sending = false
  }
  private func fail() {
    resetSocket()
    broken = true
    status?("实时听写不可用 · 本机识别")
    if pending != nil || delivered { resolve(nil) }
  }
  func stop() {
    enabled = false
    resetSocket()
    pending = nil
    resolve(nil)
    session.invalidateAndCancel()
  }
}
