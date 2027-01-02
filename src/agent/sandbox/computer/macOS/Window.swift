import AppKit
import ApplicationServices
import Foundation

typealias Object = [String: Any]
struct Failure: Error {
    let reason: String
    init(_ reason: String) { self.reason = reason }
}
let inputHelp =
    "Allow Kea or your terminal in System Settings > Privacy & Security > Accessibility, then reopen it."
let captureHelp =
    "Allow Kea or your terminal in Privacy & Security > Screen & System Audio Recording, then reopen it."
let staleWindow = Failure("This window moved, closed or changed. List windows and observe the target again.")

struct DesktopWindow {
    let owner: pid_t
    let number: CGWindowID
    let app: String
    let title: String
    let frame: CGRect
    var id: String { "\(owner):\(number)" }
    var front: Bool {
        // NSWorkspace can cache the previous app while a synchronous input
        // batch is running. Query the target directly where permission allows.
        if AXIsProcessTrusted() {
            let app = AXUIElementCreateApplication(owner)
            AXUIElementSetMessagingTimeout(app, 0.12)
            if let active = attribute(app, kAXFrontmostAttribute) as? Bool { return active }
        }
        return NSWorkspace.shared.frontmostApplication?.processIdentifier == owner
    }

    static func visible() -> [DesktopWindow] {
        let info =
            CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [Object] ?? []
        return info.compactMap { item in
            guard let pid = item[kCGWindowOwnerPID as String] as? pid_t, pid > 0,
                let number = item[kCGWindowNumber as String] as? CGWindowID,
                let bounds = item[kCGWindowBounds as String] as? NSDictionary,
                let frame = CGRect(dictionaryRepresentation: bounds),
                frame.width > 1, frame.height > 1,
                (item[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                (item[kCGWindowLayer as String] as? Int) == 0
            else { return nil }
            let app = item[kCGWindowOwnerName as String] as? String ?? ""
            let title = item[kCGWindowName as String] as? String ?? ""
            return DesktopWindow(owner: pid, number: number, app: app, title: title, frame: frame)
        }
    }

    static func matching(_ id: String) throws -> DesktopWindow {
        guard let found = visible().first(where: { $0.id == id }) else { throw staleWindow }
        return found
    }

    static func list(_ query: String?) -> [Object] {
        let query = query?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return visible().filter { query.isEmpty || $0.app.localizedCaseInsensitiveContains(query) }
            .prefix(64).map { item in
                var summary: Object = [
                    "window": item.id, "app": item.app, "width": Int(item.frame.width),
                    "height": Int(item.frame.height),
                    "frontApp": NSWorkspace.shared.frontmostApplication?.processIdentifier == item.owner,
                ]
                // An unfiltered inventory does not disclose documents or browser titles.
                if !query.isEmpty { summary["title"] = String(item.title.prefix(160)) }
                return summary
            }
    }

    func verify() throws {
        let current = try Self.matching(id)
        guard current.frame.equalTo(frame) else { throw staleWindow }
    }

    func requireFront(at point: CGPoint? = nil) throws {
        let windows = Self.visible()
        guard front, let active = windows.first(where: { $0.owner == owner }),
            active.id == id, frame.equalTo(active.frame),
            point.map({ p in windows.first(where: { $0.frame.contains(p) })?.id == id }) ?? true
        else {
            throw Failure("The target is not in front. Use focus or a named control, then observe again.")
        }
        if AXIsProcessTrusted() {
            let app = AXUIElementCreateApplication(owner)
            AXUIElementSetMessagingTimeout(app, 0.2)
            guard let focused = attribute(app, kAXFocusedWindowAttribute) else { throw staleWindow }
            guard CFGetTypeID(focused) == AXUIElementGetTypeID(),
                corresponds(focused as! AXUIElement)
            else { throw staleWindow }
            if let point {
                var hit: AXUIElement?
                guard
                    AXUIElementCopyElementAtPosition(
                        AXUIElementCreateSystemWide(),
                        Float(point.x), Float(point.y), &hit) == .success, let node = hit
                else { throw staleWindow }
                var pid: pid_t = 0
                guard AXUIElementGetPid(node, &pid) == .success, pid == owner else { throw staleWindow }
            }
        }
    }

    func focus() throws {
        try verify()
        guard let app = NSRunningApplication(processIdentifier: owner) else { throw staleWindow }
        if #available(macOS 14.0, *) {
            _ = app.activate(options: [])
        } else {
            _ = app.activate(options: [.activateIgnoringOtherApps])
        }
        if AXIsProcessTrusted(), let root = try? accessibilityWindow() {
            let application = AXUIElementCreateApplication(owner)
            AXUIElementSetMessagingTimeout(application, 0.25)
            _ = AXUIElementSetAttributeValue(application, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
            _ = AXUIElementSetAttributeValue(root, kAXMainAttribute as CFString, kCFBooleanTrue)
            _ = AXUIElementPerformAction(root, kAXRaiseAction as CFString)
        }
        for _ in 0..<12 {
            if (try? requireFront()) != nil { return }
            Thread.sleep(forTimeInterval: 0.025)
        }
        throw Failure("Cannot focus that window. Bring it forward manually, or use an accessible control.")
    }
}

// A locked desktop can still list windows and report granted permissions.
// Never dispatch input there or recommend changing an existing permission.
func desktopLocked() -> Bool {
    let session = CGSessionCopyCurrentDictionary() as? [String: Any]
    return session?["CGSSessionScreenIsLocked"] as? Bool == true
        || session?["kCGSSessionOnConsoleKey"] as? Bool == false
}

func requireDesktop() throws {
    if desktopLocked() {
        throw Failure("The Mac is locked. Unlock it and observe the target window again before continuing.")
    }
}

func status() -> Object {
    let size = CGDisplayBounds(CGMainDisplayID()).size
    return [
        "backend": "macOS", "width": Int(size.width), "height": Int(size.height),
        "input": CGPreflightPostEventAccess(), "accessibility": AXIsProcessTrusted(),
        "screen": CGPreflightScreenCaptureAccess(), "locked": desktopLocked(),
    ]
}
