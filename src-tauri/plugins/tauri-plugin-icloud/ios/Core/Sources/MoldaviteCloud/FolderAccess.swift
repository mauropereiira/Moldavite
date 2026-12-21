import Foundation

public enum FolderError: LocalizedError {
    case unavailable, pendingDownload, notAFolder, invalidBookmark

    public var errorDescription: String? {
        switch self {
        case .unavailable:
            return "This Forge's folder isn't available. It may have been moved, renamed or deleted, or the app or drive that holds it is gone. Choose the folder again, or open another Forge."
        // The app recognises this exact text; keep it equal to `FOLDER_NOT_DOWNLOADED_MESSAGE` in cloudNotes.ts.
        case .pendingDownload: return "This note hasn't downloaded to this device yet."
        case .notAFolder: return "Choose a folder, not a file."
        case .invalidBookmark: return "Moldavite's saved access to this folder can't be read. Choose the folder again."
        }
    }
}

/// Folders picked in Files. Each stays security-scoped for as long as it is
/// open, and every path under an open folder is file-coordinated, because the
/// app, its File Provider and other apps can all change it.
public final class FolderAccess {
    public static let shared = FolderAccess()

    /// `generation` names the opening that heard the event, so one queued
    /// before a close never reaches the folder opened again under that id.
    public typealias Listener = (_ id: String, _ generation: UInt64, _ event: FolderEvent) -> Void

    private struct Opened {
        let url: URL
        let scoped: Bool
        let watch: Bool
        let generation: UInt64
        var presenter: FolderPresenter?
    }

    private let lock = NSLock()
    private var opened: [String: Opened] = [:]
    private var generations: UInt64 = 0
    private var listener: Listener?
    /// In the background, when iOS may suspend the app at any moment and a
    /// registered presenter could stall other apps' coordinated writes.
    private var suspended = false

    public func setListener(_ listener: @escaping Listener) {
        lock.lock()
        defer { lock.unlock() }
        self.listener = listener
    }

    /// iOS documents `minimalBookmark` for folders picked in Files: the
    /// bookmark carries the picker's grant without needing a sandbox extension.
    public static func bookmark(for url: URL) throws -> Data {
        try url.bookmarkData(options: .minimalBookmark, includingResourceValuesForKeys: nil, relativeTo: nil)
    }

    /// The volume a folder lives on, which with its inode names the folder
    /// across moves and relaunches. Network shares may have none.
    public static func volume(of url: URL) -> String? {
        try? url.resourceValues(forKeys: [.volumeUUIDStringKey]).volumeUUIDString
    }

    /// Keeps a file of the app's own out of device backups, so a restore never
    /// brings back access tokens to folders on another device.
    public static func excludeFromBackup(_ url: URL) throws {
        var url = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
    }

    /// Resolves the bookmark and keeps the folder accessible until `close`.
    /// Returns fresh bookmark data when the stored one went stale.
    public func open(id: String, bookmark: Data, watch: Bool) throws
        -> (url: URL, refreshed: Data?, generation: UInt64) {
        lock.lock()
        if let existing = opened[id] {
            lock.unlock()
            return (existing.url, nil, existing.generation)
        }
        lock.unlock()

        var stale = false
        let url: URL
        do {
            url = try URL(resolvingBookmarkData: bookmark, options: [.withoutUI], relativeTo: nil,
                          bookmarkDataIsStale: &stale)
        } catch {
            throw FolderError.unavailable
        }
        let scoped = url.startAccessingSecurityScopedResource()
        var isDirectory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory), isDirectory.boolValue else {
            if scoped { url.stopAccessingSecurityScopedResource() }
            throw FolderError.unavailable
        }
        let refreshed = stale ? try? Self.bookmark(for: url) : nil

