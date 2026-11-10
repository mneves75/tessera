// Tessera's Objective-C façade over Notepad++ v8.9.9's encoding logic (NppCore).
//
// This is the only NppCore header Swift imports, and it is pure Objective-C on purpose: the
// vendored code is C++ (Utf8_16, uchardet, EncodingMapper) and NppCore must not leak STL types,
// C++ exceptions or Notepad++ classes into Swift. Bytes cross as NSData, results as immutable
// objects, failures as NSError. The .mm implementation catches every C++ exception.

#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// Notepad++'s UniMode (MISC/Common/NppConstants.h:178); the raw values are Notepad++'s.
typedef NS_ENUM(NSInteger, NPCUniMode) {
	NPCUniMode8Bit NS_SWIFT_NAME(ansi) = 0,                   // bytes kept as they are
	NPCUniModeUTF8 NS_SWIFT_NAME(utf8) = 1,                   // UTF-8 with BOM
	NPCUniModeUTF16BE NS_SWIFT_NAME(utf16BE) = 2,             // UTF-16 big endian with BOM
	NPCUniModeUTF16LE NS_SWIFT_NAME(utf16LE) = 3,             // UTF-16 little endian with BOM
	NPCUniModeUTF8NoBOM NS_SWIFT_NAME(utf8NoBOM) = 4,         // UTF-8 without BOM
	NPCUniMode7Bit NS_SWIFT_NAME(ascii7Bit) = 5,              // pure ASCII, treated as ANSI
	NPCUniModeUTF16BENoBOM NS_SWIFT_NAME(utf16BENoBOM) = 6,
	NPCUniModeUTF16LENoBOM NS_SWIFT_NAME(utf16LENoBOM) = 7,
};

/// Notepad++'s EolType (NppConstants.h:167).
typedef NS_ENUM(NSInteger, NPCEolType) {
	NPCEolWindows NS_SWIFT_NAME(windows) = 0,  // CR LF
	NPCEolMac NS_SWIFT_NAME(mac) = 1,          // CR
	NPCEolUnix NS_SWIFT_NAME(unix) = 2,        // LF
	NPCEolUnknown NS_SWIFT_NAME(unknown) = 3,  // no line break in the bytes that decided it
};

/// Inputs to a load that Notepad++ keeps in preferences and in the buffer being loaded.
@interface NPCLoadOptions : NSObject

/// Preferences > MISC > Autodetect character encoding.
@property (nonatomic) BOOL detectsEncoding;

/// `defaultCodepage()` in the UTF-8 system mode (Parameters.h:1706-1715): the code page a file with
/// no BOM, no valid UTF-8 and no detected code page is converted from (Buffer.cpp:2333). 1252 by
/// default; EditorKit derives it from the first macOS preferred language (ENC-SYS-1).
@property (nonatomic) NSInteger defaultCodePage;

/// A code page already chosen for this buffer (Encoding > Character sets, or a reload after one).
/// -1 means none, which is the normal open-a-file case.
@property (nonatomic) NSInteger forcedCodePage;

+ (instancetype)defaultOptions;

@end

/// The immutable outcome of loading bytes, mirroring the fields Notepad++ sets while loading
/// (Buffer.cpp:2225-2360 and FileManager::setLoadedBufferEncodingAndEol, Buffer.cpp:1144).
@interface NPCLoadResult : NSObject

/// What Utf8_16_Read detected (or was forced), before Notepad++ resolves it for the buffer.
@property (nonatomic, readonly) NPCUniMode detectedUniMode;

/// The buffer's UniMode after Notepad++'s resolution (Buffer.cpp:1144-1175): a code page becomes
/// `UTF8NoBOM`, and pure ASCII becomes `UTF8NoBOM` because the system code page is UTF-8: uchardet
/// reports it as `uni7Bit`, the UTF-8 mode gives that mode code page 65001 (Buffer.cpp:2319-2323),
/// and 65001 resolves to UTF-8 without BOM (ADR 0006). "Apply to opened ANSI files" is not the
/// reason — it only decides `uni7Bit` when there is no code page at all (Buffer.cpp:1166-1167).
@property (nonatomic, readonly) NPCUniMode uniMode;

/// The buffer's code page; -1 means none. A forced, detected or system 65001 is reported as none,
/// because Notepad++ stores UTF-8 as a UniMode (Buffer.cpp:1168).
@property (nonatomic, readonly) NSInteger codePage;

