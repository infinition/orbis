import AVFoundation
import Darwin
import Foundation
import Speech

let helperVersion = 1
let inputSampleRate: Double = 16000
let sourceFormat = AVAudioFormat(
    commonFormat: .pcmFormatInt16,
    sampleRate: inputSampleRate,
    channels: 1,
    interleaved: true
)!

final class Emitter: @unchecked Sendable {
    private let lock = NSLock()

    func send(_ payload: [String: Any]) {
        guard JSONSerialization.isValidJSONObject(payload),
              let data = try? JSONSerialization.data(withJSONObject: payload, options: [])
        else { return }
        lock.lock()
        FileHandle.standardOutput.write(data)
        FileHandle.standardOutput.write(Data([0x0A]))
        lock.unlock()
    }

    func send(type: String, _ fields: [String: Any] = [:]) {
        var payload = fields
        payload["type"] = type
        send(payload)
    }

    func error(_ code: String, recoverable: Bool = false, detail: String? = nil) {
        var payload: [String: Any] = ["code": code, "recoverable": recoverable]
        if let detail { payload["detail"] = detail }
        send(type: "error", payload)
    }
}

let emitter = Emitter()

func log(_ message: String) {
    let line = "[orbis-speech] \(message)\n"
    if let data = line.data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
}

func readExactly(_ handle: FileHandle, _ count: Int) -> Data? {
    var data = Data()
    while data.count < count {
        let chunk = handle.readData(ofLength: count - data.count)
        if chunk.isEmpty { return nil }
        data.append(chunk)
    }
    return data
}

func decodeLength(_ data: Data) -> Int {
    let bytes = [UInt8](data)
    let value = (UInt32(bytes[0]) << 24) | (UInt32(bytes[1]) << 16)
        | (UInt32(bytes[2]) << 8) | UInt32(bytes[3])
    return Int(value)
}

func requestSpeechAuthorization() async -> Bool {
    switch SFSpeechRecognizer.authorizationStatus() {
    case .authorized:
        return true
    case .denied, .restricted:
        return false
    case .notDetermined:
        return await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status == .authorized)
            }
        }
    @unknown default:
        return false
    }
}

actor TurnSession {
    private let locale: Locale
    private var analyzer: SpeechAnalyzer?
    private var transcriber: SpeechTranscriber?
    private var continuation: AsyncStream<AnalyzerInput>.Continuation?
    private var converter: AnalyzerInputConverter?
    private var resultsTask: Task<Void, Never>?
    private var finalText = ""
    private var volatileText = ""
    private var turnId = 0
    private var startedAt = Date()
    private var lastPartialAt = Date.distantPast
    private var active = false

    init(locale: Locale) {
        self.locale = locale
    }

    func begin(turn: Int) async throws {
        await cancel()

        let transcriber = SpeechTranscriber(locale: locale, preset: .progressiveTranscription)
        let analyzer = SpeechAnalyzer(
            modules: [transcriber],
            options: .init(priority: .userInitiated, modelRetention: .processLifetime)
        )
        let (stream, continuation) = AsyncStream<AnalyzerInput>.makeStream()
        let converter = try await AnalyzerInputConverter.converter(compatibleWith: [transcriber])

        self.transcriber = transcriber
        self.analyzer = analyzer
        self.continuation = continuation
        self.converter = converter
        self.turnId = turn
        self.finalText = ""
        self.volatileText = ""
        self.startedAt = Date()
        self.lastPartialAt = .distantPast
        self.active = true

        let results = transcriber.results
        self.resultsTask = Task { [weak self] in
            do {
                for try await result in results {
                    await self?.handle(result)
                }
            } catch {
                await self?.failAnalysis(error)
            }
        }

        try await analyzer.start(inputSequence: stream)
    }

    func feed(_ data: Data) throws {
        guard active, let converter, let continuation else { return }
        let frameCount = data.count / 2
        guard frameCount > 0 else { return }
        guard let buffer = AVAudioPCMBuffer(
            pcmFormat: sourceFormat,
            frameCapacity: AVAudioFrameCount(frameCount)
        ) else {
            throw HelperError.audioBuffer
        }
        buffer.frameLength = AVAudioFrameCount(frameCount)
        guard let channel = buffer.int16ChannelData?[0] else {
            throw HelperError.audioBuffer
        }
        data.withUnsafeBytes { raw in
            guard let base = raw.bindMemory(to: Int16.self).baseAddress else { return }
            channel.update(from: base, count: frameCount)
        }
        for input in try converter.convert(buffer, at: nil) {
            continuation.yield(input)
        }
    }

    func commit() async -> (String, Int)? {
        guard active else { return nil }
        active = false

        if let converter, let continuation {
            for input in (try? converter.flush()) ?? [] {
                continuation.yield(input)
            }
        }
        continuation?.finish()
        do {
            try await analyzer?.finalizeAndFinishThroughEndOfInput()
        } catch {
            emitter.error("analyzer_finalize_failed", recoverable: true, detail: "\(error)")
        }
        await resultsTask?.value

        let volatileSuffix = volatileText.trimmingCharacters(in: .whitespacesAndNewlines)
        var text = finalText.trimmingCharacters(in: .whitespacesAndNewlines)
        if !volatileSuffix.isEmpty, !text.hasSuffix(volatileSuffix) {
            text = text.isEmpty ? volatileSuffix : "\(text) \(volatileSuffix)"
        }
        let duration = Int(Date().timeIntervalSince(startedAt) * 1000)
        reset()
        return (text, duration)
    }

    func cancel() async {
        guard active else {
            reset()
            return
        }
        active = false
        continuation?.finish()
        await analyzer?.cancelAndFinishNow()
        resultsTask?.cancel()
        await resultsTask?.value
        reset()
    }

    private func reset() {
        analyzer = nil
        transcriber = nil
        continuation = nil
        converter = nil
        resultsTask = nil
        finalText = ""
        volatileText = ""
        active = false
    }

    private func handle(_ result: SpeechTranscriber.Result) {
        let text = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
        if result.isFinal {
            if !text.isEmpty {
                finalText = finalText.isEmpty ? text : "\(finalText) \(text)"
            }
            volatileText = ""
        } else {
            volatileText = text
        }

        let now = Date()
        guard now.timeIntervalSince(lastPartialAt) >= 0.05 || result.isFinal else { return }
        lastPartialAt = now

        let combined = [finalText, volatileText]
            .filter { !$0.isEmpty }
            .joined(separator: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !combined.isEmpty else { return }
        emitter.send(type: "partial", ["turn_id": turnId, "text": combined])
    }

    private func failAnalysis(_ error: Error) {
        guard active else { return }
        active = false
        emitter.error("analyzer_failed", recoverable: true, detail: "\(error)")
    }
}

enum HelperError: Error, CustomStringConvertible {
    case audioBuffer

    var description: String {
        switch self {
        case .audioBuffer: return "audio_buffer_allocation_failed"
        }
    }
}

func parseControl(_ payload: Data) -> [String: Any]? {
    (try? JSONSerialization.jsonObject(with: payload)) as? [String: Any]
}

func resolveLocale(_ identifier: String) async -> Locale? {
    await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: identifier))
}

