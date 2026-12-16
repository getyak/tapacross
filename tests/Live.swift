import Foundation

@main struct VerifyTranscription {
  @MainActor static func main() {
    let suite = "SidehandTests-" + UUID().uuidString
    let prefs = UserDefaults(suiteName: suite)!
    defer { prefs.removePersistentDomain(forName: suite) }
    precondition(SpeechMode.read(prefs) == .realtime)
    prefs.set(true, forKey: "LocalTranscriptionOnly")
    precondition(SpeechMode.read(prefs) == .local)
    for mode in SpeechMode.allCases {
      mode.save(prefs)
      precondition(SpeechMode.read(prefs) == mode)
      precondition(mode.preparation(turn: nil, ticket: "k") == "prepare/k")
    }
    precondition(SpeechMode.realtime.warmPath == "warm/context")
    precondition(SpeechMode.realtime.preparation(turn: "t", ticket: "k") == "live/single/t/k")
    precondition(SpeechMode.parallel.preparation(turn: "t", ticket: "k") == "live/prepare/t/k")
    precondition(SpeechMode.local.preparation(turn: "t", ticket: "k") == "prepare/k")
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
    var retired = RetiredItems()
    var old = LiveTranscript()
    old.begin()
    old.commit()
    retired.retire(old)
    precondition(retired.consumes(["type": event + "delta", "item_id": "old"]))
    precondition(retired.consumes(["type": "input_audio_buffer.committed", "item_id": "old"]))
    precondition(!retired.consumes(["type": "input_audio_buffer.committed", "item_id": "new"]))
    precondition(retired.consumes(["type": event + "completed", "item_id": "old"]))
    precondition(!retired.consumes(["type": event + "delta", "item_id": "new"]))
    precondition(LiveTranscription.compatible(" 开启 Ex", with: "开启 example"))
    precondition(!LiveTranscription.compatible("不要开启", with: "开启 example"))
    precondition(!LiveTranscription.compatible("开启其他", with: "开启 example"))
    precondition(!LiveTranscription.compatible("开启 example 然后", with: "开启 example"))
    precondition(LiveTranscription.sameWords(" 打开 example。", "打开Example"))
    precondition(!LiveTranscription.sameWords("打开 example", "打开 example 之后"))
    precondition(!LiveTranscription.sameWords("不要打开 example", "打开 example"))
    precondition(LiveTranscription.matchesOpen("大开 TikTok", "打开 tiktok"))
    precondition(!LiveTranscription.matchesOpen("大开 GitHub TikTok", "打开 tiktok"))
    precondition(!LiveTranscription.matchesOpen("大开 Foo", "打开 bar"))
    precondition(!LiveTranscription.matchesOpen("不要打开 Foo", "打开 Foo"))
    precondition(!LiveTranscription.matchesOpen("打开甲", "打开假"))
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
