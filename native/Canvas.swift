import SwiftUI

// A page is immutable on disk. Edits fork the selected revision on either device.
struct Ink: Identifiable, Codable, Equatable {
  var id = UUID().uuidString
  var kind: String
  var points: [CGFloat]
  var text = ""
  var color = "teal"
  var width: CGFloat = 3
  var icon: String?
  var straight: Bool?
  var speed: Double?
  var keep: Bool?
  var tint: Color {
    switch color.lowercased() {
    case "gold", "yellow": return Color(red: 0.96, green: 0.68, blue: 0.08)
    case "red": return .red
    case "orange": return .orange
    case "blue": return .blue
    case "purple": return .purple
    case "black": return .primary
    default:
      if color.hasPrefix("#"), color.count == 7, let c = UInt64(color.dropFirst(), radix: 16) {
        return Color(
          red: Double(c >> 16) / 255, green: Double((c >> 8) & 255) / 255,
          blue: Double(c & 255) / 255)
      }
      return Color(red: 0.06, green: 0.57, blue: 0.49)
    }
  }
}
struct Page: Identifiable, Codable, Equatable {
  var id = UUID()
  var version = UUID()
  var parent: UUID?
  var date = Date()
  var title = ""
  var body = ""
  var source = "Mac"
  var marks = [Ink]()
  var options: [String]?
  var author: String?
  var heading: String {
    title.isEmpty ? String(body.prefix(42)).components(separatedBy: "\n")[0] : title
  }
}
struct InkLayer: View {
  let marks: [Ink]
  var animate = false
  @State private var start = Date()
  @State private var finished = false
  var body: some View {
    TimelineView(
      .animation(
        minimumInterval: 1 / 40,
        paused: finished || !animate
          || !marks.contains(where: { $0.kind == "pen" || $0.kind == "marker" }))
    ) { clock in
      Canvas { g, size in
        for m in marks {
          let p = m.points
          guard p.count >= 2 else { continue }
          let pt: (Int) -> CGPoint = { i in
            CGPoint(x: p[i] * size.width / 1000, y: p[i + 1] * size.height / 1000)
          }
          let a = pt(0)
          let b = p.count >= 4 ? pt(2) : a
          let rect = CGRect(
            x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
          let tint = m.tint
          let width = max(1, min(m.width, 32))
          var path = Path()
          switch m.kind {
          case "highlight", "box", "ellipse", "circle":
            path =
              ["ellipse", "circle"].contains(m.kind)
              ? Path(ellipseIn: rect) : Path(roundedRect: rect, cornerRadius: 6)
            g.fill(path, with: .color(tint.opacity(m.kind == "highlight" ? 0.26 : 0.06)))
          case "line", "arrow":
            path.move(to: a)
            let mid = CGPoint(
              x: (a.x + b.x) / 2,
              y: (a.y + b.y) / 2 - (m.straight == true || m.kind == "line" ? 0 : 18))
            path.addQuadCurve(to: b, control: mid)
            if m.kind == "arrow" {
              let angle = atan2(b.y - mid.y, b.x - mid.x)
              for t in [angle + 0.54, angle - 0.54] {
                path.move(to: b)
                path.addLine(to: CGPoint(x: b.x - 12 * cos(t), y: b.y - 12 * sin(t)))
              }
            }
          case "step", "label", "text", "card", "answer":
            let content = Text(
              (try? AttributedString(
                markdown: m.text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
              )) ?? AttributedString(m.text)
            ).font(.system(size: m.kind == "step" ? 13 : 15, weight: .medium)).foregroundColor(
              m.kind == "text" ? tint : .white)
            let label = g.resolve(content)
            let icon = m.icon.map { _ in CGFloat(20) } ?? 0
            let measure = label.measure(
              in: CGSize(width: max(40, min(size.width - 36 - icon, 272)), height: size.height))
            let w = max(26, measure.width + 20 + icon)
            let h = max(26, measure.height + 10)
            let box = CGRect(
              x: max(0, min(a.x - (m.kind == "step" ? w / 2 : 0), size.width - w)),
              y: max(0, min(a.y - (m.kind == "step" ? h / 2 : 0), size.height - h)), width: w,
              height: h)
            if m.kind != "text" {
              g.fill(
                Path(roundedRect: box, cornerRadius: m.kind == "step" ? 14 : 9), with: .color(tint))
            }
            if let icon = m.icon {
              g.draw(Image(systemName: icon), at: CGPoint(x: box.minX + 15, y: box.midY))
            }
            g.draw(
              label,
              in: CGRect(
                x: box.minX + 10 + icon, y: box.minY + 5, width: measure.width + 1,
                height: measure.height + 1))
          default:
            path.move(to: a)
            if p.count == 2 { path.addLine(to: CGPoint(x: a.x + 0.1, y: a.y)) }
            for i in stride(from: 2, to: p.count - 1, by: 2) { path.addLine(to: pt(i)) }
            if animate && ["marker", "pen"].contains(m.kind) {
              path = path.trimmedPath(
                from: 0, to: min(1, max(0, clock.date.timeIntervalSince(start) * (m.speed ?? 1))))
            }
          }
          g.stroke(
            path, with: .color(tint.opacity(m.kind == "marker" ? 0.37 : 1)),
            style: StrokeStyle(
              lineWidth: m.kind == "marker" ? max(14, width) : width, lineCap: .round,
              lineJoin: .round))
        }
      }
    }.allowsHitTesting(false).task {
      if animate {
        try? await Task.sleep(for: .seconds(marks.map { 1 / max(0.1, $0.speed ?? 1) }.max() ?? 1))
        finished = true
      }
    }
  }
}

@MainActor final class Notebook: ObservableObject {
  @Published var page = Page(source: Notebook.device)
  @Published var history = [Page]()
  @Published var tab = 0
  @Published var message = ""
  @Published var edited = false
  @Published var choices = [String]()
  @Published var busy = false
  @Published var pending = [Page]()
  @Published var pinned = false
  @Published var typing = false
  @Published var jobs = [[String: String]]()
  var onAction: ((String) -> Void)?
  var root: URL
  var currentSaved: UUID?
  init(root: URL? = nil) {
    #if os(iOS)
      let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    #else
      let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("Sidehand/Pages")
    #endif
    self.root = root ?? dir
    do {
      try FileManager.default.createDirectory(
        at: self.root, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    } catch { message = error.localizedDescription }
    reload()
    if let mostRecent = history.first { select(mostRecent) } else { tab = 2 }
  }
  func reload() {
    do {
      let files = try FileManager.default.contentsOfDirectory(
        at: root, includingPropertiesForKeys: nil
      ).filter { $0.pathExtension == "tapnote" }
      let seen = Set(history.map { $0.version })
      let fresh = files.compactMap { url -> Page? in
        guard let id = UUID(uuidString: url.deletingPathExtension().lastPathComponent),
          !seen.contains(id),
          let data = try? Data(contentsOf: url),
          let item = try? JSONDecoder().decode(Page.self, from: data), item.version == id
        else { return nil }
        return item
      }
      if !fresh.isEmpty { history = (history + fresh).sorted { $0.date > $1.date } }
    } catch { message = error.localizedDescription }
  }
  func select(_ p: Page) {
    page = p
    currentSaved = p.version
    edited = false
    tab = p.body.isEmpty && !p.marks.isEmpty ? 1 : 0
    message = ""
    choices = p.options ?? []
    pending.removeAll { $0.version == p.version }
  }
  func incoming(_ p: Page, mode: Int, hold: Bool) {
    if hold || edited || typing {
      pending.removeAll { $0.id == p.id }
      pending.insert(p, at: 0)
      return
    }
    select(p)
    currentSaved = nil
    tab = mode
  }
  func edit() {
    edited = true
    message = ""
  }
  func blank() {
    if edited && (!page.body.isEmpty || !page.title.isEmpty || !page.marks.isEmpty) && !save() {
      return
    }
    select(Page(source: Self.device))
    currentSaved = nil
    tab = 0
    edited = true
  }
  static var device: String {
    #if os(iOS)
      return "iPhone"
    #else
      return "Mac"
    #endif
  }
  func file(_ id: UUID) -> URL { root.appendingPathComponent(id.uuidString + ".tapnote") }
  @discardableResult func save() -> Bool {
    if !edited, currentSaved == page.version,
      FileManager.default.fileExists(atPath: file(page.version).path)
    {
      message = "Saved to " + Self.device
      return true
    }
    guard !page.title.isEmpty || !page.body.isEmpty || !page.marks.isEmpty else {
      message = "Add text or a stroke first"
      return false
    }
    do {
      var p = page
      p.options = nil
      choices = []
      p.author = Self.device
      p.parent = currentSaved
      p.version = UUID()
      p.date = Date()
      if p.title.isEmpty { p.title = p.body.isEmpty ? "Board" : p.heading }
      let data = try JSONEncoder().encode(p)
      try data.write(to: file(p.version), options: .atomic)
      guard try Data(contentsOf: file(p.version)) == data else {
        throw CocoaError(.fileReadCorruptFile)
      }
      history.insert(p, at: 0)
      page = p
      currentSaved = p.version
      edited = false
      message = "Saved to " + Self.device
      return true
    } catch {
      message = error.localizedDescription
      return false
    }
  }
}

struct Sketch: View {
  @ObservedObject var book: Notebook
  @State private var tool = "pen"
  @State private var current: Ink?
  @State private var color = "teal"
  @State private var redo = [Ink]()
  var body: some View {
    VStack(spacing: 14) {
      GeometryReader { geo in
        ZStack {
          RoundedRectangle(cornerRadius: 14).fill(Color.primary.opacity(0.035))
          Canvas { g, s in
            for x in stride(from: 12.0, to: s.width, by: 18) {
              for y in stride(from: 12.0, to: s.height, by: 18) {
                g.fill(
                  Path(ellipseIn: CGRect(x: x, y: y, width: 1.4, height: 1.4)),
                  with: .color(.secondary.opacity(0.32)))
              }
            }
          }
          InkLayer(marks: book.page.marks + (current.map { [$0] } ?? []))
        }.contentShape(Rectangle()).clipShape(RoundedRectangle(cornerRadius: 14))
          .gesture(
            DragGesture(minimumDistance: 0).onChanged { v in
              func xy(_ a: CGPoint) -> [CGFloat] {
                [
                  min(1000, max(0, a.x * 1000 / max(1, geo.size.width))),
                  min(1000, max(0, a.y * 1000 / max(1, geo.size.height))),
                ]
              }
              if current == nil {
                current = Ink(kind: tool, points: xy(v.startLocation), color: color)
              }
              if ["pen", "marker"].contains(tool) {
                current?.points += xy(v.location)
              } else {
                current?.points = xy(v.startLocation) + xy(v.location)
              }
            }.onEnded { _ in
              if let m = current {
                book.edit()
                book.page.marks.append(m)
                redo = []
              }
              current = nil
            })
      }.aspectRatio(0.88, contentMode: .fit)
      HStack(spacing: 13) {
        ForEach(["pen", "marker", "arrow", "box", "ellipse"], id: \.self) { x in
          Button {
            tool = x
          } label: {
            Image(
              systemName: [
                "pen": "pencil.tip", "marker": "highlighter", "arrow": "arrow.up.right",
                "box": "square", "ellipse": "circle",
              ][x]!
            ).frame(width: 25, height: 30).foregroundStyle(
              tool == x ? Color.accentColor : .secondary)
          }.accessibilityLabel(x)
        }
        Spacer()
        Button {
          if let m = book.page.marks.popLast() {
            redo.append(m)
            book.edit()
          }
        } label: {
          Image(systemName: "arrow.uturn.backward")
        }.disabled(book.page.marks.isEmpty).accessibilityLabel("Undo")
        Button {
          if let m = redo.popLast() {
            book.page.marks.append(m)
            book.edit()
          }
        } label: {
          Image(systemName: "arrow.uturn.forward")
        }.disabled(redo.isEmpty).accessibilityLabel("Redo")
      }.buttonStyle(.plain)
      HStack(spacing: 16) {
        ForEach(["teal", "gold", "red", "blue", "purple", "black"], id: \.self) { c in
          Button {
            color = c
          } label: {
            Circle().fill(Ink(kind: "", points: [], color: c).tint).frame(width: 19, height: 19)
              .padding(3).overlay(Circle().stroke(Color.secondary.opacity(color == c ? 0.7 : 0)))
          }.accessibilityLabel(c)
        }
      }.buttonStyle(.plain)
    }.onChange(of: book.page.version) { _, _ in redo = [] }
  }
}

struct DeskView: View {
  @ObservedObject var book: Notebook
  @State private var writing = false
  @State private var discard = false
  private var text: Binding<String> {
    Binding(
      get: { book.page.body },
      set: {
        book.page.body = $0
        book.edit()
      })
  }
  private var title: Binding<String> {
    Binding(
      get: { book.page.title },
      set: {
        book.page.title = $0
        book.edit()
      })
  }
  private func symbol(_ name: String, _ help: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) {
      Image(systemName: name).font(.system(size: 15, weight: .medium)).frame(width: 30, height: 32)
    }.buttonStyle(.plain).help(help).accessibilityLabel(help)
  }
  private func open(_ p: Page) {
    if book.edited
      && (!book.page.body.isEmpty || !book.page.title.isEmpty || !book.page.marks.isEmpty)
      && !book.save()
    {
      return
    }
    let draft = book.pending.contains { $0.version == p.version }
    book.select(p)
    writing = false
    if draft { book.currentSaved = nil }
  }
  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: 7) {
        Image(systemName: "rectangle.stack.fill").foregroundStyle(Color.accentColor)
        Text("TapAcross").font(.system(size: 16, weight: .semibold))
        if !book.pending.isEmpty {
          Button("\(book.pending.count) new items") { book.tab = 2 }.buttonStyle(.plain).foregroundStyle(
            Color.accentColor)
        }
        Spacer()
        #if os(macOS)
          symbol("text.viewfinder", "Read phone screen") { book.onAction?("scan") }.disabled(book.busy)
          symbol("iphone", "Toggle iPhone") { book.onAction?("mirror") }
          symbol(book.pinned ? "pin.fill" : "pin", "Pin reader") { book.pinned.toggle() }
        #endif
        symbol("square.and.pencil", "New note") {
          book.blank()
          writing = true
        }
        #if os(macOS)
          symbol("xmark", "Hide reader") { book.onAction?("hide") }
        #endif
      }.padding(.bottom, 14)
      HStack(spacing: 20) {
        ForEach(
          Array(["Read", "Board", "Notes", "Tasks"].prefix(Notebook.device == "Mac" ? 4 : 3).enumerated()),
          id: \.offset
        ) { i, label in
          Button {
            book.tab = i
          } label: {
            VStack(spacing: 9) {
              Text(label).font(.system(size: 15, weight: book.tab == i ? .semibold : .regular))
                .foregroundStyle(book.tab == i ? Color.primary : .secondary)
              Capsule().fill(book.tab == i ? Color.accentColor : .clear).frame(width: 31, height: 3)
            }
          }.buttonStyle(.plain)
        }
        Spacer()
      }
      Divider()
      if book.tab == 2 {
        ScrollView {
          LazyVStack(alignment: .leading, spacing: 0) {
            if book.pending.isEmpty && book.history.isEmpty {
              VStack(spacing: 16) {
                Image(systemName: "pencil.and.outline").font(.system(size: 36)).foregroundStyle(
                  Color.accentColor)
                Text("No notes yet").font(.headline)
                Button("New note") {
                  book.blank()
                  writing = true
                }.buttonStyle(.bordered)
              }.frame(maxWidth: .infinity).padding(.top, 90)
            }
            ForEach(book.pending + book.history, id: \.version) { p in
              Button {
                open(p)
              } label: {
                VStack(alignment: .leading, spacing: 7) {
                  HStack {
                    Text(p.heading.isEmpty ? "Board" : p.heading).font(
                      .system(size: 16, weight: .semibold)
                    ).lineLimit(1)
                    Spacer()
                    if !p.marks.isEmpty {
                      Image(systemName: "scribble.variable").foregroundStyle(Color.accentColor)
                    }
                  }
                  if !p.body.isEmpty {
                    Text(
                      (try? AttributedString(
                        markdown: p.body,
                        options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
                        ?? AttributedString(p.body)
                    ).font(.system(size: 14)).foregroundStyle(.secondary).lineLimit(2)
                  }
                  HStack {
                    Text(
                      book.pending.contains { $0.version == p.version }
                        ? "Unsaved · " + p.source : (p.author ?? p.source)
                    ).lineLimit(1)
                    if !p.marks.isEmpty { Text("·  " + String(p.marks.count) + " strokes") }
                    Spacer()
                    Text(
                      p.date.formatted(
                        .dateTime.month(.twoDigits).day(.twoDigits).hour().minute().second()))
                  }.font(.caption).foregroundStyle(Color.accentColor)
                }.padding(.vertical, 16).contentShape(Rectangle())
              }.buttonStyle(.plain)
              Divider()
            }
          }
        }.frame(maxHeight: .infinity)
      } else if book.tab == 3 {
        ScrollView {
          VStack(alignment: .leading, spacing: 14) {
            if book.jobs.isEmpty { Text("No background tasks").foregroundStyle(.secondary).padding(.top, 30) }
            ForEach(book.jobs, id: \.self) { row in
              VStack(alignment: .leading, spacing: 8) {
                Text(row["text"] ?? "").font(.headline)
                Text(row["status"] ?? "").foregroundStyle(.secondary)
                if let answer = row["answer"], !answer.isEmpty {
                  Text(answer).textSelection(.enabled)
                }
                if let id = row["id"] {
                  if row["phase"] == "running" {
                    Button("Stop task") { book.onAction?("stop:" + id) }
                  } else if row["phase"] != "done" {
                    Button("Resume task") { book.onAction?("resume:" + id) }
                  }
                }
              }.frame(maxWidth: .infinity, alignment: .leading)
              Divider()
            }
          }.padding(.vertical, 16)
        }.frame(maxHeight: .infinity)
      } else {
        HStack {
          Label(
            book.page.source,
            systemImage: book.page.source.contains("iPhone") ? "iphone" : "doc.text"
          )
          .font(.system(size: 12, weight: .medium)).foregroundStyle(Color.accentColor).lineLimit(1)
          Spacer()
          if book.tab == 0 {
            #if os(macOS)
              if !writing && !book.page.body.isEmpty {
                Button("Summarize") { book.onAction?("summarize") }.help("Summarize this page with ChatGPT").buttonStyle(
                  .plain
                ).foregroundStyle(Color.accentColor)
              }
            #endif
            Button(writing ? "Preview" : "Edit") { writing.toggle() }.buttonStyle(.plain).foregroundStyle(
              .secondary)
          }
        }.padding(.top, 16).padding(.bottom, 12)
        if writing && book.tab == 0 {
          TextField("Title", text: title).font(.system(size: 21, weight: .semibold)).textFieldStyle(
            .plain)
          TextEditor(text: text).font(.system(size: 16)).lineSpacing(6).scrollContentBackground(
            .hidden
          ).padding(.top, 10).frame(maxHeight: .infinity)
        } else if book.tab == 1 {
          Text(book.page.heading.isEmpty ? "Write freely" : book.page.heading).font(.headline).lineLimit(1)
          Sketch(book: book).padding(.vertical, 12).frame(maxHeight: .infinity)
        } else {
          ScrollView {
            VStack(alignment: .leading, spacing: 14) {
              if !book.page.title.isEmpty && book.page.title != book.page.body {
                Text(book.page.title).font(.system(size: 22, weight: .bold)).fixedSize(
                  horizontal: false, vertical: true)
              }
              if book.page.body.isEmpty && book.page.marks.isEmpty {
                Button("Start writing") { writing = true }.buttonStyle(.bordered)
              }
              ForEach(
                Array(
                  book.page.body.components(separatedBy: "\n").filter { !$0.isEmpty }.enumerated()),
                id: \.offset
              ) { _, s in
                Text(
                  (try? AttributedString(
                    markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
                    ?? AttributedString(s)
                )
                .font(.system(size: 16)).lineSpacing(6).fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
              }
              if !book.page.marks.isEmpty {
                Button {
                  book.tab = 1
                } label: {
                  InkLayer(marks: book.page.marks).aspectRatio(0.88, contentMode: .fit).background(
                    RoundedRectangle(cornerRadius: 12).fill(Color.primary.opacity(0.04)))
                }.buttonStyle(.plain)
              }
              ForEach(Array(book.choices.enumerated()), id: \.offset) { i, s in
                Button {
                  book.onAction?("choose:" + s)
                } label: {
                  HStack {
                    Text("\(i+1)").bold()
                    Text(s)
                    Spacer()
                    Image(systemName: "chevron.right")
                  }.padding(12).background(
                    RoundedRectangle(cornerRadius: 12).fill(Color.accentColor.opacity(0.11)))
                }.buttonStyle(.plain)
              }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 16)
          }.frame(maxHeight: .infinity)
        }
      }
      Divider()
      HStack(spacing: 8) {
        if book.busy { ProgressView().controlSize(.small) }
        Text(
          book.message.isEmpty
            ? (book.edited ? "Draft" : book.tab == 2 ? "\(book.history.count) versions" : "") : book.message
        ).font(.caption).lineLimit(2).foregroundStyle(.secondary).help(book.message)
        Spacer()
        if book.edited { symbol("trash", "Discard draft") { discard = true } }
        #if os(macOS)
          if book.tab == 2 {
            Button("Import from iPhone") { book.onAction?("pull") }.disabled(book.busy)
          } else if book.tab != 3 {
            Button("Save to iPhone") { book.onAction?("push") }.disabled(book.busy)
          }
        #endif
        if book.tab < 2 {
          Button(Notebook.device == "Mac" ? "Save to Mac" : "Save") {
            if book.save() {
              writing = false
              book.onAction?("saved")
            }
          }.buttonStyle(.borderedProminent).controlSize(.large)
        }
      }.padding(.top, 12)
    }
    .padding(.horizontal, 20).padding(.vertical, 16)
    .tint(Color(red: 0.035, green: 0.49, blue: 0.41))
    .accentColor(Color(red: 0.035, green: 0.49, blue: 0.41))
    .onChange(of: book.page.version) { _, _ in writing = book.edited }
    .onChange(of: writing) { _, on in book.typing = on }
    .confirmationDialog("Discard unsaved changes?", isPresented: $discard) {
      Button("Discard changes", role: .destructive) {
        book.edited = false
        writing = false
        if let item = book.history.first {
          book.select(item)
        } else {
          book.select(Page())
          book.currentSaved = nil
          book.tab = 2
        }
      }
    }
  }
}
