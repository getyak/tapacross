import Foundation

enum PocketLink {
  static let bundle = "com.getyak.tapacross.pocket"
  struct Failure: LocalizedError {
    var message: String
    var errorDescription: String? { message }
  }
  static func transfer(root: URL, send: UUID?) throws -> Int {
    let fm = FileManager.default
    let base = fm.homeDirectoryForCurrentUser.appendingPathComponent(".local/share/iphone-use")
    func config(_ file: String) -> [String: Any]? {
      guard let d = try? Data(contentsOf: base.appendingPathComponent(file)) else { return nil }
      return try? JSONSerialization.jsonObject(with: d) as? [String: Any]
    }
    guard let id = config("config.json")?["udid"] as? String, !id.isEmpty else {
      throw Failure(message: "No test iPhone configured")
    }
    let fd = open(
      base.appendingPathComponent("operation.lock").path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
    guard fd >= 0 else { throw Failure(message: "Cannot connect to iPhone") }
    defer { close(fd) }
    guard flock(fd, LOCK_EX | LOCK_NB) == 0 else { throw Failure(message: "iPhone busy. Try later.") }
    let tmp = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(
      at: tmp, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? fm.removeItem(at: tmp) }
    func copy(_ direction: String, _ from: String, _ to: String) throws {
      guard config("screen-state.json")?["paused"] as? Bool == false else {
        throw Failure(message: "iPhone control paused")
      }
      let proc = Process()
      proc.executableURL = URL(fileURLWithPath: "/usr/bin/xcrun")
      proc.arguments = [
        "devicectl", "device", "copy", direction, "--device", id, "--domain-type",
        "appDataContainer", "--domain-identifier", bundle, "--source", from, "--destination", to,
      ]
      proc.standardOutput = FileHandle.nullDevice
      proc.standardError = FileHandle.nullDevice
      try proc.run()
      proc.waitUntilExit()
      if proc.terminationStatus != 0 { throw Failure(message: "Transfer unconfirmed. Check the connection and TapAcross installation.") }
    }
    if let send {
      let file = send.uuidString + ".tapnote"
      let local = root.appendingPathComponent(file)
      let remote = "Documents/" + file
      let check = tmp.appendingPathComponent(file)
      try copy("to", local.path, remote)
      try copy("from", remote, check.path)
      guard try Data(contentsOf: local) == Data(contentsOf: check) else {
        throw Failure(message: "Readback failed")
      }
      return 1
    }
    try copy("from", "Documents", tmp.appendingPathComponent("incoming").path)
    guard
      let files = fm.enumerator(
        at: tmp, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey])
    else { throw Failure(message: "Cannot read notes") }
    var count = 0
    for case let u as URL in files where u.pathExtension == "tapnote" {
      let meta = try u.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
      guard meta.isRegularFile == true, meta.isSymbolicLink != true,
        let id = UUID(uuidString: u.deletingPathExtension().lastPathComponent)
      else { continue }
      let data = try Data(contentsOf: u)
      let p = try JSONDecoder().decode(Page.self, from: data)
      guard p.version == id else { throw Failure(message: "Note verification failed") }
      let dest = root.appendingPathComponent(id.uuidString + ".tapnote")
      if fm.fileExists(atPath: dest.path) {
        guard try Data(contentsOf: dest) == data else { throw Failure(message: "Name conflict. Both originals kept.") }
        continue
      }
      let stage = root.appendingPathComponent(UUID().uuidString + ".partial")
      try data.write(to: stage, options: .atomic)
      try fm.moveItem(at: stage, to: dest)
      count += 1
    }
    return count
  }
}
