import XCTest
@testable import MoldaviteCloud

final class FolderAccessTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("moldavite-folder-\(UUID().uuidString)", isDirectory: true)
            .appendingPathComponent("Dropbox Forges 🌿", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        FolderAccess.shared.setListener { _, _, _ in }
        FolderAccess.shared.resume()
        FolderAccess.shared.close(id: "test")
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    func testABookmarkReopensTheFolderAndCoversOnlyWhatIsInsideIt() throws {
        let bookmark = try FolderAccess.bookmark(for: root)
        let (url, _, _) = try FolderAccess.shared.open(id: "test", bookmark: bookmark, watch: false)
        XCTAssertEqual(FolderAccess.comparable(url.path), FolderAccess.comparable(root.path))

        XCTAssertTrue(FolderAccess.shared.covers(root.appendingPathComponent("Work/notes/Café.md")))
        let decomposed = root.path + "/Work/notes/Cafe\u{301}.md"
        XCTAssertTrue(FolderAccess.shared.covers(URL(fileURLWithPath: decomposed)))
        XCTAssertTrue(FolderAccess.shared.covers(URL(fileURLWithPath: "/private" + root.path)))
        XCTAssertFalse(FolderAccess.shared.covers(root.deletingLastPathComponent()))
        XCTAssertFalse(FolderAccess.shared.covers(URL(fileURLWithPath: root.path + " copy/a.md")))

        FolderAccess.shared.close(id: "test")
        XCTAssertFalse(FolderAccess.shared.covers(root.appendingPathComponent("Work/notes/a.md")))
    }

    func testAFolderThatIsGoneIsUnavailableNotRecreated() throws {
        let bookmark = try FolderAccess.bookmark(for: root)
        try FileManager.default.removeItem(at: root)
        XCTAssertThrowsError(try FolderAccess.shared.open(id: "test", bookmark: bookmark, watch: false)) { error in
            XCTAssertEqual(error.localizedDescription, FolderError.unavailable.localizedDescription)
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.path))
    }

    func testTheFolderListCanBeLeftOutOfBackups() throws {
        let store = root.appendingPathComponent("folder-forges.json")
        try Data("{}".utf8).write(to: store)
        XCTAssertNotEqual(try store.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
        try FolderAccess.excludeFromBackup(store)
        XCTAssertEqual(try store.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
    }

    func testAnOpenedFolderNamesItsVolume() throws {
        let volume = FolderAccess.volume(of: root)
        XCTAssertNotNil(volume)
        XCTAssertEqual(volume, FolderAccess.volume(of: root.appendingPathComponent("..")))
    }

    func testUnreadableBookmarkDataIsUnavailable() {
        XCTAssertThrowsError(try FolderAccess.shared.open(id: "test", bookmark: Data("nope".utf8), watch: false))
    }

    func testRelativePathsAreNormalizedAndStayInside() {
        let child = URL(fileURLWithPath: "/private" + root.path + "/Work/notes/Cafe\u{301} plan.md")
        XCTAssertEqual(FolderAccess.relativePath(of: child, under: root), "Work/notes/Café plan.md")
        XCTAssertNil(FolderAccess.relativePath(of: root, under: root))
        XCTAssertNil(FolderAccess.relativePath(of: URL(fileURLWithPath: root.path + "x/a.md"), under: root))
    }

    func testCoordinatedChangesUnderTheFolderAreReported() throws {
        let heard = expectation(description: "presenter heard the write")
        heard.assertForOverFulfill = false
        let lock = NSLock()
        var paths: [String] = []
        FolderAccess.shared.setListener { id, _, event in
            guard id == "test", case .changed(let changed) = event else { return }
            lock.lock()
            paths.append(contentsOf: changed)
            lock.unlock()
            if changed.contains("Work/notes/new.md") { heard.fulfill() }
        }
        let notes = root.appendingPathComponent("Work/notes", isDirectory: true)
        try FileManager.default.createDirectory(at: notes, withIntermediateDirectories: true)
        _ = try FolderAccess.shared.open(id: "test", bookmark: FolderAccess.bookmark(for: root), watch: true)

        let note = notes.appendingPathComponent("new.md")
        var error: NSError?
        NSFileCoordinator(filePresenter: nil).coordinate(writingItemAt: note, options: [], error: &error) { url in
            try? Data("from another app".utf8).write(to: url)
        }
        XCTAssertNil(error)
        wait(for: [heard], timeout: 10)
        lock.lock()
        XCTAssertTrue(paths.allSatisfy { !$0.hasPrefix("/") })
        lock.unlock()
    }

    private func presenting(_ url: URL) -> Bool {
        NSFileCoordinator.filePresenters.contains {
            $0.presentedItemURL.map { FolderAccess.comparable($0.path) } == FolderAccess.comparable(url.path)
        }
    }

    func testPresentersLeaveInTheBackgroundAndReturnInTheForeground() throws {
        FolderAccess.shared.setListener { _, _, _ in }
        _ = try FolderAccess.shared.open(id: "test", bookmark: FolderAccess.bookmark(for: root), watch: true)
        XCTAssertTrue(presenting(root))

        FolderAccess.shared.suspend()
        XCTAssertFalse(presenting(root))
        XCTAssertTrue(FolderAccess.shared.isOpen(id: "test"))

        FolderAccess.shared.resume()
        XCTAssertTrue(presenting(root))
        FolderAccess.shared.close(id: "test")
        XCTAssertFalse(presenting(root))
    }

    func testAFolderOpenedInTheBackgroundIsWatchedOnlyOnReturn() throws {
        FolderAccess.shared.setListener { _, _, _ in }
        FolderAccess.shared.suspend()
        _ = try FolderAccess.shared.open(id: "test", bookmark: FolderAccess.bookmark(for: root), watch: true)
        XCTAssertFalse(presenting(root))
        FolderAccess.shared.resume()
        XCTAssertTrue(presenting(root))
    }

    func testAFolderThatWentAwayInTheBackgroundIsReportedLostOnReturn() throws {
        let lost = expectation(description: "lost on return")
        FolderAccess.shared.setListener { id, _, event in
            if id == "test", case .lost = event { lost.fulfill() }
        }
        _ = try FolderAccess.shared.open(id: "test", bookmark: FolderAccess.bookmark(for: root), watch: true)
        FolderAccess.shared.suspend()
        try FileManager.default.removeItem(at: root)
        FolderAccess.shared.resume()
        wait(for: [lost], timeout: 5)
        XCTAssertFalse(presenting(root))
    }

    // An event queued by a closed opening must not end the next one.
    func testEventsNameTheOpeningThatHeardThem() throws {
        var heard: [UInt64] = []
        let lost = expectation(description: "lost on return")
        FolderAccess.shared.setListener { id, generation, event in
            if id == "test", case .lost = event {
                heard.append(generation)
                lost.fulfill()
            }
        }
        let bookmark = try FolderAccess.bookmark(for: root)
        let first = try FolderAccess.shared.open(id: "test", bookmark: bookmark, watch: true).generation
        FolderAccess.shared.close(id: "test")
        let second = try FolderAccess.shared.open(id: "test", bookmark: bookmark, watch: true).generation
        XCTAssertNotEqual(first, second)
        XCTAssertEqual(try FolderAccess.shared.open(id: "test", bookmark: bookmark, watch: true).generation, second)

        FolderAccess.shared.suspend()
        try FileManager.default.removeItem(at: root)
        FolderAccess.shared.resume()
        wait(for: [lost], timeout: 5)
        XCTAssertEqual(heard, [second])
    }

    // A provider's dataless file can't be made here; a file whose bytes
    // can't be read as a regular file goes through the same check.
    func testAnExistingFileWithoutReadableBytesIsPendingNotLocal() throws {
        let fifo = root.appendingPathComponent("plan.md")
        XCTAssertEqual(mkfifo(fifo.path, 0o600), 0)
        let item = try CloudDocuments.inspect(url: fifo, path: "plan.md")
        XCTAssertEqual(item.downloadState, .pending)
        XCTAssertThrowsError(try requireLocalContents(item, at: fifo, inFolder: true))
    }

    func testAnUndownloadedNoteInAFolderIsPendingNotMissing() throws {
        let item = CloudItem(path: "notes/a.md", isDirectory: false, downloadState: .pending,
                             isDownloading: false, isUploading: false, hasConflicts: false, error: nil)
        let url = root.appendingPathComponent("notes/a.md")
        XCTAssertThrowsError(try requireLocalContents(item, at: url, inFolder: true)) { error in
            XCTAssertEqual(error.localizedDescription, "This note hasn't downloaded to this device yet.")
        }
        let missing = CloudItem(path: "notes/a.md", isDirectory: false, downloadState: .missing,
                                isDownloading: false, isUploading: false, hasConflicts: false, error: nil)
        XCTAssertNoThrow(try requireLocalContents(missing, at: url, inFolder: true))
    }
}
