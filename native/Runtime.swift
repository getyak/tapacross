import Foundation
// Reuse an existing controller or own the lifecycle of both local children.
final class Runtime {
    private var children:[Process]=[]
    func start() throws {
        guard let base=Bundle.main.executableURL?.deletingLastPathComponent(),
              let script=Bundle.main.url(forResource:"speech",withExtension:"sh") else {throw CocoaError(.fileNoSuchFile)}
        var env=ProcessInfo.processInfo.environment
        env["PATH"]="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        for (url,args) in [(script,[String]()),(base.appendingPathComponent("sidehand-engine"),["serve"])] {
            let process=Process()
            process.executableURL=url
            process.arguments=args;process.environment=env
            process.standardError=FileHandle.nullDevice
            process.standardOutput=FileHandle.nullDevice
            try process.run()
            children.append(process)
        }
    }
    func stop() {
        for p in children.reversed() where p.isRunning {p.terminate()}
        children.removeAll()
    }
}
