import Foundation

// Run the shipping gate against raw 16 kHz mono PCM16. Emit a timeline so
// the driver can reproduce internal pauses, cancellations and the final tail.
@main
struct VoiceReplay {
  static func main() throws {
    let folder = URL(fileURLWithPath: CommandLine.arguments[1])
    let input = try Data(contentsOf: folder.appendingPathComponent("input.pcm"))
    var pcm = input.withUnsafeBytes { Array($0.bindMemory(to: Int16.self)) }
    pcm += [Int16](repeating: 0, count: 512 * 24)
    let speech = Speech()
    var tick = 0
    var last = 0
    speech.started = true
    speech.onVoice = { print(tick, "warm", "-") }
    speech.onChunk = { bytes, id in
      try! bytes.write(to: folder.appendingPathComponent(id))
      print(tick, "prepare", id)
    }
    speech.end = { id, commit, _ in
      print(tick, commit ? "confirm" : "cancel", id)
      if commit { print(last, "last", id) }
    }
    for offset in stride(from: 0, through: pcm.count - 512, by: 512) {
      tick += 32
      speech.feed(Array(pcm[offset..<(offset + 512)]))
      if speech.speaking && speech.quiet == 0 { last = tick }
    }
  }
}
