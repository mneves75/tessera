// NppCore's Objective-C++ façade over Notepad++'s session.xml reader and writer.
//
// The C++ side is an extract (ADR 0007): NppSession.cpp holds getSessionFromXmlTree and
// writeSession's bodies, changed only where a Win32, UI or file-system call stood. This file only
// moves values between that extract and immutable Objective-C objects, and turns failures into
// NSError. No STL type, C++ reference or pugixml node crosses NppCore.h.

#import "NppCore.h"

#include <cmath>
#include <string>
#include <vector>

#include <pugixml.hpp>

#include "NppSession.h"

namespace {

NSString *const NPCSessionErrorDomain = @"NPCSessionErrorDomain";

enum {
	NPCSessionErrorFileNotFound = 1,
	NPCSessionErrorNotASession = 2,
	NPCSessionErrorMalformed = 3,
	NPCSessionErrorWriteFailed = 4,
	NPCSessionErrorBefore1601 = 5,
	NPCSessionErrorFileTimeOutOfRange = 6,
	NPCSessionErrorNotFinite = 7,
};

/// A session's error, with the reason the C++ side or the file system gave.
NSError *sessionError(NSInteger code, NSString *reason)
{
	return [NSError errorWithDomain:NPCSessionErrorDomain
							   code:code
						   userInfo:@{NSLocalizedDescriptionKey : reason ?: @"Unknown session error"}];
}

// No lock here on purpose. Everything a session call touches is per call: pugixml parses into a
// document the call owns (it has no mutable global state unless set_memory_management_functions is
// called, which this build never does), and every string conversion goes through caller-owned
// buffers (NppSession.cpp). The encoding layer's one shared converter is not used, so a session read
// can run beside an encoding load — and a network-path question, which is the host's code, can read
// a session itself without deadlocking.

/// `std::wstring` here holds UTF-16 code units, one per element (compat/windows.h documents the same
/// convention for MultiByteToWideChar), so the NSString round trip goes through unichar.
std::wstring wstringFromNSString(NSString *string)
{
	const NSUInteger length = string.length;
	std::wstring result;
	result.reserve(length);
	if (length == 0)
		return result;
	std::vector<unichar> units(length);
	[string getCharacters:units.data() range:NSMakeRange(0, length)];
	for (unichar unit : units)
		result.push_back(static_cast<wchar_t>(unit));
	return result;
}

NSString *stringFromWString(const std::wstring &string)
{
	if (string.empty())
		return @"";
	std::vector<unichar> units;
	units.reserve(string.size());
	for (wchar_t unit : string)
		units.push_back(static_cast<unichar>(unit & 0xFFFF));
	return [NSString stringWithCharacters:units.data() length:units.size()];
}

NPCSessionPosition *positionFrom(const Position &position)
{
	NPCSessionPosition *result = [NPCSessionPosition new];
	result.firstVisibleLine = position._firstVisibleLine;
	result.startPos = position._startPos;
	result.endPos = position._endPos;
	result.xOffset = position._xOffset;
	result.selMode = position._selMode;
	result.scrollWidth = position._scrollWidth;
	result.offset = position._offset;
	result.wrapCount = position._wrapCount;
	return result;
}

NPCSessionMapPosition *mapPositionFrom(const MapPosition &map)
{
	NPCSessionMapPosition *result = [NPCSessionMapPosition new];
	result.firstVisibleDisplayLine = map._firstVisibleDisplayLine;
	result.firstVisibleDocLine = map._firstVisibleDocLine;
	result.lastVisibleDocLine = map._lastVisibleDocLine;
	result.nbLine = map._nbLine;
	result.higherPos = map._higherPos;
	result.width = map._width;
	result.height = map._height;
	result.wrapIndentMode = map._wrapIndentMode;
	result.kByteInDoc = map._KByteInDoc;
	result.isWrap = map._isWrap;
	return result;
}

MapPosition cppMapPosition(NPCSessionMapPosition *map)
{
	MapPosition result;
	if (!map)
		return result;
	result._firstVisibleDisplayLine = static_cast<intptr_t>(map.firstVisibleDisplayLine);
	result._firstVisibleDocLine = static_cast<intptr_t>(map.firstVisibleDocLine);
	result._lastVisibleDocLine = static_cast<intptr_t>(map.lastVisibleDocLine);
	result._nbLine = static_cast<intptr_t>(map.nbLine);
	result._higherPos = static_cast<intptr_t>(map.higherPos);
	result._width = static_cast<intptr_t>(map.width);
	result._height = static_cast<intptr_t>(map.height);
	result._wrapIndentMode = static_cast<intptr_t>(map.wrapIndentMode);
	result._KByteInDoc = static_cast<intptr_t>(map.kByteInDoc);
	result._isWrap = map.isWrap ? true : false;
	return result;
}

Position cppPosition(NPCSessionPosition *position)
{
	Position result;
	if (!position)
		return result;
	result._firstVisibleLine = static_cast<intptr_t>(position.firstVisibleLine);
	result._startPos = static_cast<intptr_t>(position.startPos);
	result._endPos = static_cast<intptr_t>(position.endPos);
	result._xOffset = static_cast<intptr_t>(position.xOffset);
	result._selMode = static_cast<intptr_t>(position.selMode);
	result._scrollWidth = static_cast<intptr_t>(position.scrollWidth);
	result._offset = static_cast<intptr_t>(position.offset);
	result._wrapCount = static_cast<intptr_t>(position.wrapCount);
	return result;
}

NSArray<NSNumber *> *numbersFromLines(const std::vector<size_t> &lines)
{
	NSMutableArray<NSNumber *> *result = [NSMutableArray arrayWithCapacity:lines.size()];
	for (size_t line : lines)
		[result addObject:@(static_cast<long long>(line))];
	return result;
}

std::vector<size_t> linesFromNumbers(NSArray<NSNumber *> *numbers)
{
	std::vector<size_t> result;
	result.reserve(numbers.count);
	for (NSNumber *number in numbers) {
		const long long value = number.longLongValue;
		if (value >= 0)
			result.push_back(static_cast<size_t>(value));
	}
	return result;
}

NPCSessionFile *fileFrom(const sessionFileInfo &info)
{
	NPCSessionFile *result = [NPCSessionFile new];
	result.fileName = stringFromWString(info._fileName);
	result.languageName = stringFromWString(info._langName);
	result.marks = numbersFromLines(info._marks);
	result.foldStates = numbersFromLines(info._foldStates);
	result.encoding = info._encoding;
	result.isUserReadOnly = info._isUserReadOnly;
	result.isMonitoring = info._isMonitoring;
	result.individualTabColour = info._individualTabColour;
	result.isRTL = info._isRTL;
	result.isPinned = info._isPinned;
	result.isUntitledTabRenamed = info._isUntitledTabRenamed;
	result.backupFilePath = stringFromWString(info._backupFilePath);
	result.originalFileLastModifTimestampLow = info._originalFileLastModifTimestamp.dwLowDateTime;
	result.originalFileLastModifTimestampHigh = info._originalFileLastModifTimestamp.dwHighDateTime;
	result.position = positionFrom(info);
	result.mapPosition = mapPositionFrom(info._mapPos);
	return result;
}

sessionFileInfo cppFile(NPCSessionFile *file)
{
	const std::wstring fileName = wstringFromNSString(file.fileName ?: @"");
	const std::wstring languageName = wstringFromNSString(file.languageName ?: @"");
	const std::wstring backupFilePath = wstringFromNSString(file.backupFilePath ?: @"");

	FILETIME timestamp{};
	timestamp.dwLowDateTime = file.originalFileLastModifTimestampLow;
	timestamp.dwHighDateTime = file.originalFileLastModifTimestampHigh;

	sessionFileInfo info(fileName.c_str(), languageName.c_str(),
		static_cast<int>(file.encoding), file.isUserReadOnly ? true : false,
		file.isPinned ? true : false, file.isUntitledTabRenamed ? true : false,
		cppPosition(file.position), backupFilePath.c_str(), timestamp, cppMapPosition(file.mapPosition));
	info._isMonitoring = file.isMonitoring ? true : false;
	info._individualTabColour = static_cast<int>(file.individualTabColour);
	info._isRTL = file.isRTL ? true : false;
	info._marks = linesFromNumbers(file.marks ?: @[]);
	info._foldStates = linesFromNumbers(file.foldStates ?: @[]);
	return info;
}

NPCSessionData *sessionFrom(const Session &session)
{
	NPCSessionData *result = [NPCSessionData new];
	result.activeView = static_cast<NSInteger>(session._activeView);
	result.activeMainIndex = static_cast<NSInteger>(session._activeMainIndex);
	result.activeSubIndex = static_cast<NSInteger>(session._activeSubIndex);
	result.includeFileBrowser = session._includeFileBrowser;
	result.fileBrowserSelectedItem = stringFromWString(session._fileBrowserSelectedItem);

	NSMutableArray<NPCSessionFile *> *mainFiles = [NSMutableArray arrayWithCapacity:session._mainViewFiles.size()];
	for (const sessionFileInfo &info : session._mainViewFiles)
		[mainFiles addObject:fileFrom(info)];
	NSMutableArray<NPCSessionFile *> *subFiles = [NSMutableArray arrayWithCapacity:session._subViewFiles.size()];
	for (const sessionFileInfo &info : session._subViewFiles)
		[subFiles addObject:fileFrom(info)];
	result.mainViewFiles = mainFiles;
	result.subViewFiles = subFiles;

	NSMutableArray<NPCSessionFileBrowserRoot *> *roots =
		[NSMutableArray arrayWithCapacity:session._fileBrowserRoots.size()];
	for (const FileBrowserRootsInfo &info : session._fileBrowserRoots) {
		NPCSessionFileBrowserRoot *rootInfo = [NPCSessionFileBrowserRoot new];
		rootInfo.root = stringFromWString(info._root);
		NSMutableArray<NSString *> *expanded =
			[NSMutableArray arrayWithCapacity:info._expandedPaths.size()];
		for (const std::wstring &path : info._expandedPaths)
			[expanded addObject:stringFromWString(path)];
		rootInfo.expandedPaths = expanded;
		[roots addObject:rootInfo];
	}
	result.fileBrowserRoots = roots;
	return result;
}

Session cppSession(NPCSessionData *data)
{
	Session session;
	session._activeView = static_cast<size_t>(MAX(data.activeView, 0));
	session._activeMainIndex = static_cast<size_t>(MAX(data.activeMainIndex, 0));
	session._activeSubIndex = static_cast<size_t>(MAX(data.activeSubIndex, 0));
	session._includeFileBrowser = data.includeFileBrowser ? true : false;
	session._fileBrowserSelectedItem = wstringFromNSString(data.fileBrowserSelectedItem ?: @"");

	for (NPCSessionFile *file in data.mainViewFiles)
		session._mainViewFiles.push_back(cppFile(file));
	for (NPCSessionFile *file in data.subViewFiles)
		session._subViewFiles.push_back(cppFile(file));

	for (NPCSessionFileBrowserRoot *root in data.fileBrowserRoots) {
		FileBrowserRootsInfo info(wstringFromNSString(root.root ?: @""));
		for (NSString *path in root.expandedPaths)
			info._expandedPaths.insert(wstringFromNSString(path ?: @""));
		session._fileBrowserRoots.push_back(info);
	}
	return session;
}

/// Reads the file into `document`; the reader's own parse flags, as NppXml::loadFile sets them.
bool loadDocument(const std::string &path, pugi::xml_document &document, std::string *errorMessage)
{
	const pugi::xml_parse_result result = document.load_file(
		path.c_str(), pugi::parse_default | pugi::parse_comments | pugi::parse_declaration);
	if (result.status != pugi::status_ok) {
		if (errorMessage)
			*errorMessage = result.description();
		return false;
	}
	return true;
}

}  // namespace

