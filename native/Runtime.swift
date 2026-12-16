import Foundation

final class Runtime {
  private var children: [Process] = []
  private var liveDirectory: URL?

  private func launch(_ url: URL, _ args: [String], _ env: [String: String]) throws {
    let process = Process()
    process.executableURL = url
    process.arguments = args
    process.environment = env
    process.standardError = FileHandle.nullDevice
    process.standardOutput = FileHandle.nullDevice
    try process.run()
    children.append(process)
  }

  private func startRouter(_ env: [String: String]) throws -> String? {
    let fm = FileManager.default
    let model = fm.homeDirectoryForCurrentUser.appendingPathComponent(
      ".cache/sidehand/live/qwen.gguf")
    guard env["SIDEHAND_LIVE"] != "0", fm.isReadableFile(atPath: model.path),
      let binary = ["/opt/homebrew/bin/llama-server", "/usr/local/bin/llama-server"].first(where: {
        fm.isExecutableFile(atPath: $0)
      })
    else { return nil }
    // Keep the socket short enough for sockaddr_un and private to this launch.
    let dir = URL(fileURLWithPath: "/tmp/sidehand-" + UUID().uuidString)
    try fm.createDirectory(
      at: dir, withIntermediateDirectories: false,
      attributes: [.posixPermissions: 0o700])
    liveDirectory = dir
    let socket = dir.appendingPathComponent("local.sock").path
    try launch(
      URL(fileURLWithPath: binary),
      [
        "-m", model.path, "--host", socket, "-np", "9", "-c", "9216", "-b", "256", "-ub", "128", "-t", "3",
        "-ngl", "99", "--no-webui", "--log-disable", "-cram", "0",
      ], env)
    return socket
  }

  func start() throws {
    guard let base = Bundle.main.executableURL?.deletingLastPathComponent(),
      let script = Bundle.main.url(forResource: "speech", withExtension: "sh")
    else { throw CocoaError(.fileNoSuchFile) }
    var env = ProcessInfo.processInfo.environment
    env["PATH"] = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    var speechEnvironment = env
    speechEnvironment["SIDEHAND_PRELOAD_ASR"] = SpeechMode.read() == .realtime ? "0" : "1"
    try launch(script, [], speechEnvironment)
    env["SIDEHAND_LIVE_SOCKET"] = try? startRouter(env)
    try launch(base.appendingPathComponent("sidehand-engine"), ["serve"], env)
  }
  func stop() {
    for p in children.reversed() where p.isRunning { p.terminate() }
    children.removeAll()
    if let dir = liveDirectory { try? FileManager.default.removeItem(at: dir) }
    liveDirectory = nil
  }
}
