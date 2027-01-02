import AppKit
import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

private func write(_ image: CGImage, width: Int, height: Int) throws {
    let failure = Failure("Cannot encode that window. Check screen access and try again.")
    let output = URL(fileURLWithPath: "display.jpg")
    var pixels = image
    if image.width != width || image.height != height {
        guard
            let ctx = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { throw failure }
        ctx.interpolationQuality = .medium
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let scaled = ctx.makeImage() else { throw failure }
        pixels = scaled
    }
    guard
        let jpeg = CGImageDestinationCreateWithURL(
            output as CFURL, UTType.jpeg.identifier as CFString, 1, nil)
    else {
        throw failure
    }
    CGImageDestinationAddImage(
        jpeg, pixels, [kCGImageDestinationLossyCompressionQuality: 0.76] as CFDictionary)
    guard CGImageDestinationFinalize(jpeg) else { throw failure }
}

extension Controller {
    func screenshot() async throws {
        guard CGPreflightScreenCaptureAccess() else { throw Failure(captureHelp) }
        let width = Int(frame.width)
        let height = Int(frame.height)
        guard width > 0, height > 0, width < 16384, height < 16384, width * height <= 32_000_000 else {
            throw Failure("Reduce the window size before capturing.")
        }
        try target?.verify()
        let image: CGImage
        if #available(macOS 14.0, *) {
            let content = try await SCShareableContent.excludingDesktopWindows(
                true, onScreenWindowsOnly: true)
            let filter: SCContentFilter
            if let target {
                guard
                    let window = content.windows.first(where: {
                        $0.windowID == target.number && $0.owningApplication?.processID == target.owner
                    })
                else { throw staleWindow }
                filter = SCContentFilter(desktopIndependentWindow: window)
            } else {
                guard let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() })
                else { throw staleWindow }
                filter = SCContentFilter(display: display, excludingWindows: [])
            }
            let config = SCStreamConfiguration()
            config.showsCursor = false
            config.width = width
            config.height = height
            config.scalesToFit = true
            if #available(macOS 14.2, *) {
                config.ignoreShadowsSingleWindow = true
                config.ignoreGlobalClipSingleWindow = true
            }
            image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        } else {
            // macOS 13 lacks SCScreenshotManager. Never widen a failed
            // single-window request to the full display.
            let file = URL(fileURLWithPath: "capture.png")
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            var args = ["-x", "-t", "png"]
            if let target { args += ["-o", "-l", String(target.number)] } else { args += ["-m"] }
            process.arguments = args + [file.path]
            try process.run()
            process.waitUntilExit()
            guard process.terminationStatus == 0,
                let source = CGImageSourceCreateWithURL(file as CFURL, nil),
                let cg = CGImageSourceCreateImageAtIndex(source, 0, nil)
            else { throw staleWindow }
            image = cg
        }
        try target?.verify()
        try write(image, width: width, height: height)
    }
}
