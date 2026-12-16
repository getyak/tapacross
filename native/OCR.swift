import AppKit
import Vision

extension Desktop {
  // Coordinates use thousandths of the displayed screen irrespective of Retina scale.
  static func recognize(_ encoded: String) -> [String: Any] {
    guard let data = Data(base64Encoded: encoded) else { return ["error": "无法解码 iPhone 画面"] }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["zh-Hans", "en-US"]
    request.usesLanguageCorrection = false
    do {
      try VNImageRequestHandler(data: data, options: [:]).perform([request])
    } catch { return ["error": "本机文字识别失败"] }
    let lines: [[Any]] = (request.results ?? []).compactMap { hit in
      guard let label = hit.topCandidates(1).first?.string else { return nil }
      let box = hit.boundingBox
      return [label, Int((box.midX * 1000).rounded()), Int(((1 - box.midY) * 1000).rounded())]
    }
    return [
      "target": "iPhone · 实时画面", "ocr": lines,
      "units": "[text,x,y] top-left (0,0), bottom-right (1000,1000). Use press, not tap.",
      "verified": true,
    ]
  }
}
