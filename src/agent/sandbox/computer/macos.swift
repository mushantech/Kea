// Desktop actions run in the invoking terminal's normal TCC context.
// Input is JSON on stdin. Never interpolate user text into Swift or a shell.
import AppKit
import ApplicationServices
import Foundation

struct Input: Decodable {
    let action: String
    let value: String?
    let x: Int?
    let y: Int?
    let lines: Int?
}
func finish(_ result: [String: Any]) -> Never {
    let data = try! JSONSerialization.data(withJSONObject: result)
    FileHandle.standardOutput.write(data)
    exit(0)
}
func fail(_ text: String) -> Never { finish(["error": text]) }
let command = try JSONDecoder().decode(Input.self, from: FileHandle.standardInput.readDataToEndOfFile())
let bounds = CGDisplayBounds(CGMainDisplayID())
let width = Int(bounds.width)
let height = Int(bounds.height)
let trusted = AXIsProcessTrusted()
let capture = CGPreflightScreenCaptureAccess()
if command.action == "status" {
    finish(["screen": capture, "input": trusted, "width": width, "height": height, "backend": "macOS"])
}
if command.action == "screenshot" {
    guard capture else { fail("Allow Screen & System Audio Recording for Kea (or the invoking terminal) in macOS Privacy & Security, then reopen it.") }
    let raw = URL(fileURLWithPath: "capture.jpg")
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    process.arguments = ["-m", "-x", "-t", "jpg", raw.path]
    try process.run()
    process.waitUntilExit()
    guard process.terminationStatus == 0, let image = NSImage(contentsOf: raw),
          let scaled = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
            bitsPerSample: 8, samplesPerPixel: 3, hasAlpha: false, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
          let context = NSGraphicsContext(bitmapImageRep: scaled) else { fail("Cannot read the main display.") }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    image.draw(in: NSRect(x: 0, y: 0, width: width, height: height))
    NSGraphicsContext.restoreGraphicsState()
    guard let jpeg = scaled.representation(using: .jpeg, properties: [.compressionFactor: 0.72]) else { fail("Cannot encode the screen.") }
    try jpeg.write(to: URL(fileURLWithPath: "display.jpg"))
    finish(["width": width, "height": height])
}
guard trusted else { fail("Allow Accessibility for Kea (or the invoking terminal) in macOS Privacy & Security, then reopen it.") }
let source = CGEventSource(stateID: .hidSystemState)
func send(_ event: CGEvent?) {
    guard let event else { fail("Could not create input event.") }
    event.post(tap: .cghidEventTap)
}
switch command.action {
case "move", "click", "double_click", "right_click":
    let point = CGPoint(x: command.x!, y: command.y!)
    guard bounds.contains(point) else { fail("Use coordinates on the main display.") }
    let right = command.action == "right_click"
    let button = right ? CGMouseButton.right : CGMouseButton.left
    send(CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: button))
    if command.action != "move" {
        for count in 1...(command.action == "double_click" ? 2 : 1) {
            for kind in (right ? [CGEventType.rightMouseDown, .rightMouseUp] : [.leftMouseDown, .leftMouseUp]) {
                let event = CGEvent(mouseEventSource: source, mouseType: kind, mouseCursorPosition: point, mouseButton: button)
                event?.setIntegerValueField(.mouseEventClickState, value: Int64(count))
                send(event)
            }
        }
    }
case "scroll":
    send(CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 1, wheel1: Int32(command.lines!), wheel2: 0, wheel3: 0))
case "type":
    for scalar in command.value!.unicodeScalars {
        let units = Array(String(scalar).utf16)
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
            event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            send(event)
        }
    }
case "key":
    let keys: [String: CGKeyCode] = ["a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,
        "b":11,"q":12,"w":13,"e":14,"r":15,"y":16,"t":17,"1":18,"2":19,"3":20,"4":21,"6":22,"5":23,
        "9":25,"7":26,"8":28,"0":29,"o":31,"u":32,"i":34,"p":35,"enter":36,"return":36,"l":37,"j":38,
        "k":40,"n":45,"m":46,"tab":48,"space":49,"delete":51,"backspace":51,"escape":53,"esc":53,
        "home":115,"pageup":116,"end":119,"pagedown":121,"left":123,"right":124,"down":125,"up":126]
    var parts = command.value!.lowercased().components(separatedBy: "+")
    guard let key = keys[parts.removeLast()] else { fail("Unknown key.") }
    var flags = CGEventFlags()
    for modifier in parts {
        switch modifier {
        case "cmd", "command", "meta": flags.insert(.maskCommand)
        case "ctrl", "control": flags.insert(.maskControl)
        case "alt", "option": flags.insert(.maskAlternate)
        case "shift": flags.insert(.maskShift)
        default: fail("Unknown key modifier.")
        }
    }
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)
        event?.flags = flags
        send(event)
    }
default: fail("Unknown desktop action.")
}
finish(["action": command.action, "dispatched": true])
