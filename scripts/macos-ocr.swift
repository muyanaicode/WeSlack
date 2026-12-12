// WeSlack macOS 端侧离线图片文字识别工具（100% On-Device Apple Vision Framework，绝不上传云端）
// 编译命令：swiftc -O scripts/macos-ocr.swift -o ~/.weslack/bin/weslack-ocr-macos
import AppKit
import Foundation
import Vision

let args = CommandLine.arguments
guard args.count >= 2 else {
    fputs("Usage: weslack-ocr-macos <image_path>\n", stderr)
    exit(2)
}

let imageURL = URL(fileURLWithPath: args[1])
guard let nsImage = NSImage(contentsOf: imageURL) else {
    fputs("Failed to load image: \(imageURL.path)\n", stderr)
    exit(3)
}

var proposedRect = CGRect(origin: .zero, size: nsImage.size)
guard let cgImage = nsImage.cgImage(forProposedRect: &proposedRect, context: nil, hints: nil) else {
    fputs("Failed to extract CGImage: \(imageURL.path)\n", stderr)
    exit(4)
}

let request = VNRecognizeTextRequest()
request.recognitionLevel = .accurate
request.usesLanguageCorrection = true
request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]

let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
do {
    try handler.perform([request])
} catch {
    fputs("Vision OCR failed: \(error.localizedDescription)\n", stderr)
    exit(5)
}

let observations = request.results ?? []
var lines: [String] = []
for obs in observations {
    if let candidate = obs.topCandidates(1).first {
        let trimmed = candidate.string.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty {
            lines.append(trimmed)
        }
    }
}

print(lines.joined(separator: "\n"))
