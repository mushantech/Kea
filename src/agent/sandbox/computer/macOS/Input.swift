import AppKit
import ApplicationServices
import Foundation

struct Input: Decodable {
    let action: String
    let value: String?
    let x, y, endX, endY, lines, ms: Int?
    let element: String?
    let window: String?
    let steps: [Input]?
    let capture: Bool?
}

struct Controller {
    let target: DesktopWindow?
    let source = CGEventSource(stateID: .hidSystemState)
    var frame: CGRect { target?.frame ?? CGDisplayBounds(CGMainDisplayID()) }

    func point(_ x: Int?, _ y: Int?) throws -> CGPoint {
        guard let x, let y else { throw Failure("Supply the required coordinates.") }
        let p = CGPoint(x: frame.minX + CGFloat(x), y: frame.minY + CGFloat(y))
        guard frame.contains(p) else { throw Failure("Use coordinates inside the observed window.") }
        return p
    }
    func preflight(_ steps: [Input]) throws {
        for step in steps {
            switch step.action {
            case "press", "fill":
                guard target != nil, AXIsProcessTrusted() else { throw Failure(inputHelp) }
            case "wait": break
            default:
                guard CGPreflightPostEventAccess() else { throw Failure(inputHelp) }
            }
            if step.x != nil { _ = try point(step.x, step.y) }
            if step.action == "drag" { _ = try point(step.endX, step.endY) }
        }
    }
    private func send(_ event: CGEvent?) throws {
        guard let event else { throw Failure("Could not create the input event.") }
        event.post(tap: .cghidEventTap)
    }
    private func mouse(_ kind: CGEventType, _ p: CGPoint, _ button: CGMouseButton = .left, _ count: Int = 1)
        throws
    {
        let event = CGEvent(
            mouseEventSource: source, mouseType: kind, mouseCursorPosition: p, mouseButton: button)
        event?.setIntegerValueField(.mouseEventClickState, value: Int64(count))
        try send(event)
    }
    private func pointer(_ step: Input) throws {
        let start = try point(step.x, step.y)
        try target?.requireFront(at: start)
        let right = step.action == "right_click"
        let button: CGMouseButton = right ? .right : .left
        try mouse(.mouseMoved, start, button)
        if step.action == "move" { return }
        if step.action == "drag" {
            let end = try point(step.endX, step.endY)
            try target?.requireFront(at: end)
            var p = start
            try mouse(.leftMouseDown, start)
            defer { try? mouse(.leftMouseUp, p) }
            for i in 1...12 {
                guard target?.front != false else { throw staleWindow }
                let t = CGFloat(i) / 12
                p = CGPoint(x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t)
                try mouse(.leftMouseDragged, p)
                Thread.sleep(forTimeInterval: 0.008)
            }
            return
        }
        for count in 1...(step.action == "double_click" ? 2 : 1) {
            try mouse(right ? .rightMouseDown : .leftMouseDown, start, button, count)
            try mouse(right ? .rightMouseUp : .leftMouseUp, start, button, count)
        }
    }
    private func type(_ string: String) throws {
        try target?.requireFront()
        // Use UTF-16 chunks that never split a surrogate pair, without
        // writing to the user's clipboard or posting two events per scalar.
        var units = [UniChar]()
        func flush() throws {
            if units.isEmpty { return }
            guard target?.front != false else { throw staleWindow }
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                event?.flags = []
                event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                try send(event)
            }
            units.removeAll(keepingCapacity: true)
            Thread.sleep(forTimeInterval: 0.002)
        }
        for scalar in string.unicodeScalars {
            let next = String(scalar).utf16
            if units.count + next.count > 20 { try flush() }
            units.append(contentsOf: next)
        }
        try flush()
    }
    private func chord(_ value: String) throws {
        try target?.requireFront()
        let keys: [String: CGKeyCode] = [
            "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
            "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21,
            "6": 22, "5": 23,
            "9": 25, "7": 26, "8": 28, "0": 29, "o": 31, "u": 32, "i": 34, "p": 35, "enter": 36, "return": 36,
            "l": 37, "j": 38,
            "k": 40, "n": 45, "m": 46, "tab": 48, "space": 49, "delete": 51, "backspace": 51, "escape": 53,
            "esc": 53,
            "home": 115, "pageup": 116, "end": 119, "pagedown": 121, "left": 123, "right": 124, "down": 125,
            "up": 126,
        ]
        var parts = value.lowercased().components(separatedBy: "+")
        guard let key = keys[parts.removeLast()] else { throw Failure("Unknown key.") }
        var flags = CGEventFlags()
        for modifier in parts {
            switch modifier {
            case "cmd", "command", "win", "meta": flags.insert(.maskCommand)
            case "ctrl", "control": flags.insert(.maskControl)
            case "alt", "option": flags.insert(.maskAlternate)
            case "shift": flags.insert(.maskShift)
            default: throw Failure("Unknown key modifier.")
            }
        }
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)
            event?.flags = flags
            try send(event)
        }
    }
    func perform(_ step: Input) throws {
        switch step.action {
        case "wait": Thread.sleep(forTimeInterval: Double(step.ms ?? 0) / 1000)
        case "focus":
            guard let target else { throw staleWindow }
            try target.focus()
        case "press", "fill":
            guard let target else { throw staleWindow }
            try target.verify()
            try target.apply(step)
        case "move", "click", "double_click", "right_click", "drag":
            try pointer(step)
        case "scroll":
            let location = step.x == nil ? CGEvent(source: nil)?.location : try point(step.x, step.y)
            guard let p = location, frame.contains(p), let lines = step.lines else {
                throw Failure("Supply a point inside this window for scrolling.")
            }
            try target?.requireFront(at: p)
            try mouse(.mouseMoved, p)
            let event = CGEvent(
                scrollWheelEvent2Source: source, units: .line, wheelCount: 1,
                wheel1: Int32(clamping: lines), wheel2: 0, wheel3: 0)
            event?.location = p
            try send(event)
        case "type": try type(step.value ?? "")
        case "key": try chord(step.value ?? "")
        default: throw Failure("Unsupported input.")
        }
    }
}
