import AVFoundation
import Foundation

final class Speech {
  private let audio = AVAudioEngine()
  var samples = [Int16]()
  private var noise = 0.002
  private var onset = 0
  private var voiced = 0
  var quiet = 0
  var speaking = false
  var ticket: String?
  // Only a confirmed local control on a tracked screen can shorten the tail.
  // Every callback is bound to one pause; a correction revokes it immediately.
  var trackingControls = false {
    didSet { if !trackingControls { revokeControl() } }
  }
  func revokeControl() { earlyTicket = nil }
  private var draftTicket: String?
  func draftReady(_ id: String) {
    guard started, speaking, !resumed, ticket == id, quiet > 0 else { return }
    draftTicket = id
    if quiet >= holdFrames { closeTurn() }
  }
  private var earlyTicket: String?
  private var resumed = false
  func controlReady(_ id: String) {
    guard started, speaking, trackingControls, !resumed, ticket == id, quiet > 0 else { return }
    earlyTicket = id
    if quiet >= holdFrames { closeTurn() }
  }
  private func closeTurn() {
    if let key = ticket { end?(key, true, lastSound) }
    ticket = nil
    earlyTicket = nil
    draftTicket = nil
    resumed = false
    samples.removeAll()
    quiet = 0
    speaking = false
    streaming = false
    onset = 0
    voiced = 0
  }
  var lastSound = 0.0
  var started = false
  var manual = false
  var overflow = false
  func takeRecording() -> Data? {
    guard manual, !overflow, samples.count >= 3200, samples.contains(where: { abs(Int($0)) > 50 })
    else { return nil }
    return Self.wav(samples)
  }
  var onVoice: (() -> Void)?
  var onSpeechStart: (() -> Void)?
  var onLeadingAudio: ((Data) -> Void)?
  var onPCM: (([Int16]) -> Void)?
  private var streaming = false
  var onSection: ((Data) -> Void)?
  var onChunk: ((Data, String) -> Void)?
  var end: ((String, Bool, Double) -> Void)?
  var level: ((CGFloat) -> Void)?
  func start() throws {
    let input = audio.inputNode
    let fmt = input.outputFormat(forBus: 0)
    guard fmt.sampleRate >= 16000, fmt.channelCount > 0 else {
      throw NSError(domain: "Mic", code: 1)
    }
    let ratio = fmt.sampleRate / 16000
    var block = [Int16]()
    var pos = 0.0
    var sum: Float = 0
    var count = 0
    input.installTap(onBus: 0, bufferSize: AVAudioFrameCount(fmt.sampleRate * 0.02), format: fmt) {
      [weak self] buffer, _ in
      guard let channel = buffer.floatChannelData?[0] else { return }
      for i in 0..<Int(buffer.frameLength) {
        sum += channel[i]
        count += 1
        pos += 1
        if pos < ratio { continue }
        block.append(Int16(max(-32767, min(32767, sum / Float(count) * 32767))))
        pos -= ratio
        sum = 0
        count = 0
        if block.count == 512 {
          let pcm = block
          block.removeAll(keepingCapacity: true)
          DispatchQueue.main.async { self?.feed(pcm) }
        }
      }
    }
    do {
      try audio.start()
      started = true
    } catch {
      input.removeTap(onBus: 0)
      throw error
    }
  }
  func stop() {
    if started {
      audio.stop()
      audio.inputNode.removeTap(onBus: 0)
    }
    earlyTicket = nil
    draftTicket = nil
    resumed = false
    trackingControls = false
    streaming = false
    started = false
    manual = false
    overflow = false
    noise = 0.002
    onset = 0
    voiced = 0
    if let key = ticket { end?(key, false, 0) }
    ticket = nil
    samples.removeAll()
    quiet = 0
    speaking = false
  }
  private var holdFrames: Int {
    if let key = earlyTicket, key == ticket, !resumed { return 4 }
    if let id = draftTicket, id == ticket, !resumed { return 8 }
    return samples.count / 512 - quiet >= 48 ? 16 : 10
  }
  func feed(_ block: [Int16]) {
    guard started else { return }
    let rms = sqrt(block.reduce(0.0) { $0 + Double($1) * Double($1) } / Double(block.count)) / 32768
    level?(min(1, rms * 10))
    if manual {
      if samples.count + block.count <= 255_978 { samples += block } else { overflow = true }
      return
    }
    samples += block
    // 32 ms blocks. Learn background only between utterances.
    if !speaking {
      if rms >= max(0.0013, noise * 3.25) {
        onset += 1
      } else {
        onset = 0
        noise = max(0.00020, noise * 0.95 + rms * 0.05)
      }
      if samples.count > 6 * 512 { samples.removeFirst(512) }
      guard onset >= 2 else { return }
      speaking = true
      onVoice?()
      voiced = 1
    }
    if rms < max(0.00065, noise * 1.9) {
      quiet += 1
    } else {
      voiced += 1
      lastSound = ProcessInfo.processInfo.systemUptime
      quiet = 0
      if let key = ticket {
        resumed = true
        earlyTicket = nil
        draftTicket = nil
        end?(key, false, 0)
        ticket = nil
      }
    }
    // One local prefix per tracked utterance. It has no action ticket.
    if trackingControls && voiced == 10 && quiet == 0 && !resumed {
      onLeadingAudio?(Self.wav(samples))
    }
    // Include the onset ring once. Retain within-turn pauses until the
    // local end gate confirms one cloud commit for the complete utterance.
    if !streaming, voiced >= 4 {
      streaming = true
      onSpeechStart?()
      onPCM?(samples)
    } else if streaming && (ticket == nil || quiet < holdFrames) {
      onPCM?(block)
    }
    // Longer phrases often have pauses between devices. Speculate on
    // the last syllable, but keep the entire buffer until confirmation.
    let hold = holdFrames
    // An ASR window is not an end of turn. Split at the quietest
    // 32 ms frame in the last two seconds and submit all parts together.
    if samples.count >= 465 * 512 && quiet == 0 {
      let cut =
        (400..<464).min { a, b in
          func power(_ k: Int) -> Int64 {
            samples[(k * 512)..<((k + 1) * 512)].reduce(0) { $0 + Int64($1) * Int64($1) }
          }
          return power(a) < power(b)
        }! * 512
      onSection?(Self.wav(Array(samples.prefix(cut))))
      samples.removeFirst(cut)
    }
    let speculative = trackingControls && !resumed && voiced >= 10
    if ticket == nil && quiet >= (speculative ? 1 : 3) && voiced >= 4 {
      let key = UUID().uuidString
      ticket = key
      onChunk?(Self.wav(samples), key)
    }
    if quiet >= hold { closeTurn() }
  }
  static func wav(_ pcm: [Int16]) -> Data {
    let size = UInt32(pcm.count * 2)
    var data = Data("RIFF".utf8)
    func write<T>(_ value: T) { withUnsafeBytes(of: value) { data.append(contentsOf: $0) } }
    write(UInt32(36) + size)
    data.append(Data("WAVEfmt ".utf8))
    write(UInt32(16))
    write(UInt16(1))
    write(UInt16(1))
    write(UInt32(16000))
    write(UInt32(32000))
    write(UInt16(2))
    write(UInt16(16))
    data.append(Data("data".utf8))
    write(size)
    pcm.withUnsafeBytes { data.append(contentsOf: $0) }
    return data
  }
}
