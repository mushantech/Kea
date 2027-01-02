import AppKit
import ApplicationServices
import CryptoKit
import Foundation

func attribute(_ node: AXUIElement, _ name: String) -> CFTypeRef? {
    var result: CFTypeRef?
    return AXUIElementCopyAttributeValue(node, name as CFString, &result) == .success ? result : nil
}

private func frameOf(_ node: AXUIElement) -> CGRect? {
    guard let origin = attribute(node, kAXPositionAttribute), let extent = attribute(node, kAXSizeAttribute),
        CFGetTypeID(origin) == AXValueGetTypeID(), CFGetTypeID(extent) == AXValueGetTypeID()
    else { return nil }
    var p = CGPoint.zero
    var s = CGSize.zero
    guard AXValueGetValue(origin as! AXValue, .cgPoint, &p),
        AXValueGetValue(extent as! AXValue, .cgSize, &s)
    else { return nil }
    return CGRect(origin: p, size: s)
}

private func identity(_ node: AXUIElement, _ path: String) -> String {
    let fields = [
        kAXRoleAttribute, kAXSubroleAttribute, kAXIdentifierAttribute,
        kAXTitleAttribute, kAXDescriptionAttribute,
    ].map { attribute(node, $0) as? String ?? "" }
    let key = fields.joined(separator: "\u{0}") + (frameOf(node)?.debugDescription ?? "")
    let digest = SHA256.hash(data: Data(key.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
    return path + ":" + digest
}

private func children(_ node: AXUIElement, _ limit: Int = 96) -> [AXUIElement] {
    var rows: CFArray?
    guard AXUIElementCopyAttributeValues(node, kAXChildrenAttribute as CFString, 0, limit, &rows) == .success
    else { return [] }
    return rows as? [AXUIElement] ?? []
}

extension DesktopWindow {
    func corresponds(_ node: AXUIElement) -> Bool {
        guard let f = frameOf(node) else { return false }
        return abs(f.minX - frame.minX) < 2 && abs(f.minY - frame.minY) < 2
            && abs(f.width - frame.width) < 2 && abs(f.height - frame.height) < 2
    }

    func accessibilityWindow() throws -> AXUIElement {
        guard AXIsProcessTrusted() else { throw Failure(inputHelp) }
        let app = AXUIElementCreateApplication(owner)
        AXUIElementSetMessagingTimeout(app, 0.24)
        let windows = (attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []).filter(corresponds)
        if windows.count == 1 { return windows[0] }
        let exact = windows.filter { !title.isEmpty && attribute($0, kAXTitleAttribute) as? String == title }
        guard exact.count == 1 else { throw Failure("No unique accessible window. Try a window screenshot.") }
        return exact[0]
    }

    // Do not read typed field values. Only expose visible labels, control
    // geometry and stable references that are rechecked on each operation.
    func controls() throws -> [Object] {
        let root = try accessibilityWindow()
        var queue = [(root, "0")]
        var seen = 0
        var result = [Object]()
        let deadline = ProcessInfo.processInfo.systemUptime + 0.45
        while seen < queue.count && seen < 320 && result.count < 80
            && ProcessInfo.processInfo.systemUptime < deadline
        {
            let (node, path) = queue[seen]
            seen += 1
            let role = attribute(node, kAXRoleAttribute) as? String ?? ""
            let subrole = attribute(node, kAXSubroleAttribute) as? String ?? ""
            if subrole == "AXSecureTextField" || (attribute(node, "AXProtectedContent") as? Bool) == true {
                continue
            }
            if ![
                "AXWindow", "AXGroup", "AXSplitGroup", "AXScrollArea", "AXToolbar", "AXList", "AXWebArea",
                "AXLayoutArea",
            ].contains(role),
                !role.isEmpty, let rect = frameOf(node), rect.intersects(frame)
            {
                let label =
                    (attribute(node, kAXTitleAttribute) as? String)
                    ?? (attribute(node, kAXDescriptionAttribute) as? String)
                    ?? (role == "AXStaticText" ? attribute(node, kAXValueAttribute) as? String : nil)
                    ?? ""
                let visible = frame.intersection(rect)
                var item: Object = [
                    "role": role, "label": String(label.prefix(140)),
                    "x": Int(visible.midX - frame.minX), "y": Int(visible.midY - frame.minY),
                ]
                if role != "AXStaticText" { item["element"] = identity(node, path) }
                if let enabled = attribute(node, kAXEnabledAttribute) as? Bool, !enabled {
                    item["disabled"] = true
                }
                if attribute(node, kAXFocusedAttribute) as? Bool == true { item["focused"] = true }
                result.append(item)
            }
            if queue.count < 480 && path.count < 66 {
                for (index, child) in children(node).enumerated() {
                    queue.append((child, path + "." + String(index)))
                }
            }
        }
        return result
    }

    func apply(_ step: Input) throws {
        guard let token = step.element, let path = token.split(separator: ":").first else {
            throw staleWindow
        }
        let indices = path.split(separator: ".")
        guard indices.first == "0", indices.count <= 36 else { throw staleWindow }
        var node = try accessibilityWindow()
        for part in indices.dropFirst() {
            guard let i = Int(part), (0..<96).contains(i) else { throw staleWindow }
            let list = children(node, i + 1)
            guard list.indices.contains(i) else { throw staleWindow }
            node = list[i]
        }
        guard identity(node, String(path)) == token,
            attribute(node, kAXSubroleAttribute) as? String != "AXSecureTextField",
            attribute(node, "AXProtectedContent") as? Bool != true,
            let f = frameOf(node), frame.intersects(f)
        else { throw staleWindow }
        let status: AXError
        if step.action == "press" {
            status = AXUIElementPerformAction(node, kAXPressAction as CFString)
        } else {
            let role = attribute(node, kAXRoleAttribute) as? String ?? ""
            guard ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"].contains(role),
                let text = step.value
            else { throw Failure("Choose an editable text control.") }
            status = AXUIElementSetAttributeValue(node, kAXValueAttribute as CFString, text as CFString)
        }
        guard status == .success else {
            throw Failure("Control did not confirm the action. Observe again before retrying.")
        }
    }
}
