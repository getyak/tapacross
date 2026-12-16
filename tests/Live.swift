import Foundation

@main struct VerifyTranscription {
  @MainActor static func main() {
    let event = "conversation.item.input_audio_transcription."
    var t = LiveTranscript()
    t.begin()
    t.receive(["type": event + "delta", "item_id": "first", "delta": "open"])
    precondition(t.draft == "open" && t.final == nil)
    t.commit()
    t.receive(["type": "input_audio_buffer.committed", "item_id": "first"])
    t.begin()
    t.receive(["type": event + "delta", "item_id": "second", "delta": " next"])
    t.commit()
    t.receive(["type": "input_audio_buffer.committed", "item_id": "second"])
    t.receive(["type": event + "completed", "item_id": "second", "transcript": " wait"])
    precondition(t.final == nil)
    t.receive(["type": event + "completed", "item_id": "other", "transcript": "unrelated"])
    t.receive(["type": event + "completed", "item_id": "first", "transcript": "stop"])
    t.receive(["type": event + "completed", "item_id": "first", "transcript": "duplicate"])
    precondition(t.final == "stop wait")
    var wrong = LiveTranscript()
    wrong.begin()
    wrong.receive(["type": event + "delta", "item_id": "one", "delta": "open"])
    wrong.commit()
    wrong.receive(["type": "input_audio_buffer.committed", "item_id": "other"])
    precondition(wrong.failed && wrong.final == nil)
    var empty = LiveTranscript()
    empty.begin()
    empty.commit()
    empty.receive(["type": "input_audio_buffer.committed", "item_id": "one"])
    empty.receive(["type": event + "completed", "item_id": "one", "transcript": " "])
    precondition(empty.failed && empty.final == nil)
    let samples = (0..<1024).map { Int16($0) }
    var all = LiveTranscription.Resampler()
    var split = LiveTranscription.Resampler()
    let packets =
      split.encode(Array(samples.prefix(512))) + split.encode(Array(samples.suffix(512)))
    precondition(packets == all.encode(samples) && packets.count == 3072)
    let message = LiveTranscription.configuration(keywords: ["Test"])
    let session = message["session"] as! [String: Any]
    let audio = session["audio"] as! [String: Any]
    let input = audio["input"] as! [String: Any]
    let settings = input["transcription"] as! [String: Any]
    precondition(input["turn_detection"] is NSNull && settings["delay"] as? String == "minimal")
    precondition(settings["model"] as? String == "gpt-live-transcribe")
    print(
      "Live transcript OK • revisions, ordering, duplicate completion, missing text, PCM continuity"
    )
  }
}