@implementation NPCSessionPosition

- (instancetype)init
{
	self = [super init];
	if (self) {
		// Parameters.h:87-96 defaults, which the reader falls back to.
		_scrollWidth = 1;
	}
	return self;
}

@end

@implementation NPCSessionMapPosition

- (instancetype)init
{
	self = [super init];
	if (self) {
		// Parameters.h:99-120 defaults, including the 512 KB peek limit.
		_firstVisibleDisplayLine = -1;
		_firstVisibleDocLine = -1;
		_lastVisibleDocLine = -1;
		_nbLine = -1;
		_higherPos = -1;
		_width = -1;
		_height = -1;
		_wrapIndentMode = -1;
		_kByteInDoc = 512;
		_isWrap = NO;
	}
	return self;
}

@end

@implementation NPCSessionFile

- (instancetype)init
{
	self = [super init];
	if (self) {
		_fileName = @"";
		_languageName = @"";
		_marks = @[];
		_foldStates = @[];
		_encoding = -1;
		_individualTabColour = -1;
		_backupFilePath = @"";
		_position = [NPCSessionPosition new];
		_mapPosition = [NPCSessionMapPosition new];
	}
	return self;
}

@end

@implementation NPCSessionFileBrowserRoot

- (instancetype)init
{
	self = [super init];
	if (self) {
		_root = @"";
		_expandedPaths = @[];
	}
	return self;
}

