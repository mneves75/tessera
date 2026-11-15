import Foundation
import NppCore
import Testing

@testable import EditorKit

/// The façade runs vendored C++ that is not reentrant: `Utf8_16_Read::convert` keeps a function-local
/// static (`Utf8_16.cpp:125`) and WcharMbcsConvertor owns one buffer per direction. Every entry point
/// therefore takes one process-wide lock, and this is the test that notices when one stops doing it.
struct ConcurrencyTests {
	/// One code page and the text its bytes must always decode to.
	private struct Sample: Sendable {
		let codePage: Int
		let bytes: Data
		let text: Data
	}

	private static func samples() -> [Sample] {
		// Big enough to fill the converter's buffers several times over, in two code pages whose
		// tables are nothing alike.
		let japanese = String(repeating: "日本語のテキストです。", count: 40)
		let cyrillic = String(repeating: "Проверка кодировки. ", count: 40)
		return [
			Sample(
				codePage: 932, bytes: Data(japanese.data(using: .shiftJIS)!),
				text: Data(japanese.utf8)),
			Sample(
				codePage: 1251, bytes: Data(cyrillic.data(using: .windowsCP1251)!),
				text: Data(cyrillic.utf8)),
		]
	}

	/// Failure messages from the workers, which run on several threads at once.
	private final class Failures: @unchecked Sendable {
		private let lock = NSLock()
		private var messages: [String] = []

		func add(_ message: String) {
			lock.lock()
			messages.append(message)
			lock.unlock()
		}

		var isEmpty: Bool {
			lock.lock()
			defer { lock.unlock() }
			return messages.isEmpty
		}

		var count: Int {
			lock.lock()
			defer { lock.unlock() }
			return messages.count
		}

		var first: String {
			lock.lock()
			defer { lock.unlock() }
			return messages.first ?? ""
		}
	}

	@Test func concurrentConversionsReturnTheSingleThreadedResult() throws {
		let samples = Self.samples()

		// The answer one thread gets, which every concurrent call must reproduce.
		let expected: [Data] = samples.map {
			try! NPCEncoding.documentBytes(fromBytes: $0.bytes, codePage: $0.codePage)
		}
		for (index, sample) in samples.enumerated() {
			#expect(expected[index] == sample.text)
		}

		let failures = Failures()
		DispatchQueue.concurrentPerform(iterations: 8) { worker in
			for _ in 0..<40 {
				for (index, sample) in samples.enumerated() {
					guard
						let utf8 = try? NPCEncoding.documentBytes(
							fromBytes: sample.bytes, codePage: sample.codePage)
					else {
						failures.add("worker \(worker): conversion failed")
						continue
					}
					if utf8 != expected[index] {
						failures.add("worker \(worker): decoded bytes differ from the single-threaded answer")
					}
					guard
						let back = try? NPCEncoding.bytes(
							fromDocumentBytes: utf8, codePage: sample.codePage)
					else {
						failures.add("worker \(worker): round trip failed")
						continue
					}
					if back != sample.bytes {
						failures.add("worker \(worker): round trip changed the bytes")
					}
				}
			}
		}

		#expect(failures.isEmpty, "\(failures.count) concurrent conversions were wrong; first: \(failures.first)")
	}

	@Test func concurrentLoadsReturnTheSingleThreadedResult() throws {
		// The loader holds the same shared state (`Utf8_16_Read`'s static skip count), so it gets its
		// own concurrent check rather than being assumed safe because the conversions are.
		let sample = Self.samples()[0]
		let options = NPCLoadOptions()
		options.detectsEncoding = false
		options.forcedCodePage = sample.codePage

		let expected = try NPCEncoding.loadBytes(sample.bytes, options: options).documentBytes
		#expect(expected == sample.text)

		let failures = Failures()
		DispatchQueue.concurrentPerform(iterations: 8) { worker in
			for _ in 0..<40 {
				guard let loaded = try? NPCEncoding.loadBytes(sample.bytes, options: options) else {
					failures.add("worker \(worker): load failed")
					continue
				}
				if loaded.documentBytes != expected || loaded.codePage != sample.codePage {
					failures.add("worker \(worker): load returned another answer")
				}
			}
		}
		#expect(failures.isEmpty, "\(failures.count) concurrent loads were wrong; first: \(failures.first)")
	}
}
