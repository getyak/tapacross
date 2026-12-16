import SwiftUI

@main struct Pocket: App {
  @StateObject private var book = Notebook()
  @Environment(\.scenePhase) var phase
  var body: some Scene {
    WindowGroup {
      DeskView(book: book)
        .background(Color(uiColor: .systemBackground))
        .onChange(of: phase) { _, p in
          if p == .background && book.edited { _ = book.save() }
        }
        .task(id: phase) {
          guard phase == .active else { return }
          while !Task.isCancelled {
            let version = book.history.first?.version
            book.reload()
            if let latest = book.history.first, latest.version != version {
              if book.tab == 2 && !book.edited {
                book.select(latest)
              } else {
                book.message = "New content received. Open Notes to view it."
              }
            }
            do { try await Task.sleep(for: .seconds(2)) } catch { return }
          }
        }
    }
  }
}
