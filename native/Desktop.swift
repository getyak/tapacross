import AppKit

// A persistent worker. The input vocabulary is closed, never passed to a shell.
enum Desktop {
    private static let apps = [
        "calculator": "com.apple.calculator", "clock": "com.apple.clock",
        "textedit": "com.apple.TextEdit", "safari":"com.apple.Safari",
        "chrome":"com.google.Chrome", "finder":"com.apple.finder",
        "store":"com.apple.AppStore"
    ]
    private static func wait(_ done: () -> Bool) -> Bool {
        let expiry = ProcessInfo.processInfo.systemUptime + 3
        while !done() && ProcessInfo.processInfo.systemUptime < expiry {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.008))
        }
        return done()
    }
    private static func run(_ cmd: String) -> [String:Any] {
        let ws = NSWorkspace.shared
        let failure = ["error":"Mac 未能核实操作，请检查前台窗口"]
        if cmd.hasPrefix("draft ") {
            guard let text = try? JSONDecoder().decode(String.self,from:Data(cmd.dropFirst(6).utf8)),
                  let base=FileManager.default.urls(for:.applicationSupportDirectory,in:.userDomainMask).first,
                  let editor=ws.urlForApplication(withBundleIdentifier:"com.apple.TextEdit") else {return failure}
            let folder=base.appendingPathComponent("Sidehand/Drafts")
            let url=folder.appendingPathComponent(UUID().uuidString+".txt")
            do {
                try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)
                try Data(text.utf8).write(to:url,options:.withoutOverwriting)
                guard try String(contentsOf:url,encoding:.utf8)==text else {return failure}
                ws.open([url],withApplicationAt:editor,configuration:NSWorkspace.OpenConfiguration())
                let visible=wait({ws.frontmostApplication?.bundleIdentifier=="com.apple.TextEdit"})
                return ["target":"已保存草稿","verified":true,"file":url.lastPathComponent,"editorActive":visible]
            } catch {return ["error":"无法核实草稿文件，请检查本地草稿目录"]}
        }
        if cmd == "front" {
            guard let name = ws.frontmostApplication?.localizedName else { return failure }
            return ["target":name,"verified":true]
        }
        if cmd == "hideCalculator" {
            guard let app = NSRunningApplication.runningApplications(withBundleIdentifier:"com.apple.calculator").first else {return ["error":"计算器没有运行"]}
            if !app.isHidden {_ = app.hide()}
            guard wait({NSRunningApplication(processIdentifier:app.processIdentifier)?.isHidden == true}) else {return ["error":"计算器未隐藏"]}
            return ["target":"计算器已隐藏","verified":true]
        }
        if cmd == "downloads" {
            guard let directory = FileManager.default.urls(for:.downloadsDirectory,in:.userDomainMask).first,
                  ws.open(directory), wait({ws.frontmostApplication?.bundleIdentifier == "com.apple.finder"}) else {return failure}
            return ["target":"Finder","verified":true,"requested":"Downloads"]
        }
        guard let id = apps[cmd], let url = ws.urlForApplication(withBundleIdentifier:id) else {
            return ["error":"未找到目标应用"]
        }
        if ws.frontmostApplication?.bundleIdentifier != id {
            let config = NSWorkspace.OpenConfiguration()
            config.activates = true
            var failed = false
            ws.openApplication(at:url,configuration:config) { _, error in
                if error != nil { DispatchQueue.main.async { failed = true } }
            }
            guard wait({failed || ws.frontmostApplication?.bundleIdentifier == id}), !failed else {return failure}
        }
        guard let app = ws.frontmostApplication, app.bundleIdentifier == id else { return failure }
        return ["target":app.localizedName ?? cmd, "bundle":id,"verified":true]
    }
    static func serve() {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        DispatchQueue.global().async {
            while let cmd = readLine() {
                DispatchQueue.main.sync {
                    autoreleasepool {
                        let result = run(cmd)
                        if var bytes = try? JSONSerialization.data(withJSONObject:result,options:[.sortedKeys]) {
                            bytes.append(10)
                            FileHandle.standardOutput.write(bytes)
                        }
                    }
                }
            }
            exit(0)
        }
        app.run()
    }
}
