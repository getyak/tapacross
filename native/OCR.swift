import AppKit
import Vision

extension Desktop {
  // Coordinates use thousandths of the displayed screen irrespective of Retina scale.
  static func recognize(_ encoded: String) -> [String: Any] {
    guard let data = Data(base64Encoded: encoded) else { return ["error": "Cannot decode iPhone frame"] }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["zh-Hans", "en-US"]
    request.usesLanguageCorrection = false
    do {
      try VNImageRequestHandler(data: data, options: [:]).perform([request])
    } catch { return ["error": "Local OCR failed"] }
    // A recognition result can span a timestamp, the actionable word,
    // and a translation button. Keep word boxes separate from page text.
    var controls: [[Int]] = []
    let action = try? NSRegularExpression(
      pattern: #"(?i)(?<![\p{L}\p{N}])(reply|respond|回复|回覆)(?![\p{L}\p{N}])"#)
    let lines: [[Any]] = (request.results ?? []).compactMap { hit in
      guard let candidate = hit.topCandidates(1).first else { return nil }
      let label = candidate.string
      let box = hit.boundingBox
      let range = NSRange(label.startIndex..., in: label)
      if let action, let match = action.firstMatch(in: label, range: range),
        let span = Range(match.range, in: label),
        let word = try? candidate.boundingBox(for: span)?.boundingBox,
        word.width > 0, word.width < 0.24, box.contains(CGPoint(x: word.midX, y: word.midY))
      {
        controls.append([Int((word.midX * 1000).rounded()), Int(((1 - word.midY) * 1000).rounded())])
      }
      return [label, Int((box.midX * 1000).rounded()), Int(((1 - box.midY) * 1000).rounded())]
    }
    return [
      "target": "iPhone · Live view", "ocr": lines, "reply_controls": controls,
      "units": "[text,x,y] top-left (0,0), bottom-right (1000,1000). Use press, not tap.",
      "verified": true,
    ]
  }
}
