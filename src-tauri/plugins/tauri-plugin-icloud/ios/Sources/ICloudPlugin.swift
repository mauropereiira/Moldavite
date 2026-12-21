import Foundation
import MoldaviteCloud
import Tauri
import UIKit
import UniformTypeIdentifiers
import WebKit

private struct PathArgs: Decodable { let path: String }
private struct ObserveArgs: Decodable { let onChange: Channel }
private struct NameArgs: Decodable { let name: String }
private struct Confirmed: Encodable { let confirmed: Bool }
private struct Container: Encodable { let path: String }
private struct PickedFolder: Encodable {
    let name: String
    let path: String
    let bookmark: String
}

class ICloudPlugin: Plugin, UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate {
    private var pendingPick: Invoke?
    // Serialize container access and keep potentially blocking Foundation work
    // away from WebKit's main thread. Only query lifecycle belongs on main.
    private let queue = DispatchQueue(label: "app.moldavite.icloud", qos: .userInitiated)
    private var documents: CloudDocuments?
    private var observer: CloudMetadataObserver?
    private var lifecycle: [NSObjectProtocol] = []

    /// Folder presenters must not stay registered while iOS can suspend the
    /// app, so they leave on background entry and return on foreground entry.
    override func load(webview: WKWebView) {
        let center = NotificationCenter.default
        lifecycle = [
            center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil,
                               queue: .main) { _ in FolderAccess.shared.suspend() },
            center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil,
                               queue: .main) { _ in FolderAccess.shared.resume() },
        ]
    }

    @objc public func resolve(_ invoke: Invoke) {
        queue.async {
            do {
                let documents = try CloudDocuments.resolve()
                try FileManager.default.createDirectory(at: documents.root, withIntermediateDirectories: true)
                self.documents = documents
                CloudSession.shared.bind(documents)
                DispatchQueue.main.async {
                    self.observer?.stop()
                    self.observer = nil
                    invoke.resolve(Container(path: documents.root.path))
                }
            } catch {
                self.documents = nil
                CloudSession.shared.invalidate()
                DispatchQueue.main.async {
                    self.observer?.stop()
                    self.observer = nil
                    invoke.reject(error.localizedDescription)
                }
            }
        }
    }

    @objc public func status(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(PathArgs.self)
        queue.async {
            do {
                guard let documents = self.documents else { throw CloudError.unavailable }
                invoke.resolve(try documents.item(at: args.path))
            } catch { invoke.reject(error.localizedDescription) }
        }
    }

    @objc public func startDownloading(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(PathArgs.self)
        queue.async {
            do {
                guard let documents = self.documents else { throw CloudError.unavailable }
                invoke.resolve(try documents.startDownloading(args.path))
            } catch { invoke.reject(error.localizedDescription) }
        }
    }

    @objc public func observe(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ObserveArgs.self)
        queue.async {
            guard let documents = self.documents else {
                invoke.reject(CloudError.unavailable.localizedDescription)
                return
            }
            DispatchQueue.main.async {
                self.observer?.stop()
                let observer = CloudMetadataObserver(documents: documents) { change in
                    // CloudChange contains only strings, booleans and arrays.
                    // Channel encoding cannot contain non-JSON numeric values.
                    if CloudSession.shared.apply(change, from: documents) {
                        try? args.onChange.send(change)
                    }
                }
                do {
                    try observer.start()
                    self.observer = observer
                    invoke.resolve()
                } catch { invoke.reject(error.localizedDescription) }
            }
        }
    }

    /// Files grants access to the picked folder only while the picker's URL
    /// is scoped, so the bookmark is made before that access ends.
    @objc public func pickFolder(_ invoke: Invoke) {
        DispatchQueue.main.async {
            guard self.pendingPick == nil,
                  let presenter = self.manager.viewController,
                  presenter.presentedViewController == nil else {
                invoke.reject("Another dialog is already open.")
                return
            }
            let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder], asCopy: false)
            picker.delegate = self
            picker.allowsMultipleSelection = false
            picker.presentationController?.delegate = self
            self.pendingPick = invoke
            presenter.present(picker, animated: true)
        }
    }

    /// Asks in a native alert, which a script in the webview can't answer,
    /// before Moldavite gives up access to a folder.
    @objc public func confirmRemoveFolder(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(NameArgs.self)
        DispatchQueue.main.async {
            guard let presenter = self.manager.viewController,
                  presenter.presentedViewController == nil else {
                invoke.reject("Another dialog is already open.")
                return
            }
            let alert = UIAlertController(
                title: "Remove \u{201c}\(args.name)\u{201d}?",
                message: "Moldavite stops listing this folder. Its files stay where they are in Files.",
                preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in
                invoke.resolve(Confirmed(confirmed: false))
            })
            alert.addAction(UIAlertAction(title: "Remove", style: .destructive) { _ in
                invoke.resolve(Confirmed(confirmed: true))
            })
            presenter.present(alert, animated: true)
        }
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let invoke = pendingPick else { return }
        pendingPick = nil
        guard let url = urls.first else {
            invoke.resolve()
            return
        }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        do {
            var isDirectory: ObjCBool = false
            guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory),
                  isDirectory.boolValue else { throw FolderError.notAFolder }
            let bookmark = try FolderAccess.bookmark(for: url)
            invoke.resolve(PickedFolder(name: url.lastPathComponent, path: url.path,
                                        bookmark: bookmark.base64EncodedString()))
        } catch { invoke.reject(error.localizedDescription) }
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        cancelPick()
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        cancelPick()
    }

    private func cancelPick() {
        let invoke = pendingPick
        pendingPick = nil
        invoke?.resolve()
    }

    @objc public func stopObserving(_ invoke: Invoke) {
        DispatchQueue.main.async {
            self.observer?.stop()
            self.observer = nil
            invoke.resolve()
        }
    }
}

@_cdecl("init_plugin_icloud")
func initPlugin() -> Plugin { ICloudPlugin() }
