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

/// Tessera's stand-in for Windows' ANSI code page (no ACP exists on macOS); 1252 by default.
/// It is the Scintilla code page of a document that stays in raw ANSI bytes.
@property (nonatomic) NSInteger ansiCodePage;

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
/// `UTF8NoBOM`, and pure ASCII becomes `UTF8NoBOM` because "Apply to opened ANSI files" defaults
/// to on (Parameters.h:500).
@property (nonatomic, readonly) NPCUniMode uniMode;

/// The buffer's code page; -1 means none. A forced or detected 65001 is reported as none, because
/// Notepad++ stores UTF-8 as a UniMode (Buffer.cpp:1168).
@property (nonatomic, readonly) NSInteger codePage;

/// Whether the bytes opened with a BOM (Buffer.cpp:2262).
@property (nonatomic, readonly) BOOL hasBOM;

/// Notepad++'s EOL view of the loaded text (getEOLFormatForm, Buffer.cpp:69): the first line break
/// decides; `NPCEolUnknown` when there is none, which the buffer then fills with the new-document
/// default (Buffer.cpp:247-251).
@property (nonatomic, readonly) NPCEolType eol;

/// Exactly the bytes Scintilla's document receives: UTF-8 for every Unicode mode and for any code
/// page, the file's own bytes for an undetected ANSI file.
@property (nonatomic, copy, readonly) NSData *documentBytes;

/// What SCI_SETCODEPAGE the document needs: 65001 for every mode but raw ANSI, the ANSI code page
/// for a document that stays in raw ANSI bytes (ScintillaEditView.cpp:2480-2504 follows the buffer's
/// UniMode the same way).
@property (nonatomic, readonly) NSInteger scintillaCodePage;

@end

/// Notepad++'s encoding logic, callable from Swift.
@interface NPCEncoding : NSObject

/// Loads file bytes the way FileManager::copyFileContentToScintilla does in its default mode
/// (Windows' "UTF-8 for worldwide language support" off): BOM first, then uchardet when enabled
/// (ignoring TIS-620), then Utf8_16's own detection, in 128 KiB + 4 blocks with an incomplete
/// multibyte character carried into the next block. HTML/XML declared encodings are M2.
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

/// Converts bytes in `codePage` to the UTF-8 a document holds (WcharMbcsConvertor::encode,
/// Buffer.cpp:2295). `codePage` 65001 passes the bytes through, as Notepad++ does.
+ (nullable NSData *)documentBytesFromBytes:(NSData *)bytes
                                   codePage:(NSInteger)codePage
                                      error:(NSError *_Nullable *_Nullable)error;

/// Converts a document's UTF-8 to bytes in `codePage`, the way Notepad++ writes them back
/// (Buffer.cpp:1610-1630). Unmappable characters become '?'.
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
