import Foundation

public enum CloudError: LocalizedError {
    case unavailable, accountChanged, invalidPath, preparing, pendingDownload

    public var errorDescription: String? {
        switch self {
        case .preparing: return "iCloud is still preparing this Forge. Try again shortly."
        // The app recognises this exact text; keep it equal to `NOT_DOWNLOADED` in cloud_forge.rs.
        case .pendingDownload: return "This note is in iCloud and hasn't downloaded to this device yet."
        case .unavailable: return "iCloud Drive is unavailable. Check your iCloud account and app access."
        case .accountChanged: return "The iCloud account changed. Reopen the synced Forge before continuing."
        case .invalidPath: return "The requested file is outside the synced Forge."
        }
    }
}

public enum DownloadState: String, Codable {
    case local, current, downloaded, pending, unknown, missing

    public var hasLocalContents: Bool {
        self == .local || self == .current || self == .downloaded
    }

    static func from(status: URLUbiquitousItemDownloadingStatus?, ubiquitous: Bool) -> Self {
        guard ubiquitous else { return .local }
        switch status {
        case .current: return .current
        case .downloaded: return .downloaded
        case .notDownloaded: return .pending
        default: return .unknown
        }
    }

    /// An unknown status does not mean the bytes are missing: a file that is on
    /// disk and not dataless can be read without a download.
    static func resolvingUnknown(_ state: Self, at url: URL) -> Self {
        guard state == .unknown, hasLocalBytes(url) else { return state }
        return .downloaded
    }
}

/// A dataless file (SF_DATALESS) is listed on disk but its contents are in iCloud;
/// reading it would start a download.
func hasLocalBytes(_ url: URL) -> Bool {
    var info = stat()
    guard lstat(url.path, &info) == 0, (info.st_mode & S_IFMT) == S_IFREG else { return false }
    return info.st_flags & 0x4000_0000 == 0
}

public struct CloudItem: Codable {
    public let path: String
    public let isDirectory: Bool
    public let downloadState: DownloadState
    public let isDownloading: Bool
    public let isUploading: Bool
    public let hasConflicts: Bool
    public let error: String?
    /// When the contents last changed; tells a remote edit from upload progress.
    public var modified: Date? = nil
}

/// Only this app's Documents container, never an arbitrary caller-supplied root.
/// The Foundation-only core also builds on macOS for filesystem regression tests.
public final class CloudDocuments {
    public static let containerIdentifier = "iCloud.app.moldavite"
    public let root: URL
    private let checkIdentity: () throws -> Void

    init(root: URL, checkIdentity: @escaping () throws -> Void = {}) {
        self.root = root.standardizedFileURL.resolvingSymlinksInPath()
        self.checkIdentity = checkIdentity
    }

    /// FileManager may set up iCloud here, so callers must use a background queue.
    public static func resolve() throws -> CloudDocuments {
        let manager = FileManager.default
        return try resolve(identity: { manager.ubiquityIdentityToken }, container: {
            manager.url(forUbiquityContainerIdentifier: containerIdentifier)
        })
    }

    // Keep identity checks around container initialization: resolving a new
    // container can take long enough for the signed-in account to change.
    static func resolve(identity: @escaping () -> (any NSObjectProtocol)?,
                        container: () -> URL?) throws -> CloudDocuments {
        guard let initialIdentity = identity(), let container = container() else {
            throw CloudError.unavailable
        }
        let checkIdentity = {
            guard let current = identity(), initialIdentity.isEqual(current) else {
                throw CloudError.accountChanged
            }
        }
        try checkIdentity()
        return CloudDocuments(root: container.appendingPathComponent("Documents", isDirectory: true),
                              checkIdentity: checkIdentity)
    }

    public func validateIdentity() throws {
        try checkIdentity()
    }

    public func url(for path: String) throws -> URL {
        try checkIdentity()
        let components = path.components(separatedBy: "/")
        guard !path.isEmpty, !path.contains("\0"), !path.contains("\\"),
              components.allSatisfy({ !$0.isEmpty && $0 != "." && $0 != ".." }) else {
            throw CloudError.invalidPath
        }
        let url = root.appendingPathComponent(path).standardizedFileURL
        // resolvingSymlinksInPath alone does not resolve a parent symlink when
        // the leaf is missing. Inspect each component, including dangling links.
        var ancestor = root
        for component in components {
            ancestor.appendPathComponent(component)
            if (try? FileManager.default.destinationOfSymbolicLink(atPath: ancestor.path)) != nil {
                throw CloudError.invalidPath
            }
        }
        let resolved = url.resolvingSymlinksInPath()
        guard resolved.path == url.path, resolved.path.hasPrefix(root.path + "/") else {
            throw CloudError.invalidPath
        }
        return url
    }

