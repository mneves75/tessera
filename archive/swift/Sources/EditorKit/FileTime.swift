import Foundation
import NppCore

/// Why a FILETIME conversion was refused.
///
/// FILETIME is a 64-bit count of 100 ns intervals since 1601-01-01 UTC. A date before that instant,
/// a count that does not fit the arithmetic, and a date that is not a finite number have no FILETIME,
/// and a tick count whose high bit is set names no date this side of the range. None of them wraps,
/// truncates or silently becomes zero.
public enum FileTimeError: Error, Equatable, LocalizedError {
	case before1601
	case outOfRange
	case notFinite

	public var errorDescription: String? {
		switch self {
		case .before1601: "The time is before 1601-01-01 UTC, which has no FILETIME."
		case .outOfRange: "The time is outside FILETIME's 100 ns range."
		case .notFinite: "The date is not a finite number."
		}
	}

	init?(_ error: NSError?) {
		guard let error else { return nil }
		switch error.code {
		case 5: self = .before1601
		case 7: self = .notFinite
		default: self = .outOfRange
		}
	}
}

/// The checked FILETIME conversions, as throwing Swift calls.
///
/// NppCore keeps the arithmetic (`NppSession::ticksFromUnixSeconds` / `unixTimeFromTicks`, integer
/// only, no floating point) and reports its refusal as an `NSError`; these wrappers turn that into a
/// typed error so a caller cannot ignore it.
extension NPCSession {
	public static func fileTime(from date: Date) throws -> UInt64 {
		var error: NSError?
		let ticks = NPCSession.fileTime(from: date, error: &error)
		if let failure = FileTimeError(error) { throw failure }
		return ticks
	}

	public static func fileTime(unixSeconds seconds: Int64, nanoseconds: Int64) throws -> UInt64 {
		var error: NSError?
		let ticks = NPCSession.fileTime(
			fromUnixSeconds: seconds, nanoseconds: nanoseconds, error: &error)
		if let failure = FileTimeError(error) { throw failure }
		return ticks
	}

	public static func fileTimeLow(from date: Date) throws -> UInt32 {
		var error: NSError?
		let low = NPCSession.fileTimeLow(from: date, error: &error)
		if let failure = FileTimeError(error) { throw failure }
		return low
	}

	public static func fileTimeHigh(from date: Date) throws -> UInt32 {
		var error: NSError?
		let high = NPCSession.fileTimeHigh(from: date, error: &error)
		if let failure = FileTimeError(error) { throw failure }
		return high
	}

	/// The same conversion for a FILETIME pair, with the typed error. (The façade's own
	/// `date(fromFileTimeLow:high:)` is imported as throwing and reports the same failure as an
	/// `NSError`; this one keeps the error type of the rest of this file.)
	public static func dateFromFileTime(low: UInt32, high: UInt32) throws -> Date {
		do {
			return try NPCSession.date(fromFileTimeLow: low, high: high)
		} catch {
			throw FileTimeError(error as NSError) ?? .outOfRange
		}
	}
}
