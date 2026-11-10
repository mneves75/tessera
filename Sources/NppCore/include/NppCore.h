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

NS_ASSUME_NONNULL_END