        lock.lock()
        defer { lock.unlock() }
        if let existing = opened[id] {
            if scoped { url.stopAccessingSecurityScopedResource() }
            return (existing.url, nil, existing.generation)
        }
        generations += 1
        let generation = generations
        var entry = Opened(url: url, scoped: scoped, watch: watch, generation: generation, presenter: nil)
        if watch, !suspended, let listener = listener {
            let presenter = FolderPresenter(root: url) { event in listener(id, generation, event) }
            NSFileCoordinator.addFilePresenter(presenter)
            entry.presenter = presenter
        }
        opened[id] = entry
        return (url, refreshed, generation)
    }

    public func close(id: String) {
        lock.lock()
        let entry = opened.removeValue(forKey: id)
        lock.unlock()
        guard let entry = entry else { return }
        if let presenter = entry.presenter { NSFileCoordinator.removeFilePresenter(presenter) }
        if entry.scoped { entry.url.stopAccessingSecurityScopedResource() }
    }

    /// Unregister every presenter before the app is suspended. Access to the
    /// folders stays open.
    public func suspend() {
        lock.lock()
        suspended = true
        var presenters: [FolderPresenter] = []
        for (id, entry) in opened {
            if let presenter = entry.presenter {
                presenters.append(presenter)
                opened[id]?.presenter = nil
            }
        }
        lock.unlock()
        presenters.forEach(NSFileCoordinator.removeFilePresenter)
    }

    /// Watch the open folders again on return. A folder that went away in the
    /// meantime is reported lost; changes made while away are caught up by
    /// the app's own re-read on return, since no presenter heard them.
    public func resume() {
        lock.lock()
        suspended = false
        let listener = self.listener
        var lost: [(String, UInt64)] = []
        if let listener = listener {
            for (id, entry) in opened where entry.watch && entry.presenter == nil {
                var isDirectory: ObjCBool = false
                guard FileManager.default.fileExists(atPath: entry.url.path, isDirectory: &isDirectory),
                      isDirectory.boolValue else {
                    lost.append((id, entry.generation))
                    continue
                }
                let generation = entry.generation
                let presenter = FolderPresenter(root: entry.url) { event in listener(id, generation, event) }
                NSFileCoordinator.addFilePresenter(presenter)
                opened[id]?.presenter = presenter
            }
        }
        lock.unlock()
        for (id, generation) in lost { listener?(id, generation, .lost) }
    }

    public func isOpen(id: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return opened[id] != nil
    }

    /// Whether `url` is an open folder or lies inside one.
    public func covers(_ url: URL) -> Bool {
        let path = Self.comparable(url.path)
        lock.lock()
        defer { lock.unlock() }
        return opened.values.contains { entry in
            let root = Self.comparable(entry.url.path)
            return path == root || path.hasPrefix(root + "/")
        }
    }

    /// Paths from Foundation, `realpath` and the picker differ in `/private`
    /// and in Unicode normalization; compare them in one form.
    static func comparable(_ path: String) -> String {
        let trimmed = path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
        return CloudDocuments.withoutPrivatePrefix(trimmed).precomposedStringWithCanonicalMapping
    }

    /// `url` relative to `root`, or nil when it is outside it.
    static func relativePath(of url: URL, under root: URL) -> String? {
        let base = comparable(root.path)
        let full = comparable(url.path)
        guard full.hasPrefix(base + "/") else { return nil }
        return String(full.dropFirst(base.count + 1))
    }
}

public enum FolderEvent {
    /// Paths relative to the folder whose contents may have changed.
    case changed([String])
    /// The folder itself was moved, renamed or deleted.
    case lost
}

/// Hears changes other apps and the File Provider make under the folder
/// through file coordination. Uncoordinated writes (a network share edited
/// elsewhere) reach the app on its next read or return to the foreground.
final class FolderPresenter: NSObject, NSFilePresenter {
    let root: URL
    private let report: (FolderEvent) -> Void
    let presentedItemOperationQueue: OperationQueue

    var presentedItemURL: URL? { root }

    init(root: URL, report: @escaping (FolderEvent) -> Void) {
        self.root = root
        self.report = report
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 1
        queue.qualityOfService = .utility
        presentedItemOperationQueue = queue
    }

    private func changed(_ urls: URL...) {
        let paths = urls.compactMap { FolderAccess.relativePath(of: $0, under: root) }
        if !paths.isEmpty { report(.changed(paths)) }
    }

    func presentedSubitemDidChange(at url: URL) { changed(url) }
    func presentedSubitemDidAppear(at url: URL) { changed(url) }
    func presentedSubitem(at oldURL: URL, didMoveTo newURL: URL) { changed(oldURL, newURL) }

    func accommodatePresentedSubitemDeletion(at url: URL, completionHandler: @escaping (Error?) -> Void) {
        completionHandler(nil)
        changed(url)
    }

    func presentedItemDidMove(to newURL: URL) { report(.lost) }

    func accommodatePresentedItemDeletion(completionHandler: @escaping (Error?) -> Void) {
        completionHandler(nil)
        report(.lost)
    }
}

private struct OpenedFolder: Encodable {
    let path: String
    let bookmark: String?
    let volume: String?
    let generation: UInt64
}

private struct Download: Encodable {
    let downloaded: Bool
    let error: String?
}

/// `bookmark` is base64. The accessor receives `{ path, bookmark? }` as JSON,
/// with a refreshed bookmark when the stored one went stale.
@_cdecl("moldavite_folder_open")
public func openFolder(_ id: UnsafePointer<CChar>?, _ bookmark: UnsafePointer<CChar>?, _ watch: Bool,
                       _ context: UnsafeMutableRawPointer?, _ accessor: FileAccessor) {
    do {
        guard let id = id, let id = String(validatingUTF8: id), !id.isEmpty,
              let bookmark = bookmark, let encoded = String(validatingUTF8: bookmark),
              let data = Data(base64Encoded: encoded) else { throw FolderError.invalidBookmark }
        let (url, refreshed, generation) = try FolderAccess.shared.open(id: id, bookmark: data, watch: watch)
        let reply = OpenedFolder(path: url.path, bookmark: refreshed?.base64EncodedString(),
                                 volume: FolderAccess.volume(of: url), generation: generation)
        let json = String(data: try JSONEncoder().encode(reply), encoding: .utf8) ?? "{}"
        json.withCString { accessor(context, $0, nil) }
    } catch {
        error.localizedDescription.withCString { accessor(context, nil, $0) }
    }
}