    /// `resolvingSymlinksInPath` drops `/private` from `root`, while iOS can
    /// report the same container as `/private/var/...`.
    static func withoutPrivatePrefix(_ path: String) -> String {
        path.hasPrefix("/private/") ? String(path.dropFirst("/private".count)) : path
    }

    public func relativePath(for url: URL) -> String? {
        let prefix = Self.withoutPrivatePrefix(root.path) + "/"
        let full = Self.withoutPrivatePrefix(url.path)
        guard url.isFileURL, full.hasPrefix(prefix) else { return nil }
        let path = String(full.dropFirst(prefix.count))
        guard (try? self.url(for: path)) != nil else { return nil }
        return path
    }

    public func metadataPredicate() -> NSPredicate {
        let path = Self.withoutPrivatePrefix(root.path) + "/"
        return NSPredicate(format: "%K BEGINSWITH %@ OR %K BEGINSWITH %@",
                           NSMetadataItemPathKey, path, NSMetadataItemPathKey, "/private" + path)
    }

    public func item(at path: String) throws -> CloudItem {
        let url = try self.url(for: path)
        return try Self.inspect(url: url, path: path)
    }

    /// Inspect bytes without interpreting a missing local file as remote deletion.
    public static func inspect(url: URL, path: String) throws -> CloudItem {
        let manager = FileManager.default
        // Older iCloud Drive versions expose .name.ext.icloud placeholders.
        // Their bytes are metadata, never the contents of the requested note.
        let placeholder = url.deletingLastPathComponent()
            .appendingPathComponent(".\(url.lastPathComponent).icloud")
        let keys: Set<URLResourceKey> = [
            .isDirectoryKey, .isUbiquitousItemKey, .ubiquitousItemDownloadingStatusKey,
            .ubiquitousItemIsDownloadingKey, .ubiquitousItemIsUploadingKey,
            .ubiquitousItemHasUnresolvedConflictsKey,
            .ubiquitousItemDownloadingErrorKey, .ubiquitousItemUploadingErrorKey,
            .contentModificationDateKey
        ]
        let values: URLResourceValues?
        do {
            // Ask Foundation before checking physical existence: an iCloud URL
            // can have resource metadata while its contents are still remote.
            values = try url.resourceValues(forKeys: keys)
        } catch let error as NSError where error.domain == NSCocoaErrorDomain
            && (error.code == NSFileReadNoSuchFileError || error.code == NSFileNoSuchFileError) {
            values = nil
        }
        let state: DownloadState
        if values?.isDirectory == true && manager.fileExists(atPath: url.path) {
            // A materialized directory has no document body to download.
            // Destructive tree operations validate its metadata-listed children.
            state = .local
        } else if values?.isUbiquitousItem == true {
            state = DownloadState.resolvingUnknown(
                DownloadState.from(status: values?.ubiquitousItemDownloadingStatus, ubiquitous: true), at: url)
        } else if !manager.fileExists(atPath: url.path) {
            state = manager.fileExists(atPath: placeholder.path) ? .pending : .missing
        } else {
            // A picked folder's provider lists a dataless file before it
            // delivers its bytes; it is not a local, readable note yet.
            state = hasLocalBytes(url) ? .local : .pending
        }
        return CloudItem(
            path: path,
            isDirectory: values?.isDirectory == true,
            downloadState: state,
            isDownloading: values?.ubiquitousItemIsDownloading == true,
            isUploading: values?.ubiquitousItemIsUploading == true,
            hasConflicts: values?.ubiquitousItemHasUnresolvedConflicts == true,
            error: (values?.ubiquitousItemDownloadingError ?? values?.ubiquitousItemUploadingError)?.localizedDescription,
            modified: values?.contentModificationDate
        )
    }

    public func startDownloading(_ path: String) throws -> CloudItem {
        let url = try self.url(for: path)
        try FileManager.default.startDownloadingUbiquitousItem(at: url)
        // The request is asynchronous. Success here never means bytes arrived.
        return try item(at: path)
    }
}