/// Whether the bytes opened with a BOM (Buffer.cpp:2262).
@property (nonatomic, readonly) BOOL hasBOM;

/// Notepad++'s EOL view of the loaded text (getEOLFormatForm, Buffer.cpp:69): the first line break
/// decides; `NPCEolUnknown` when there is none, which the buffer then fills with the new-document
/// default (Buffer.cpp:2197-2210).
@property (nonatomic, readonly) NPCEolType eol;

/// Exactly the bytes Scintilla's document receives. Every document is UTF-8: in the UTF-8 system
/// mode even a file with no BOM and no detected code page is converted from the default code page
/// (Buffer.cpp:2309-2340), so no document keeps raw ANSI bytes.
@property (nonatomic, copy, readonly) NSData *documentBytes;

@end

/// Notepad++'s encoding logic, callable from Swift.
@interface NPCEncoding : NSObject

/// Loads file bytes the way FileManager::copyFileContentToScintilla does in the UTF-8 system code
/// page mode (Buffer.cpp:2309-2340, ADR 0006): BOM first, then uchardet when enabled (ignoring
/// TIS-620), then Utf8_16's own detection, in 128 KiB + 4 blocks with an incomplete multibyte
/// character carried into the next block. A `uni8Bit` block is converted from
/// `options.defaultCodePage`; pure ASCII gets code page 65001. HTML/XML declared encodings are M2.
/// An unsupported code page is an error, never a substitute.
+ (nullable NPCLoadResult *)loadBytes:(NSData *)bytes
                              options:(NPCLoadOptions *)options
                                error:(NSError *_Nullable *_Nullable)error;

/// The exact file bytes FileManager::saveBuffer writes for a document (Buffer.cpp:1510-1660):
/// `Utf8_16_Write` in `uniMode` (which supplies the BOM), after converting UTF-8 to `codePage` in
/// 128 KiB blocks when a code page is set. Unmappable characters become '?'.
+ (nullable NSData *)fileBytesForDocument:(NSData *)documentBytes
                                  uniMode:(NPCUniMode)uniMode
                                 codePage:(NSInteger)codePage
                                    error:(NSError *_Nullable *_Nullable)error;

/// The generated tables, for the ENC-CP-1 tests and the oracle: the single bytes a code page
/// assigns, the bytes that lead a two-byte sequence, and, for a DBCS page, the assigned
/// `lead << 8 | trail` pairs as a 65,536-bit set (bit set = assigned).
+ (NSIndexSet *)assignedBytesForCodePage:(NSInteger)codePage;
+ (NSIndexSet *)leadBytesForCodePage:(NSInteger)codePage;
+ (NSData *)assignedPairsForCodePage:(NSInteger)codePage;

/// The bytes a UTF-16 unit maps to in this code page: `lead << 8 | trail`, or the byte itself, or -1
/// when the code page does not map that unit. Microsoft's WCTABLE for the Windows code pages (best
/// fit included), the inverse byte table for the unicode.org ones.
+ (NSInteger)bytesForUnit:(uint16_t)unit inCodePage:(NSInteger)codePage;

/// Whether `byte` starts a two-byte sequence in this code page (Win32's IsDBCSLeadByteEx).
+ (BOOL)isDBCSLeadByte:(uint8_t)byte inCodePage:(NSInteger)codePage;

/// Converts bytes in `codePage` to the UTF-8 a document holds (WcharMbcsConvertor::encode,
/// Buffer.cpp:2292-2298). `codePage` 65001 passes the bytes through, as Notepad++ does.
+ (nullable NSData *)documentBytesFromBytes:(NSData *)bytes
                                   codePage:(NSInteger)codePage
                                      error:(NSError *_Nullable *_Nullable)error;

/// One chunk of WcharMbcsConvertor::encode, with the count of trailing bytes that formed an
/// incomplete multibyte character — the caller carries them into the next block (Buffer.cpp:2349).
/// The loader does this internally; ENC-EX-1's tests need to see the count.
+ (nullable NSData *)documentBytesFromChunk:(NSData *)bytes
							   fromCodePage:(NSInteger)fromCodePage
								 toCodePage:(NSInteger)toCodePage
						 bytesNotProcessed:(NSInteger *)bytesNotProcessed
									  error:(NSError *_Nullable *_Nullable)error;