@end

@implementation NPCSessionData

- (instancetype)init
{
	self = [super init];
	if (self) {
		_activeView = 0;
		_activeMainIndex = 0;
		_activeSubIndex = 0;
		_includeFileBrowser = NO;
		_fileBrowserSelectedItem = @"";
		_mainViewFiles = @[];
		_subViewFiles = @[];
		_fileBrowserRoots = @[];
	}
	return self;
}

@end

@implementation NPCSession

+ (NPCSessionData *)readSessionAtPath:(NSString *)path
                      backupDirectory:(NSString *)backupDirectory
                   allowsNetworkPaths:(BOOL (^)(NSString *))allowsNetworkPaths
                                error:(NSError **)error
{
	@try {
		NSFileManager *files = [NSFileManager defaultManager];
		if (![files fileExistsAtPath:path]) {
			if (error)
				*error = sessionError(NPCSessionErrorFileNotFound,
					[NSString stringWithFormat:@"“%@” does not exist.", path]);
			return nil;
		}

		pugi::xml_document document;
		std::string parseFailure;
		if (!loadDocument(path.fileSystemRepresentation, document, &parseFailure)) {
			if (error)
				*error = sessionError(NPCSessionErrorMalformed,
					[NSString stringWithFormat:@"“%@” is not readable XML: %s", path,
						parseFailure.c_str()]);
			return nil;
		}

		Session session;
		NppSession::Environment environment;
		environment.backupDirectory = backupDirectory.fileSystemRepresentation;
		if (allowsNetworkPaths) {
			BOOL (^question)(NSString *) = [allowsNetworkPaths copy];
			environment.allowsNetworkPath = [question](const std::string &utf8Path) {
				NSString *string =
					[[NSString alloc] initWithBytes:utf8Path.data()
											 length:utf8Path.size()
										   encoding:NSUTF8StringEncoding];
				return question(string ?: @"") ? true : false;
			};
		}

		bool needsFileUpdate = false;
		const NppSession::ReadResult result = NppSession::getSessionFromXmlTree(
			document, session, environment, true, &needsFileUpdate);

		switch (result) {
			case NppSession::ReadResult::ok:
				break;
			case NppSession::ReadResult::notFound:
				if (error)
					*error = sessionError(NPCSessionErrorFileNotFound,
						[NSString stringWithFormat:@"“%@” does not exist.", path]);
				return nil;
			case NppSession::ReadResult::notASession:
				if (error)
					*error = sessionError(NPCSessionErrorNotASession,
						[NSString stringWithFormat:@"“%@” is not a Notepad++ session.", path]);
				return nil;
			case NppSession::ReadResult::malformed:
			default:
				if (error)
					*error = sessionError(NPCSessionErrorMalformed,
						[NSString stringWithFormat:@"“%@” is not readable XML.", path]);
				return nil;
		}

		// A skipped entry means the file no longer describes what would be loaded, which upstream
		// fixes by saving it again before it returns (Parameters.cpp:3746-3751).
		if (needsFileUpdate) {
			const std::string contents = NppSession::serializeSession(session, &document);
			std::string message;
			if (!NppSession::writeSessionFile(contents, path.fileSystemRepresentation, &message)) {
				if (error)
					*error = sessionError(NPCSessionErrorWriteFailed,
						[NSString stringWithFormat:@"“%@” could not be updated: %s", path,
							message.c_str()]);
				return nil;
			}
		}

		return sessionFrom(session);
	}
	@catch (...) {
		if (error)
			*error = sessionError(NPCSessionErrorMalformed, @"The session could not be read.");
		return nil;
	}
}

