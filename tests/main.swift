import Foundation

let speech = Speech()
var prepared = Set<String>()
var commits = 0
var cancelled = 0
speech.started = true
speech.onChunk = { wav, id in
  precondition(wav.prefix(4) == Data("RIFF".utf8))
  prepared.insert(id)
}
speech.end = { id, confirm, _ in
  precondition(prepared.remove(id) != nil)
  if confirm { commits += 1 } else { cancelled += 1 }
}
func frames(_ n: Int, _ value: Int16) {
  for _ in 0..<n { speech.feed([Int16](repeating: value, count: 512)) }
}
frames(30, 90)
frames(1, 16000)
frames(15, 90)
precondition(commits == 0 && prepared.isEmpty)
frames(15, 460)
frames(9, 60)
precondition(commits == 0 && prepared.count == 1)
frames(45, 600)
frames(13, 80)
precondition(commits == 0 && cancelled == 1 && prepared.count == 1)
frames(28, 620)
frames(16, 80)
precondition(commits == 1 && cancelled == 2 && prepared.isEmpty)
frames(20, 700)
frames(10, 50)
precondition(commits == 2 && prepared.isEmpty)
print("Speech gate OK • spike ignored, two pauses revoked, two utterances committed")

var sections = 0
speech.onSection = { wav in
  precondition(wav.count <= 512000)
  sections += 1
}
frames(1060, 700)
precondition(sections >= 2 && commits == 2 && prepared.isEmpty)
frames(16, 60)
precondition(commits == 3 && prepared.isEmpty)
print("Continuous speech OK • 33 seconds produced one commit")

let quietMic = Speech()
quietMic.started = true
var quietCommits = 0
quietMic.end = { _, confirm, _ in if confirm { quietCommits += 1 } }
for value in [Int16](repeating: 5, count: 65) + [Int16](repeating: 61, count: 18)
  + [Int16](repeating: 5, count: 12)
{
  quietMic.feed([Int16](repeating: value, count: 512))
}
precondition(quietCommits == 1)
print("Quiet microphone OK • one turn after room calibration")

let liveMic = Speech()
liveMic.started = true
var starts = 0
var sends = 0
var segments = 0
var confirms = 0
liveMic.onSpeechStart = { starts += 1 }
liveMic.onPCM = { sends += $0.count }
liveMic.onChunk = { _, _ in segments += 1 }
liveMic.end = { _, confirm, _ in if confirm { confirms += 1 } }
func liveFrames(_ count: Int, _ value: Int16) {
  for _ in 0..<count { liveMic.feed([Int16](repeating: value, count: 512)) }
}
liveFrames(30, 0)
precondition(starts == 0 && sends == 0)
liveFrames(20, 880)
precondition(starts == 1 && sends > 0 && confirms == 0)
liveFrames(3, 0)
let beforePause = sends
liveFrames(6, 0)
precondition(sends == beforePause && segments == 1 && confirms == 0)
liveFrames(18, 900)
liveFrames(20, 0)
precondition(starts == 1 && segments == 2 && confirms == 1 && sends - beforePause == 21 * 512)
liveMic.stop()
liveFrames(10, 900)
precondition(starts == 1)
print("Streaming gate OK • voice onset, one pre-roll, resumption, silence, stop")
