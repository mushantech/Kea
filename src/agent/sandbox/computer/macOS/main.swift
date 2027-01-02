// The helper accepts one reviewed plan on stdin and never evaluates scripts.
import AppKit
import ApplicationServices
import Foundation

func finish(_ result: Object) -> Never {
    let data = (try? JSONSerialization.data(withJSONObject: result)) ?? Data("{}".utf8)
    FileHandle.standardOutput.write(data)
    exit(0)
}

func run(_ command: Input) async throws -> Object {
    // This operation is only available from a user click in native Settings.
    if command.action == "request-screen" {
        _ = CGRequestScreenCaptureAccess()
        return status()
    }
    if command.action == "status" { return status() }
    try requireDesktop()
    var selected = command.window
    if command.action == "windows" {
        var result = status()
        let matches = DesktopWindow.list(command.value)
        result["windows"] = matches
        guard command.capture == true else { return result }
        guard matches.count == 1, let app = matches.first?["app"] as? String,
            let query = command.value, app.caseInsensitiveCompare(query) == .orderedSame,
            let id = matches.first?["window"] as? String
        else {
            result["error"] = "Capture needs one exact application match. Choose a window token instead."
            return result
        }
        selected = id
    }
    let target = try selected.map(DesktopWindow.matching)
    let controller = Controller(target: target)
    let capture = command.capture == true || command.action == "screenshot"
    let inspect = command.action == "observe"
    let actions =
        inspect || command.action == "screenshot" || command.action == "windows"
        ? [] : (command.steps ?? [command])
    if capture && !CGPreflightScreenCaptureAccess() { throw Failure(captureHelp) }
    if command.action != "focus" { try controller.preflight(actions) }
    var report: Object = [
        "action": command.action, "width": Int(controller.frame.width),
        "height": Int(controller.frame.height),
    ]
    if let target { report["window"] = target.id }
    var count = 0
    do {
        for action in actions {
            if count != 0 && action.action != "wait" { try await Task.sleep(nanoseconds: 12_000_000) }
            try requireDesktop()
            try controller.perform(action)
            count += 1
        }
        if !actions.isEmpty {
            report["dispatched"] = true
            report["completed"] = count
            if capture || target != nil { try await Task.sleep(nanoseconds: 45_000_000) }
        }
        if let target {
            try target.verify()
            report["frontApp"] = target.front
            if inspect || (!actions.isEmpty && !capture) {
                if let controls = try? target.controls() {
                    report["controls"] = controls
                } else if inspect && !capture {
                    throw Failure(
                        AXIsProcessTrusted() ? "Controls unavailable. Use a window screenshot." : inputHelp)
                } else {
                    report["controlsAvailable"] = false
                }
            }
        }
        if capture {
            try requireDesktop()
            try await controller.screenshot()
        }
    } catch {
        report["completed"] = count
        report["error"] =
            (error as? Failure)?.reason
            ?? "Could not read the requested window. Observe again before retrying."
    }
    return report
}
do {
    let request = try JSONDecoder().decode(Input.self, from: FileHandle.standardInput.readDataToEndOfFile())
    finish(try await run(request))
} catch {
    finish(["error": (error as? Failure)?.reason ?? "Invalid desktop request.", "completed": 0])
}
