import Foundation

@main struct Pages {
  @MainActor static func main() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let book = Notebook(root: dir)
    book.blank()
    precondition(!book.save())
    book.page.body = "A draft"
    let incoming = Page(title: "Result", body: "Evidence", source: "iPhone", options: ["A", "B"])
    book.incoming(incoming, mode: 0, hold: false)
    precondition(book.page.body == "A draft" && book.pending.count == 1)
    book.page.marks = [Ink(kind: "marker", points: [10, 20, 30, 40], color: "gold")]
    precondition(book.save())
    let original = book.page
    precondition(book.save() && book.history.count == 1)
    book.edit()
    book.page.body = "Revision"
    precondition(book.save() && book.page.parent == original.version)
    let other = Notebook(root: dir)
    precondition(other.history.count == 2 && other.history.last == original)
    other.select(original)
    other.edit()
    other.page.body = "Offline revision"
    precondition(other.save() && other.page.parent == original.version)
    book.reload()
    book.reload()
    precondition(book.history.count == 3 && book.page.body == "Revision")
    book.incoming(incoming, mode: 0, hold: true)
    precondition(book.pending.count == 1 && book.page.body == "Revision")
    book.incoming(incoming, mode: 0, hold: false)
    precondition(book.choices == ["A", "B"] && book.pending.isEmpty && book.currentSaved == nil)
    precondition(book.save() && book.page.options == nil)
    try Data("bad".utf8).write(to: book.file(UUID()))
    book.reload()
    precondition(book.history.count == 4)
    print("PASS: drafts, options, concurrent branches, ink, idempotent import, malformed data")
  }
}