+ (BOOL)writeSession:(NPCSessionData *)session toPath:(NSString *)path error:(NSError **)error
{
	@try {
		// The previous file lends its unknown content; a file that is missing or unreadable simply
		// has none (a malformed one is replaced, which is what SES-WRITE-1 wants).
		pugi::xml_document previous;
		pugi::xml_document *previousPointer = nullptr;
		if ([[NSFileManager defaultManager] fileExistsAtPath:path]) {
			std::string ignored;
			if (loadDocument(path.fileSystemRepresentation, previous, &ignored))
				previousPointer = &previous;
		}

		const std::string contents =
			NppSession::serializeSession(cppSession(session), previousPointer);

		std::string message;
		if (!NppSession::writeSessionFile(contents, path.fileSystemRepresentation, &message)) {
			if (error)
				*error = sessionError(NPCSessionErrorWriteFailed,
					[NSString stringWithFormat:@"“%@” could not be written: %s", path,
						message.c_str()]);
			return NO;
		}
		return YES;
	}
	@catch (...) {
		if (error)
			*error = sessionError(NPCSessionErrorWriteFailed, @"The session could not be written.");
		return NO;
	}
}

+ (uint64_t)fileTimeFromDate:(NSDate *)date error:(NSError **)error
{
	const double interval = date.timeIntervalSince1970;
	if (!std::isfinite(interval)) {
		if (error)
			*error = sessionError(NPCSessionErrorFileTimeOutOfRange,
				@"A date that is not finite has no FILETIME.");
		if (error)
			*error = sessionError(NPCSessionErrorNotFinite, @"A date that is not finite has no FILETIME.");
		return 0;
	}
	double integral = 0;
	const double fraction = std::modf(interval, &integral);
	// `Date`'s seconds must fit int64 before anything is converted, or the cast is undefined.
	if (integral < -9.2e18 || integral > 9.2e18) {
		if (error)
			*error = sessionError(NPCSessionErrorFileTimeOutOfRange,
				@"A date that far from 1970 has no FILETIME.");
		return 0;
	}
	int64_t seconds = static_cast<int64_t>(integral);
	int64_t nanoseconds = static_cast<int64_t>(std::llround(fraction * 1e9));
	if (nanoseconds >= 1000000000) {
		seconds += 1;
		nanoseconds -= 1000000000;
	} else if (nanoseconds <= -1000000000) {
		seconds -= 1;
		nanoseconds += 1000000000;
	}

	uint64_t ticks = 0;
	switch (NppSession::ticksFromUnixSeconds(seconds, nanoseconds, &ticks)) {
		case NppSession::FileTimeResult::ok:
			return ticks;
		case NppSession::FileTimeResult::beforeEpoch:
			if (error)
				*error = sessionError(NPCSessionErrorBefore1601,
					@"A date before 1601-01-01 UTC has no FILETIME.");
			return 0;
		case NppSession::FileTimeResult::outOfRange:
		default:
			if (error)
				*error = sessionError(NPCSessionErrorFileTimeOutOfRange,
					@"The date is outside FILETIME's 100 ns range.");
			return 0;
	}
}

