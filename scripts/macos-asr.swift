// WeSlack macOS 端侧离线中文语音识别工具（100% On-Device SFSpeechRecognizer，绝不上传云端）
// 编译命令：swiftc -O scripts/macos-asr.swift -o ~/.weslack/bin/weslack-asr-macos
import Foundation
import Speech

let args = CommandLine.arguments
guard args.count >= 2 else {
    fputs("Usage: weslack-asr-macos <wav_path> [locale]\n", stderr)
    exit(2)
}

let audioURL = URL(fileURLWithPath: args[1])
let localeId = args.count >= 3 ? args[2] : "zh-CN"

guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: localeId)) else {
    fputs("Locale not supported: \(localeId)\n", stderr)
    exit(3)
}

if !recognizer.supportsOnDeviceRecognition {
    fputs("On-device recognition unavailable for \(localeId)\n", stderr)
    exit(4)
}

let authSem = DispatchSemaphore(value: 0)
var authStatus = SFSpeechRecognizer.authorizationStatus()
if authStatus == .notDetermined {
    SFSpeechRecognizer.requestAuthorization { status in
        authStatus = status
        authSem.signal()
    }
    _ = authSem.wait(timeout: .now() + 10)
}

guard authStatus == .authorized else {
    fputs("Speech recognition not authorized (status=\(authStatus.rawValue))\n", stderr)
    exit(5)
}

let request = SFSpeechURLRecognitionRequest(url: audioURL)
request.requiresOnDeviceRecognition = true
request.shouldReportPartialResults = false

let sem = DispatchSemaphore(value: 0)
var finalTranscript = ""
var failureMsg: String?

recognizer.recognitionTask(with: request) { result, error in
    if let err = error {
        failureMsg = err.localizedDescription
        sem.signal()
        return
    }
    if let res = result, res.isFinal {
        finalTranscript = res.bestTranscription.formattedString
        sem.signal()
    }
}

let waitResult = sem.wait(timeout: .now() + 30)
if waitResult == .timedOut {
    fputs("On-device speech recognition timed out\n", stderr)
    exit(6)
}
if let msg = failureMsg {
    fputs("Speech recognition failed: \(msg)\n", stderr)
    exit(7)
}

print(finalTranscript.trimmingCharacters(in: .whitespacesAndNewlines))
