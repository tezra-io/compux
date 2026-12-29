// The menu-bar item's image: the helper's own icon, the Fermix pet behind its laptop,
// in one ink, one template per state.
//
// Working is the mark. Paused cuts two bars into the laptop's lid. Unavailable is the
// mark in a lighter ink, the one the Fermix app's own menu-bar mark uses while it
// starts. All three are 16 points of ink in an 18-point square, the size of the Fermix
// mark that sits beside them.
//
// The pictures are bundle/menubar/*.png, compiled into this executable by
// scripts/build_indicator.sh (`MenuBarGlyphData`), never read from the bundle at run
// time: the indicator also runs as a bare development sidecar outside any bundle, and
// one path for both is the only kind that cannot quietly differ. Each carries alpha
// only, so macOS tints it for the menu bar's appearance, as it does every status item.
//
// A missing or wrong picture is a build defect, not a runtime condition: it traps,
// rather than handing the status item an empty image that would leave the person with
// no sign Fermix holds a window.

import AppKit

enum MenuBarGlyph {
    /// The image's side in points, and its two pixel sizes.
    static let side: CGFloat = 18
    static let scales: [(suffix: String, pixels: Int)] = [("", 18), ("@2x", 36)]

    static let activities: [TargetState.Activity] = [.working, .paused, .unavailable]

    /// The picture's name, as bundle/menubar names it.
    static func name(for activity: TargetState.Activity) -> String {
        switch activity {
        case .working: return "MenuBarWorking"
        case .paused: return "MenuBarPaused"
        case .unavailable: return "MenuBarUnavailable"
        }
    }

    /// The template for one state. Built once: the status item is redrawn on every
    /// state line, and decoding the same pictures each time buys nothing.
    static func image(for activity: TargetState.Activity) -> NSImage {
        guard let image = images[activity] else {
            fatalError("no menu-bar image for \(activity.rawValue)")
        }
        return image
    }

    private static let images: [TargetState.Activity: NSImage] = Dictionary(
        uniqueKeysWithValues: activities.map { ($0, build(name(for: $0))) })

    private static func build(_ name: String) -> NSImage {
        let image = NSImage(size: NSSize(width: side, height: side))
        for scale in scales {
            image.addRepresentation(representation(name + scale.suffix, pixels: scale.pixels))
        }
        image.isTemplate = true
        return image
    }

    private static func representation(_ name: String, pixels: Int) -> NSBitmapImageRep {
        guard let encoded = MenuBarGlyphData.png[name],
            let data = Data(base64Encoded: encoded),
            let representation = NSBitmapImageRep(data: data)
        else {
            fatalError("the indicator was built without a readable \(name).png")
        }
        guard representation.pixelsWide == pixels, representation.pixelsHigh == pixels else {
            fatalError(
                "\(name).png is \(representation.pixelsWide) by \(representation.pixelsHigh)"
                    + " pixels, not \(pixels)")
        }
        representation.size = NSSize(width: side, height: side)
        return representation
    }
}