/// The accessor receives the path back once the file is left out of backups.
@_cdecl("moldavite_exclude_from_backup")
public func excludeFromBackup(_ path: UnsafePointer<CChar>?, _ context: UnsafeMutableRawPointer?,
                              _ accessor: FileAccessor) {
    do {
        guard let path = path, let value = String(validatingUTF8: path), value.hasPrefix("/") else {
            throw CloudError.invalidPath
        }
        try FolderAccess.excludeFromBackup(URL(fileURLWithPath: value))
        value.withCString { accessor(context, $0, nil) }
    } catch {
        error.localizedDescription.withCString { accessor(context, nil, $0) }
    }
}

@_cdecl("moldavite_folder_is_open")
public func folderIsOpen(_ id: UnsafePointer<CChar>?) -> Bool {
    guard let id = id, let id = String(validatingUTF8: id) else { return false }
    return FolderAccess.shared.isOpen(id: id)
}

@_cdecl("moldavite_folder_close")
public func closeFolder(_ id: UnsafePointer<CChar>?) {
    guard let id = id, let id = String(validatingUTF8: id) else { return }
    FolderAccess.shared.close(id: id)
}

/// The accessor receives the bookmark of an absolute path as base64. The picker
/// makes its own; this serves folders the app already has access to.
@_cdecl("moldavite_folder_bookmark")
public func bookmarkFolder(_ path: UnsafePointer<CChar>?, _ context: UnsafeMutableRawPointer?,
                           _ accessor: FileAccessor) {
    do {
        guard let path = path, let value = String(validatingUTF8: path), value.hasPrefix("/") else {
            throw FolderError.notAFolder
        }
        let data = try FolderAccess.bookmark(for: URL(fileURLWithPath: value, isDirectory: true))
        data.base64EncodedString().withCString { accessor(context, $0, nil) }
    } catch {
        error.localizedDescription.withCString { accessor(context, nil, $0) }
    }
}

public typealias FolderChangeCallback = @convention(c) (UnsafePointer<CChar>?) -> Void

/// Events arrive on each folder's presenter queue as
/// `{ "id", "generation", "kind": "changed" | "lost", "paths" }` JSON, lent for the call.
@_cdecl("moldavite_folder_listen")
public func listenToFolders(_ callback: @escaping FolderChangeCallback) {
    FolderAccess.shared.setListener { id, generation, event in
        var payload: [String: Any] = ["id": id, "generation": generation]
        switch event {
        case .changed(let paths):
            payload["kind"] = "changed"
            payload["paths"] = paths
        case .lost:
            payload["kind"] = "lost"
            payload["paths"] = [String]()
        }
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8) else { return }
        json.withCString { callback($0) }
    }
}

/// A coordinated read without `immediatelyAvailableMetadataOnly` makes iCloud
/// Drive or a File Provider deliver the file before granting access, so this
/// blocks until the note is on the device or the provider gives up. Call it
/// from a worker thread. The accessor receives `{ downloaded, error? }`.
@_cdecl("moldavite_folder_materialize")
public func materializeFolderItem(_ path: UnsafePointer<CChar>?, _ context: UnsafeMutableRawPointer?,
                                  _ accessor: FileAccessor) {
    func reply(_ download: Download) {
        let json = (try? JSONEncoder().encode(download)).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        json.withCString { accessor(context, $0, nil) }
    }
    guard !Thread.isMainThread else {
        "Downloading a note must run on a worker thread.".withCString { accessor(context, nil, $0) }
        return
    }
    guard let path = path, let value = String(validatingUTF8: path), value.hasPrefix("/"),
          FolderAccess.shared.covers(URL(fileURLWithPath: value)) else {
        FolderError.unavailable.localizedDescription.withCString { accessor(context, nil, $0) }
        return
    }
    let coordinator = NSFileCoordinator(filePresenter: nil)
    var error: NSError?
    var downloaded = false
    coordinator.coordinate(readingItemAt: URL(fileURLWithPath: value), options: [], error: &error) { url in
        downloaded = hasLocalBytes(url)
    }
    reply(Download(downloaded: downloaded, error: downloaded ? nil : error?.localizedDescription
                   ?? "The app that holds this folder couldn't download the note. Check your connection, then try again."))
}
