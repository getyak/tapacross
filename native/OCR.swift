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

  // Screenshot OCR is the fallback for native apps whose Accessibility tree
  // omits their content (WeChat, canvas/Qt apps). Coordinates are the centre
  // of each Vision box, normalised to the front window in thousandths.
  static func frontWindowInfo(pid: pid_t) -> (CGWindowID, CGRect)? {
    guard
      let info = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
    else { return nil }
    for item in info {
      guard
        (item[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid,
        (item[kCGWindowLayer as String] as? NSNumber)?.intValue == 0,
        let number = item[kCGWindowNumber as String] as? NSNumber,
        let bounds = item[kCGWindowBounds as String] as? [String: Any],
        let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary),
        frame.width >= 80, frame.height >= 80
      else { continue }
      return (CGWindowID(number.uint32Value), frame)
    }
    return nil
  }

  static func windowOCR() -> [String: Any] {
    let ws = NSWorkspace.shared
    guard let app = ws.frontmostApplication, let bundle = app.bundleIdentifier else {
      return ["error": "No active app"]
    }
    guard CGPreflightScreenCaptureAccess() else {
      _ = CGRequestScreenCaptureAccess()
      return ["error": "Allow TapAcross in System Settings → Privacy & Security → Screen Recording"]
    }
    guard let (id, frame) = frontWindowInfo(pid: app.processIdentifier) else {
      return ["error": "No app window to read"]
    }
    let path = (NSTemporaryDirectory() as NSString)
      .appendingPathComponent("tapacross-screen-\(UUID().uuidString).png")
    defer { try? FileManager.default.removeItem(atPath: path) }
    let task = Process()
    task.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    task.arguments = ["-x", "-o", "-l", String(id), path]
    let diagnostics = Pipe()
    task.standardError = diagnostics
    task.standardOutput = diagnostics
    do { try task.run() } catch { return ["error": "Screen capture could not run"] }
    task.waitUntilExit()
    guard task.terminationStatus == 0,
      let image = NSImage(contentsOfFile: path),
      let cg = image.cgImage(forProposedRect: nil, context: nil, hints: nil)
    else {
      let data = diagnostics.fileHandleForReading.readDataToEndOfFile()
      let message = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines)
      return ["error": message?.isEmpty == false ? message! : "Screen capture failed"]
    }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["zh-Hans", "en-US"]
    request.usesLanguageCorrection = false
    do {
      try VNImageRequestHandler(cgImage: cg, options: [:]).perform([request])
    } catch { return ["error": "Local screen OCR failed"] }
    let rows: [[Any]] = (request.results ?? []).compactMap { hit in
      guard let candidate = hit.topCandidates(1).first else { return nil }
      let box = hit.boundingBox
      return [
        candidate.string, Int((box.midX * 1000).rounded()),
        Int(((1 - box.midY) * 1000).rounded()),
      ]
    }
    return [
      "target": app.localizedName ?? bundle, "bundle": bundle, "window_id": id,
      "window_bounds": [frame.origin.x, frame.origin.y, frame.width, frame.height],
      "ocr": rows,
      "units": "[text,x,y] centre, top-left (0,0), bottom-right (1000,1000) of the front window. Use computer.clickPoint with arg \"x,y\".",
      "source": "window_screenshot_ocr", "verified": true,
    ]
  }
}
