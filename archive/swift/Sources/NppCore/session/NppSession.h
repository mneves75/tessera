/* Notepad++ v8.9.9's session.xml reader and writer, extracted for Tessera (ADR 0007).
 *
 * The bodies come from NppParameters::getSessionFromXmlTree (Parameters.cpp:3416-3755) and
 * NppParameters::writeSession (Parameters.cpp:4830-5013). Every change is limited to a Win32, UI or
 * file-system call, and each one is marked in NppSession.cpp with the upstream line it replaces:
 *
 *  - the network-path whitelist dialog is an injected callback (default: allow every path);
 *  - the error and warning message boxes are absent: failures come back as a result;
 *  - Win32 path helpers become the lexical POSIX helpers in NppSession.cpp;
 *  - the session file is written by the caller (writeSessionFile) so EditorKit owns the backup,
 *    verification and restore procedure (SES-WRITE-1).
 *
 * One deliberate extension over upstream: unknown attributes and elements of the file being
 * replaced are carried over (docs/spec/02-formats/session.md "Unknown attributes and elements are
 * preserved on rewrite"). serializeSession takes the previous document for that.
 */

#ifndef TESSERA_NPPCORE_SESSION_H
#define TESSERA_NPPCORE_SESSION_H

#include "NppSessionTypes.h"

#include <functional>
#include <string>

namespace pugi { class xml_document; }

namespace NppSession
{
	/// What the reader needs from the host that Win32 used to answer.
	struct Environment
	{
		/// `<settings>/backup/` — the directory a `backupFilePath` must stay inside, and where an
		/// unconfined one is reconstructed (Parameters.cpp:3577-3621).
		std::string backupDirectory;

		/// upstream Parameters.cpp:3457-3487: `isServerAllowed` plus the whitelist dialog, as one
		/// question. False means "skip this path", exactly as the dialog's No/Cancel did. Null means
		/// allow every path, which is ADR 0007's default.
		std::function<bool(const std::string& path)> allowsNetworkPath;
	};

	enum class ReadResult
	{
		ok,
		notFound,
		notASession,  // parsed, but not <NotepadPlus><Session>
		malformed     // pugixml refused the bytes
	};

	/// Parameters.cpp:3416-3755. `needsFileUpdate` reports that an entry was skipped (a network path
	/// the host refused), which upstream answers by saving the file again.
	ReadResult getSessionFromXmlTree(
		const pugi::xml_document& doc, Session& session, const Environment& environment,
		bool detectNetworkPath, bool* needsFileUpdate);

	/// Parameters.cpp:4830-4930 — the document `writeSession` builds, without the file steps.
	/// `previous`, when given, supplies the attributes and child elements this build does not know.
	std::string serializeSession(const Session& session, const pugi::xml_document* previous);

	/// Writes `contents` to `path` through a temporary file beside it and a rename, which is the
	/// atomic replacement docs/spec/02-formats/session.md asks of step 2.
	bool writeSessionFile(const std::string& contents, const std::string& path, std::string* errorMessage);

	/// Whether `path` is a UNC path: the test upstream applies before it asks (Common.cpp:1863).
	bool isUncPath(const std::string& path);

	/// FILETIME's 100 ns ticks, and the reverse. Exact integer arithmetic, no floating point:
	/// 11644473600 seconds between 1601-01-01 and 1970-01-01.
	///
	/// Both are checked: a time before 1601-01-01, a tick count that does not fit 64 bits, and a tick
	/// count whose high bit is set (which no `int64_t` second count can name) are refused instead of
	/// wrapping. FILETIME itself is a `uint64_t`, so a stored pair is preserved whatever its value.
	enum class FileTimeResult
	{
		ok,
		beforeEpoch,  // before 1601-01-01 UTC
		outOfRange,   // the 100 ns count does not fit, or the ticks do not name a second count
	};

	FileTimeResult ticksFromUnixSeconds(int64_t seconds, int64_t nanoseconds, uint64_t* ticks);
	FileTimeResult unixTimeFromTicks(uint64_t ticks, int64_t* seconds, int64_t* nanoseconds);
}

#endif