/// Converts a document's UTF-8 to bytes in `codePage`, the way Notepad++ writes them back
/// (Buffer.cpp:1623-1638). Unmappable characters become '?'.
+ (nullable NSData *)bytesFromDocumentBytes:(NSData *)documentBytes
                                   codePage:(NSInteger)codePage
                                      error:(NSError *_Nullable *_Nullable)error;

/// Notepad++'s code page for a uchardet charset name (EncodingMapper::getEncodingFromString).
+ (NSInteger)codePageForCharsetName:(NSString *)charsetName;

/// Notepad++'s code page for a menu index of Encoding > Character sets, and the reverse
/// (EncodingMapper::getEncodingFromIndex / getIndexFromEncoding).
+ (NSInteger)codePageForMenuIndex:(NSInteger)index;
+ (NSInteger)menuIndexForCodePage:(NSInteger)codePage;

/// The uchardet charset name for these bytes, exactly as detectCodepage asks uchardet
/// ("" when uchardet recognises nothing).
+ (NSString *)detectedCharsetNameForBytes:(NSData *)bytes;

@end

// MARK: - session.xml (ADR 0007, 02-formats/session.md)
//
// Notepad++ v8.9.9's reader and writer, extracted into NppCore. Swift builds and reads these
// immutable values and never sees XML; the file-level procedure (backup, verification, restore,
// snapshot payloads) belongs to EditorKit.

/// A view's scroll and selection state (Parameters.h:87-96). The positions are Scintilla byte
/// offsets and the first visible line is a document line, exactly as upstream stores them.
@interface NPCSessionPosition : NSObject

@property (nonatomic) int64_t firstVisibleLine;
@property (nonatomic) int64_t startPos;
@property (nonatomic) int64_t endPos;
@property (nonatomic) int64_t xOffset;
@property (nonatomic) int64_t selMode;
@property (nonatomic) int64_t scrollWidth;
@property (nonatomic) int64_t offset;
@property (nonatomic) int64_t wrapCount;

@end

/// The Document Map's position (Parameters.h:99-120); written even when the map is unused.
@interface NPCSessionMapPosition : NSObject

@property (nonatomic) int64_t firstVisibleDisplayLine;
@property (nonatomic) int64_t firstVisibleDocLine;
@property (nonatomic) int64_t lastVisibleDocLine;
@property (nonatomic) int64_t nbLine;
@property (nonatomic) int64_t higherPos;
@property (nonatomic) int64_t width;
@property (nonatomic) int64_t height;
@property (nonatomic) int64_t wrapIndentMode;
/// 512 KB, `MapPosition::getMaxPeekLenInKB`.
@property (nonatomic) int64_t kByteInDoc;
@property (nonatomic) BOOL isWrap;

@end

/// One `<File>` entry (Parameters.h:123-151).
///
/// `originalFileLastModifTimestampLow`/`High` are the FILETIME halves Notepad++ writes: 100 ns
/// ticks since 1601-01-01 UTC, which no `double` date can hold exactly, so they are kept as the two
/// integers the file stores. `NPCSession` converts them to and from `Date`.
@interface NPCSessionFile : NSObject

/// The full path, or the untitled name (`new 1`). A Windows path is kept verbatim.
@property (nonatomic, copy) NSString *fileName;
@property (nonatomic, copy) NSString *languageName;
/// Bookmarked lines (marker 20), ascending.
@property (nonatomic, copy) NSArray<NSNumber *> *marks;
/// Folded header lines.
@property (nonatomic, copy) NSArray<NSNumber *> *foldStates;
/// The buffer's code page, -1 when it has none.
@property (nonatomic) NSInteger encoding;
@property (nonatomic) BOOL isUserReadOnly;
/// Tail -f mode: written as `userReadOnly="no"` even when the buffer is read-only.
@property (nonatomic) BOOL isMonitoring;
/// -1 none, 0-4 tab colours 1-5.
@property (nonatomic) NSInteger individualTabColour;
@property (nonatomic) BOOL isRTL;
@property (nonatomic) BOOL isPinned;
/// Written only for an untitled tab that was renamed.
@property (nonatomic) BOOL isUntitledTabRenamed;
/// The snapshot payload this buffer was restored from, empty when it has none.
@property (nonatomic, copy) NSString *backupFilePath;
@property (nonatomic) uint32_t originalFileLastModifTimestampLow;
@property (nonatomic) uint32_t originalFileLastModifTimestampHigh;
@property (nonatomic, strong) NPCSessionPosition *position;
@property (nonatomic, strong) NPCSessionMapPosition *mapPosition;