+ (uint64_t)fileTimeFromUnixSeconds:(int64_t)seconds
					   nanoseconds:(int64_t)nanoseconds
							 error:(NSError **)error
{
	uint64_t ticks = 0;
	switch (NppSession::ticksFromUnixSeconds(seconds, nanoseconds, &ticks)) {
		case NppSession::FileTimeResult::ok:
			return ticks;
		case NppSession::FileTimeResult::beforeEpoch:
			if (error)
				*error = sessionError(NPCSessionErrorBefore1601,
					@"The file time is before 1601-01-01 UTC.");
			return 0;
		case NppSession::FileTimeResult::outOfRange:
		default:
			if (error)
				*error = sessionError(NPCSessionErrorFileTimeOutOfRange,
					@"The file time is outside FILETIME's 100 ns range.");
			return 0;
	}
}

+ (uint32_t)fileTimeLowFromDate:(NSDate *)date error:(NSError **)error
{
	const uint64_t ticks = [self fileTimeFromDate:date error:error];
	return static_cast<uint32_t>(ticks & 0xFFFFFFFFu);
}

+ (uint32_t)fileTimeHighFromDate:(NSDate *)date error:(NSError **)error
{
	const uint64_t ticks = [self fileTimeFromDate:date error:error];
	return static_cast<uint32_t>(ticks >> 32);
}

+ (NSDate *)dateFromFileTimeLow:(uint32_t)low high:(uint32_t)high error:(NSError **)error
{
	const uint64_t ticks = (static_cast<uint64_t>(high) << 32) | static_cast<uint64_t>(low);
	int64_t seconds = 0;
	int64_t nanoseconds = 0;
	switch (NppSession::unixTimeFromTicks(ticks, &seconds, &nanoseconds)) {
		case NppSession::FileTimeResult::ok:
			return [NSDate dateWithTimeIntervalSince1970:static_cast<double>(seconds)
													   + static_cast<double>(nanoseconds) / 1e9];
		case NppSession::FileTimeResult::beforeEpoch:
			if (error)
				*error = sessionError(NPCSessionErrorBefore1601,
					@"The file time is before 1601-01-01 UTC.");
			return nil;
		case NppSession::FileTimeResult::outOfRange:
		default:
			if (error)
				*error = sessionError(NPCSessionErrorFileTimeOutOfRange,
					@"The file time is outside the range a date can name.");
			return nil;
	}
}

@end
