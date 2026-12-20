import Foundation
import XCTest
@testable import MoldaviteCloud

final class CloudSessionTests: XCTestCase {
    func testUnavailableAndUninitializedSessionsNeverReturnALocalRoot() throws {
        let session = CloudSession()
        XCTAssertThrowsError(try session.root())
        let documents = CloudDocuments(root: URL(fileURLWithPath: "/tmp/cloud-session"))
        session.bind(documents)
        XCTAssertThrowsError(try session.root())
        session.apply(CloudChange(kind: "initial", items: [], removed: []), from: documents)
        XCTAssertEqual(try session.root(), documents.root)
        session.apply(CloudChange(kind: "accountChanged", items: [], removed: []), from: documents)
        XCTAssertThrowsError(try session.root())
    }

    func testAnOldQueryCannotInitializeAReplacementAccount() throws {
        let session = CloudSession()
        let first = CloudDocuments(root: URL(fileURLWithPath: "/tmp/first-cloud"))
        let second = CloudDocuments(root: URL(fileURLWithPath: "/tmp/second-cloud"))
        session.bind(first)
        session.bind(second)
        session.apply(CloudChange(kind: "initial", items: [], removed: []), from: first)
        XCTAssertThrowsError(try session.root())
        session.apply(CloudChange(kind: "initial", items: [], removed: []), from: second)
        XCTAssertEqual(try session.root(), second.root)
    }

    func testMetadataOnlyNamesCannotBeCreatedUntilTheirContentsArrive() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let documents = CloudDocuments(root: root)
        let session = CloudSession()
        session.bind(documents)
        let remote = CloudItem(path: "note.md", isDirectory: false, downloadState: .pending, isDownloading: false,
                               isUploading: false, hasConflicts: false, error: nil)
        session.apply(CloudChange(kind: "initial", items: [remote], removed: []), from: documents)
        let path = try documents.url(for: "note.md")
        XCTAssertFalse(FileManager.default.fileExists(atPath: path.path))
        XCTAssertThrowsError(try session.validateAccess(to: path))
        try Data("downloaded body".utf8).write(to: path)
        XCTAssertNoThrow(try session.validateAccess(to: path))
        XCTAssertNoThrow(try session.validateAccess(to: documents.url(for: "new-note.md")))
    }
    func testAPrivatePrefixedURLCannotSkipTheRemoteNameCheck() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            .resolvingSymlinksInPath()
        XCTAssertTrue(root.path.hasPrefix("/var/"), root.path)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let privateRoot = URL(fileURLWithPath: "/private" + root.path)
        for documents in [CloudDocuments(root: root), CloudDocuments(root: privateRoot)] {
            let session = CloudSession()
            session.bind(documents)
            let remote = CloudItem(path: "note.md", isDirectory: false, downloadState: .pending,
                                   isDownloading: false, isUploading: false, hasConflicts: false, error: nil)
            session.apply(CloudChange(kind: "initial", items: [remote], removed: []), from: documents)
            for base in [root, privateRoot] {
                XCTAssertThrowsError(try session.validateAccess(to: base.appendingPathComponent("note.md")),
                                     base.path) { error in
                    guard case CloudError.pendingDownload = error else {
                        return XCTFail("\(base.path): \(error)")
                    }
                }
                XCTAssertNoThrow(try session.validateAccess(to: base.appendingPathComponent("new-note.md")))
                XCTAssertNoThrow(try session.validateAccess(to: base))
            }
        }
    }

    func testDownloadsOnlyListedItemsOfAReadySession() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let documents = CloudDocuments(root: root)
        let session = CloudSession()
        XCTAssertThrowsError(try session.startDownloading("notes/remote.md"))
        session.bind(documents)
        XCTAssertThrowsError(try session.startDownloading("notes/remote.md"))
        session.apply(CloudChange(kind: "initial", items: [], removed: []), from: documents)
        XCTAssertThrowsError(try session.startDownloading("notes/remote.md"))
        XCTAssertThrowsError(try session.startDownloading("../outside.md"))
    }

    func testANameRemovedOnThisDeviceIsFreeBeforeMetadataCatchesUp() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let documents = CloudDocuments(root: root)
        let session = CloudSession()
        session.bind(documents)
        let local = CloudItem(path: "deleted.md", isDirectory: false, downloadState: .current, isDownloading: false,
                              isUploading: false, hasConflicts: false, error: nil)
        let remote = CloudItem(path: "remote.md", isDirectory: false, downloadState: .pending, isDownloading: false,
                               isUploading: false, hasConflicts: false, error: nil)
        session.apply(CloudChange(kind: "initial", items: [local, remote], removed: []), from: documents)
        XCTAssertNoThrow(try session.validateAccess(to: documents.url(for: "deleted.md")))
        XCTAssertThrowsError(try session.validateAccess(to: documents.url(for: "remote.md")))
    }

    func testDestructiveFolderAccessWaitsForMetadataOnlyChildren() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let folder = root.appendingPathComponent("Folder", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let documents = CloudDocuments(root: root)
        let session = CloudSession()
        session.bind(documents)
        let remote = CloudItem(path: "Folder/remote.md", isDirectory: false, downloadState: .pending,
                               isDownloading: false, isUploading: false, hasConflicts: false, error: nil)
        session.apply(CloudChange(kind: "initial", items: [remote], removed: []), from: documents)
        XCTAssertNoThrow(try session.validateAccess(to: folder))
        XCTAssertThrowsError(try session.validateAccess(to: folder, includingDescendants: true))
        try Data("remote contents".utf8).write(to: folder.appendingPathComponent("remote.md"))
        XCTAssertNoThrow(try session.validateAccess(to: folder, includingDescendants: true))
    }

}