@end

/// One File Browser root and its expanded folders (Parameters.h:153-160).
@interface NPCSessionFileBrowserRoot : NSObject

@property (nonatomic, copy) NSString *root;
@property (nonatomic, copy) NSArray<NSString *> *expandedPaths;

@end

/// A whole session: two views and the file browser (Parameters.h:162-174).
@interface NPCSessionData : NSObject

/// 0 main, 1 sub.
@property (nonatomic) NSInteger activeView;
@property (nonatomic) NSInteger activeMainIndex;
@property (nonatomic) NSInteger activeSubIndex;
/// Whether `<FileBrowser>` is written at all (`Session::_includeFileBrowser`).
@property (nonatomic) BOOL includeFileBrowser;
@property (nonatomic, copy) NSString *fileBrowserSelectedItem;
@property (nonatomic, copy) NSArray<NPCSessionFile *> *mainViewFiles;
@property (nonatomic, copy) NSArray<NPCSessionFile *> *subViewFiles;
@property (nonatomic, copy) NSArray<NPCSessionFileBrowserRoot *> *fileBrowserRoots;

@end

/// `session.xml`, through Notepad++'s own reader and writer.
///
/// Every failure is an `NSError` in `NPCErrorDomain`: a missing file, a file that is not a session,
/// malformed XML, or a failed write. A C++ exception never crosses this header.
@interface NPCSession : NSObject

/// `NppParameters::getSessionFromXmlTree` (Parameters.cpp:3416-3755).
///
/// `backupDirectory` is `<settings>/backup/`: a `backupFilePath` the file points at outside it is
/// reduced to its file name inside it, as upstream does (Parameters.cpp:3577-3621).
/// `allowsNetworkPaths` is upstream's server whitelist and its dialog as one question: false skips
/// that entry. Nil allows every path, which is ADR 0007's default.
///
/// When an entry is skipped the file is rewritten in place without it, which is what upstream does
/// before it returns (`bNeedsSessionXmlFileUpdateAfter`).
+ (nullable NPCSessionData *)readSessionAtPath:(NSString *)path
                               backupDirectory:(NSString *)backupDirectory
                            allowsNetworkPaths:(BOOL (^_Nullable)(NSString *path))allowsNetworkPaths
                                         error:(NSError *_Nullable *_Nullable)error
	NS_SWIFT_NAME(readSession(atPath:backupDirectory:allowsNetworkPaths:));

/// `NppParameters::writeSession`'s document (Parameters.cpp:4830-4930), written through a temporary
/// file and a rename so a reader never sees a half-written file.
///
/// The file being replaced, when it parses, lends its unknown attributes and elements to the new one
/// (02-formats/session.md, "Unknown attributes and elements are preserved"). SES-WRITE-1's backup,
/// verification and restore are EditorKit's.
+ (BOOL)writeSession:(NPCSessionData *)session
              toPath:(NSString *)path
               error:(NSError *_Nullable *_Nullable)error
	NS_SWIFT_NAME(write(_:toPath:));

/// FILETIME's 100 ns ticks since 1601-01-01 UTC, with checked integer arithmetic: a date before
/// 1601-01-01, a value whose 100 ns count does not fit 64 bits, and a non-finite date are errors
/// rather than a wrapped or truncated answer.
+ (uint64_t)fileTimeFromDate:(NSDate *)date
                       error:(NSError *_Nullable *_Nullable)error;
+ (uint64_t)fileTimeFromUnixSeconds:(int64_t)seconds
                        nanoseconds:(int64_t)nanoseconds
                              error:(NSError *_Nullable *_Nullable)error;
+ (uint32_t)fileTimeLowFromDate:(NSDate *)date
                          error:(NSError *_Nullable *_Nullable)error;
+ (uint32_t)fileTimeHighFromDate:(NSDate *)date
                           error:(NSError *_Nullable *_Nullable)error;
/// The date a FILETIME pair names. A pair whose high bit is set names no second count this side of
/// the range and is an error; the two halves themselves always round-trip through a session.
+ (nullable NSDate *)dateFromFileTimeLow:(uint32_t)low
                                    high:(uint32_t)high
                                   error:(NSError *_Nullable *_Nullable)error
	NS_SWIFT_NAME(date(fromFileTimeLow:high:));

@end

NS_ASSUME_NONNULL_END
