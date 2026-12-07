import Foundation
import AVFoundation
import Speech

// 知了 · 语音转写辅助程序
// 协议：启动后请求授权并开始录音识别；收到 SIGTERM 设置停止标志，各阶段安全退出，
//       最终结果以 "TEXT:<文字>" 单行输出到 stdout；诊断信息写入临时目录日志。

let logURL = FileManager.default.temporaryDirectory.appendingPathComponent("zhiliao_asr_debug.log")
func dbg(_ s: String) {
    let line = s.appending("\n")
    if let h = try? FileHandle(forWritingTo: logURL) {
        try? h.seekToEnd()
        h.write(Data(line.utf8))
        try? h.close()
    } else {
        try? line.write(to: logURL, atomically: true, encoding: .utf8)
    }
}
try? "".write(to: logURL, atomically: true, encoding: .utf8)

// 全局停止标志（NSLock 保护），保证任意阶段收到 SIGTERM 都能安全退出
let stopLock = NSLock()
var stopRequested = false
func isStopRequested() -> Bool {
    stopLock.lock(); defer { stopLock.unlock() }; return stopRequested
}
func requestStop() {
    stopLock.lock(); stopRequested = true; stopLock.unlock()
}
let sigSrc = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
signal(SIGTERM, SIG_IGN)
sigSrc.setEventHandler { requestStop() }
sigSrc.resume()
// 90 秒兜底自动停止
DispatchQueue.main.asyncAfter(deadline: .now() + 90) { requestStop() }

let localeId = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "en-US"
dbg("boot locale=\(localeId) bundle=\(Bundle.main.bundleIdentifier ?? "nil")")

guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: localeId)) else {
    print("ERROR:no_recognizer"); fflush(stdout); exit(2)
}
dbg("recognizer available=\(recognizer.isAvailable)")

// 授权等待：最多 60 秒，期间若收到停止标志则立即优雅退出
let authSem = DispatchSemaphore(value: 0)
var authOK = false
SFSpeechRecognizer.requestAuthorization { st in
    authOK = (st == .authorized)
    dbg("auth=\(st.rawValue)")
    authSem.signal()
}
let authDeadline = Date().addingTimeInterval(60)
while authSem.wait(timeout: .now() + 0.2) == .timedOut {
    if isStopRequested() { print("TEXT:"); fflush(stdout); exit(0) }
    if Date() > authDeadline { print("ERROR:auth_timeout"); fflush(stdout); exit(3) }
}
guard authOK else {
    print("ERROR:auth_denied"); fflush(stdout); exit(4)
}
if isStopRequested() { print("TEXT:"); fflush(stdout); exit(0) }

// 录音引擎
let engine = AVAudioEngine()
let request = SFSpeechAudioBufferRecognitionRequest()
request.shouldReportPartialResults = true
request.taskHint = .dictation
let inputNode = engine.inputNode
let format = inputNode.outputFormat(forBus: 0)
inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
    request.append(buffer)
}
do {
    try engine.start()
} catch {
    dbg("engine_start_fail=\(error.localizedDescription)")
    print("ERROR:engine_start"); fflush(stdout); exit(5)
}
dbg("recording started")

var finalText = ""
let doneSem = DispatchSemaphore(value: 0)
let task = recognizer.recognitionTask(with: request) { result, error in
    if let r = result {
        finalText = r.bestTranscription.formattedString
        if r.isFinal { doneSem.signal() }
    }
    if let e = error {
        dbg("recognition_error=\(e.localizedDescription)")
        doneSem.signal()
    }
}
withExtendedLifetime(task) {}

// 后台轮询停止标志：一旦置位，停止录音、收尾识别、输出文字并退出
DispatchQueue.global().async {
    while !isStopRequested() {
        Thread.sleep(forTimeInterval: 0.05)
    }
    dbg("stop requested")
    if engine.isRunning { engine.stop() }
    inputNode.removeTap(onBus: 0)
    request.endAudio()
    _ = doneSem.wait(timeout: .now() + 12)
    let clean = finalText.trimmingCharacters(in: .whitespacesAndNewlines)
    dbg("final text=\(clean)")
    print("TEXT:\(clean)"); fflush(stdout)
    exit(0)
}

dispatchMain()