func ensureAssets(locale: Locale) async -> Bool {
    let probe = SpeechTranscriber(locale: locale, preset: .progressiveTranscription)
    var status = await AssetInventory.status(forModules: [probe])
    log("asset status: \(status)")
    if status == .unsupported { return false }
    if status == .installed { return true }

    do {
        guard let request = try await AssetInventory.assetInstallationRequest(supporting: [probe]) else {
            return true
        }
        emitter.send(type: "status", ["state": "installing", "progress": 0.0])
        let progressTask = Task {
            while !Task.isCancelled {
                emitter.send(type: "status", [
                    "state": "installing",
                    "progress": request.progress.fractionCompleted,
                ])
                try? await Task.sleep(nanoseconds: 500_000_000)
            }
        }
        try await request.downloadAndInstall()
        progressTask.cancel()
        status = await AssetInventory.status(forModules: [probe])
        emitter.send(type: "status", ["state": "installed", "progress": 1.0])
        return status == .installed
    } catch {
        emitter.error("asset_install_failed", recoverable: true, detail: "\(error)")
        return false
    }
}

func printLocales() async {
    let locales = await SpeechTranscriber.supportedLocales
    let identifiers = locales.map(\.identifier).sorted()
    emitter.send(type: "locales", ["locales": identifiers])
}

@main
struct OrbisSpeech {
    static func main() async {
        let arguments = CommandLine.arguments
        if arguments.contains("--list-locales") {
            guard await requestSpeechAuthorization() else {
                emitter.error("speech_permission_denied")
                exit(2)
            }
            await printLocales()
            exit(0)
        }

        var localeIdentifier = "fr-FR"
        if let index = arguments.firstIndex(of: "--locale"), index + 1 < arguments.count {
            localeIdentifier = arguments[index + 1]
        }
        let checkOnly = arguments.contains("--check")

        guard await requestSpeechAuthorization() else {
            emitter.error("speech_permission_denied")
            exit(2)
        }
        guard SpeechTranscriber.isAvailable else {
            emitter.error("speech_unavailable")
            exit(3)
        }
        guard let locale = await resolveLocale(localeIdentifier) else {
            emitter.error("locale_unsupported", detail: localeIdentifier)
            exit(4)
        }
        guard await ensureAssets(locale: locale) else {
            emitter.error("asset_unavailable", detail: localeIdentifier)
            exit(5)
        }

        emitter.send(type: "ready", [
            "version": helperVersion,
            "locale": locale.identifier,
            "sample_rate": Int(inputSampleRate),
        ])

        if checkOnly {
            exit(0)
        }

        let session = TurnSession(locale: locale)
        log("prêt, locale \(locale.identifier)")

        while true {
            guard let header = readExactly(FileHandle.standardInput, 4) else { break }
            let length = decodeLength(header)
            guard length >= 0, length < 32 * 1024 * 1024 else {
                emitter.error("invalid_frame")
                break
            }
            guard let kindData = readExactly(FileHandle.standardInput, 1) else { break }
            let kind = kindData[0]
            let payload = length > 0 ? readExactly(FileHandle.standardInput, length) : Data()
            guard let payload else { break }

            if kind == 1 {
                do {
                    try await session.feed(payload)
                } catch {
                    emitter.error("audio_feed_failed", recoverable: true, detail: "\(error)")
                }
                continue
            }

            if kind == 3 { break }
            guard kind == 2, let control = parseControl(payload) else { continue }
            let type = control["type"] as? String ?? ""
            let turn = control["turn_id"] as? Int ?? 0

            switch type {
            case "begin_turn":
                do {
                    try await session.begin(turn: turn)
                } catch {
                    emitter.error("analyzer_start_failed", recoverable: true, detail: "\(error)")
                }
            case "commit":
                if let (text, duration) = await session.commit() {
                    emitter.send(type: "final", [
                        "turn_id": turn,
                        "text": text,
                        "duration_ms": duration,
                    ])
                }
            case "cancel":
                await session.cancel()
            case "shutdown":
                await session.cancel()
                exit(0)
            default:
                log("commande inconnue: \(type)")
            }
        }

        await session.cancel()
        exit(0)
    }
}
