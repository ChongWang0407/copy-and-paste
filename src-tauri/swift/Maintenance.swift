import Foundation
import ImageIO

// ImageIO can downsample compressed photos without allocating a full-size bitmap.
@_cdecl("cp_thumbnail")
public func cp_thumbnail(_ input: UnsafePointer<CChar>, _ output: UnsafePointer<CChar>, _ side: Int32) -> Int32 {
    autoreleasepool {
        let url = URL(fileURLWithPath: String(cString: input)) as CFURL
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithURL(url, options) else { return 0 }
        let thumbnailOptions: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: side,
            kCGImageSourceShouldCacheImmediately: true
        ]
        guard let thumb = CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnailOptions as CFDictionary)
        else { return 0 }
        let alpha = [.first, .last, .premultipliedFirst, .premultipliedLast, .alphaOnly].contains(thumb.alphaInfo)
        let destURL = URL(fileURLWithPath: String(cString: output)) as CFURL
        guard let dest = CGImageDestinationCreateWithURL(destURL, (alpha ? "public.png" : "public.jpeg") as CFString, 1, nil)
        else { return 0 }
        CGImageDestinationAddImage(dest, thumb, [kCGImageDestinationLossyCompressionQuality: 0.9] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? (alpha ? 2 : 1) : 0
    }
}
