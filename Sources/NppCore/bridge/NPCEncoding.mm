// NppCore's Objective-C++ façade: Notepad++'s load and save decision, wrapped for Swift.
//
// The logic below is Notepad++ v8.9.9's, in the order FileManager uses it; only the Win32 I/O is
// replaced by byte buffers that Swift passes in and receives.
//
//   load  FileManager::copyFileContentToScintilla, Buffer.cpp:2225-2360, in the UTF-8 system code
//         page mode (ADR 0006: the Windows "Beta: Use Unicode UTF-8 for worldwide language support"
//         option ON), plus the empty-file rule of loadFileData (Buffer.cpp:2197-2210) and
//         resolveLoadedEncoding (Buffer.cpp:1161-1175).
//   save  FileManager::saveBuffer, Buffer.cpp:1572-1660: Utf8_16_Write in the buffer's UniMode, with
//         the document converted to the code page in blockSize chunks beforehand when one is set.
//
// Errors are engine failures (allocation) and are reported as NSError; file system failures belong
// to EditorKit, which owns the file. Every C++ exception is caught here, as the architecture
// requires (docs/spec/01-architecture.md, "The bridge contract").

#import "NppCore.h"

#include <algorithm>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

#include "Common.h"
#include "EncodingMapper.h"
#include "NppConstants.h"
#include "Utf8_16.h"
#include "codepages/CodePageTables.h"
#include "uchardet.h"

namespace {

/// Buffer.cpp:56.
constexpr size_t kBlockSize = 128 * 1024 + 4;
/// Scintilla's SC_CP_UTF8, which is also the Unicode code page number.
constexpr int kUtf8CodePage = 65001;

NSString *const NPCEncodingErrorDomain = @"NPCEncodingErrorDomain";

/// Everything below runs vendored C++ that is not reentrant: `Utf8_16_Read::convert` keeps a
/// function-local static (`Utf8_16.cpp:125`), and WcharMbcsConvertor owns one string buffer per
/// direction (compat/Common.h). The vendored file cannot be patched, so every façade entry point
/// that runs that code takes this one process-wide lock.
std::mutex g_engineMutex;

using EngineLock = std::lock_guard<std::mutex>;

/// Mirrors NppConstants.h:167; the values are documented in NppCore.h.
NPCEolType npcEol(EolType format)
{
	switch (format)
	{
		case EolType::windows: return NPCEolWindows;
		case EolType::macos: return NPCEolMac;
		case EolType::unix: return NPCEolUnix;
		case EolType::unknown: return NPCEolUnknown;
	}
	return NPCEolUnknown;
}

NSError *engineError(NSString *reason)
{
	return [NSError errorWithDomain:NPCEncodingErrorDomain
						   code:1
					   userInfo:@{NSLocalizedDescriptionKey : reason}];
}

/// Whether the generated tables or CP_UTF8 cover this code page. Windows' calls fail with
/// ERROR_INVALID_PARAMETER for anything else, and the façade turns that into an NSError instead of
/// an empty document (ENC-CP-1: an unknown code page is an error, never a substitute).
bool isKnownCodePage(int codePage)
{
	return codePage == -1 || codePage == kUtf8CodePage ||
		   tessera::codepages::find(static_cast<uint32_t>(codePage)) != nullptr;
}

/// Whether the generated tables hold this code page (CP_UTF8 is not in them).
bool hasTableForCodePage(int codePage)
{
	return tessera::codepages::find(static_cast<uint32_t>(codePage)) != nullptr;
}

/// Utf8_16.cpp:45-102 (`utf8_7bits_8bits`) reduced to a yes/no: a NUL, a stray continuation byte, a
/// 5- or 6-byte lead, or a sequence whose continuation bytes are wrong makes the bytes "not UTF-8".
/// The rules are the vendored ones; only the answer differs, and ENC-EX-5 needs it for one block.
bool isUtf8Bytes(const char *bytes, size_t length)
{
	size_t index = 0;
	while (index < length)
	{
		const unsigned char byte = static_cast<unsigned char>(bytes[index]);
		if (byte == 0)
			return false;
		if (byte < 0x80)
		{
			++index;
			continue;
		}

		size_t expected = 0;
		if ((byte & 0xE0) == 0xC0)
			expected = 2;
		else if ((byte & 0xF0) == 0xE0)
			expected = 3;
		else if ((byte & 0xF8) == 0xF0)
			expected = 4;
		else
			return false;

		if (index + expected > length)
			return false;
		for (size_t continuation = 1; continuation < expected; ++continuation)
		{
			if ((static_cast<unsigned char>(bytes[index + continuation]) & 0xC0) != 0x80)
				return false;
		}
		index += expected;
	}
	return true;
}

bool isAsciiBytes(const char *bytes, size_t length)
{
	for (size_t index = 0; index < length; ++index)
	{
		if (static_cast<unsigned char>(bytes[index]) >= 0x80)
			return false;
	}
	return true;
}

/// ENC-EX-5: the length of an incomplete UTF-8 sequence at the very end of `bytes`, or 0 when the
/// last bytes are not a character the block boundary cut. A sequence is incomplete when the block
/// ends before its continuation bytes, which is exactly the case Utf8_16 judges as invalid.
size_t truncatedUtf8TailLength(const char *bytes, size_t length)
{
	size_t start = length;
	while (start > 0 && (static_cast<unsigned char>(bytes[start - 1]) & 0xC0) == 0x80 && length - start < 3)
		--start;
	if (start == 0)
		return 0;

	const unsigned char lead = static_cast<unsigned char>(bytes[start - 1]);
	size_t expected = 0;
	if ((lead & 0xE0) == 0xC0)
		expected = 2;
	else if ((lead & 0xF0) == 0xE0)
		expected = 3;
	else if ((lead & 0xF8) == 0xF0)
		expected = 4;
	else
		return 0;

	--start;
	const size_t available = length - start;
	return available < expected ? available : 0;
}

/// FileManager::getEOLFormatForm, Buffer.cpp:69-93: the first line break decides.
EolType eolFormatForm(const char *data, size_t length)
{
	for (size_t index = 0; index != length; ++index)
	{
		if (data[index] == '\r')
			return (index + 1 < length && data[index + 1] == '\n') ? EolType::windows : EolType::macos;
		if (data[index] == '\n')
			return EolType::unix;
	}
	return EolType::unknown;
}

/// FileManager::detectCodepage, Buffer.cpp:1934-1947. TIS-620 is ignored because uchardet often
/// reports UTF-8 as TIS-620.
int detectCodepage(const char *buffer, size_t length)
{
	int codepage = -1;
	uchardet_t detector = uchardet_new();
	uchardet_handle_data(detector, buffer, static_cast<int>(length));
	uchardet_data_end(detector);
	const char *charset = uchardet_get_charset(detector);
	if (charset && strcasecmp(charset, "TIS-620") != 0)
		codepage = EncodingMapper::getInstance().getEncodingFromString(charset);
	uchardet_delete(detector);
	return codepage;
}

/// FileManager::resolveLoadedEncoding, Buffer.cpp:1161-1175, minus its `uni7Bit` branch: that branch
/// applies "Apply to opened ANSI files", which Parameters.cpp:6569-6571 forces off when the system
/// code page is UTF-8, and ADR 0006 always is. Pure ASCII therefore arrives with code page 65001
/// (Buffer.cpp:2321-2322) and leaves through the branch below.
void resolveLoadedEncoding(int &encoding, UniMode &uniMode)
{
	if (encoding != -1)
	{
		encoding = (encoding == kUtf8CodePage) ? -1 : encoding;
		uniMode = uniUTF8_NoBOM;
	}
}

/// WcharMbcsConvertor::encode over a whole buffer in blockSize chunks, carrying an incomplete
/// multibyte character into the next chunk exactly as load and save do (Buffer.cpp:2296, 1635).
std::string convertBytes(const char *bytes, size_t length, int fromCodePage, int toCodePage)
{
	std::string converted;
	WcharMbcsConvertor &converter = WcharMbcsConvertor::getInstance();

	if (length <= kBlockSize)
	{
		// One chunk, then the same end-of-file step the block loop does below: a dangling multibyte
		// character is converted once, leniently (ENC-EX-1).
		int convertedLength = 0;
		int notProcessed = 0;
		const char *whole = converter.encode(fromCodePage, toCodePage, bytes,
											static_cast<int>(length), &convertedLength, &notProcessed);
		if (whole && convertedLength > 0)
			converted.assign(whole, static_cast<size_t>(convertedLength));

		if (notProcessed > 0 && static_cast<size_t>(notProcessed) <= length)
		{
			int tailLength = 0;
			const char *tail = converter.encode(
				fromCodePage, toCodePage, bytes + length - notProcessed, notProcessed,
				&tailLength, nullptr);
			if (tail && tailLength > 0)
				converted.append(tail, static_cast<size_t>(tailLength));
		}
		return converted;
	}

	size_t offset = 0;
	size_t carry = 0;
	std::vector<char> block(kBlockSize + 8);

	while (offset < length)
	{
		std::memcpy(block.data() + carry, bytes + offset, std::min(kBlockSize - carry, length - offset));
		const size_t filled = std::min(kBlockSize - carry, length - offset);
		offset += filled;
		const size_t blockLength = filled + carry;

		int convertedLength = 0;
		int notProcessed = 0;
		const char *piece = converter.encode(fromCodePage, toCodePage, block.data(),
											 static_cast<int>(blockLength), &convertedLength, &notProcessed);
		if (piece && convertedLength > 0)
			converted.append(piece, static_cast<size_t>(convertedLength));

		carry = (notProcessed > 0 && static_cast<size_t>(notProcessed) <= blockLength)
					? static_cast<size_t>(notProcessed)
					: 0;
		if (carry > 0)
			std::memcpy(block.data(), block.data() + blockLength - carry, carry);
	}

	// A file that ends inside a multibyte character leaves bytes no character can consume. Windows
	// replaces them with the default character rather than dropping them, so keep them lossless.
	if (carry > 0)
	{
		int convertedLength = 0;
		const char *piece = converter.encode(fromCodePage, toCodePage, block.data(),
											 static_cast<int>(carry), &convertedLength, nullptr);
		if (piece && convertedLength > 0)
			converted.append(piece, static_cast<size_t>(convertedLength));
	}

	return converted;
}

/// The bytes FileManager::saveBuffer writes, byte for byte.
///
/// Notepad++ writes through Utf8_16_Write::writeFile, not through convert(): convert()
/// (Utf8_16.cpp:492-498) drains its iterator and then advances it once more before re-testing the
/// loop condition, so it reads past the end of the input and emits an extra unit. writeFile
/// (Utf8_16.cpp:398-424) re-tests `!iter8` after draining and stops exactly at the last unit. The
/// loop below is writeFile's, over Utf8_Iter and the BOM table the vendored class already provides,
/// so the bytes are writeFile's without a file and without touching the end of the input.
NSData *fileBytes(const std::string &document, UniMode mode)
{
	std::string bytes;

	// writeFile's first-write BOMs, Utf8_16.cpp:345-372.
	switch (mode)
	{
		case uniUTF8:
			bytes.append(reinterpret_cast<const char *>(Utf8_16::k_Boms[uniUTF8]), 3);
			break;
		case uni16BE:
		case uni16LE:
			bytes.append(reinterpret_cast<const char *>(Utf8_16::k_Boms[mode]), 2);
			break;
		default:
			break;
	}

	switch (mode)
	{
		case uni7Bit:
		case uni8Bit:
		case uniUTF8_NoBOM:
		case uniUTF8:
			// "Normal write": Scintilla's bytes are copied as they are.
			bytes.append(document);
			break;

		case uni16BE_NoBOM:
		case uni16LE_NoBOM:
		case uni16BE:
		case uni16LE:
		{
			Utf8_Iter iterator;
			iterator.set(reinterpret_cast<const Utf8_16::ubyte *>(document.data()), document.size(), mode);
			while (iterator)
			{
				++iterator;
				while (iterator.canGet())
				{
					Utf8_16::utf16 unit = 0;
					iterator.get(&unit);
					bytes.append(reinterpret_cast<const char *>(&unit), sizeof unit);
				}
			}
			break;
		}

		default:
			// uniEnd is a count, not a mode; Utf8_16_Write writes nothing for it either.
			break;
	}

	return [NSData dataWithBytes:bytes.data() length:bytes.size()];
}

}  // namespace

@implementation NPCLoadOptions

- (instancetype)init
{
	self = [super init];
	if (self)
	{
		// Notepad++'s defaults: auto-detection on (config.xml detectEncoding), and 1252 as the
		// default code page when the caller does not supply the locale's (ENC-SYS-1).
		_detectsEncoding = YES;
		_defaultCodePage = 1252;
		_forcedCodePage = -1;
	}
	return self;
}

+ (instancetype)defaultOptions
{
	return [[self alloc] init];
}

@end

@implementation NPCLoadResult

- (instancetype)initWithDetectedUniMode:(NPCUniMode)detectedUniMode
								uniMode:(NPCUniMode)uniMode
							   codePage:(NSInteger)codePage
								 hasBOM:(BOOL)hasBOM
									eol:(NPCEolType)eol
						  documentBytes:(NSData *)documentBytes
{
	self = [super init];
	if (self)
	{
		_detectedUniMode = detectedUniMode;
		_uniMode = uniMode;
		_codePage = codePage;
		_hasBOM = hasBOM;
		_eol = eol;
		_documentBytes = [documentBytes copy];
	}
	return self;
}

@end

@implementation NPCEncoding

+ (NPCLoadResult *)loadBytes:(NSData *)bytes options:(NPCLoadOptions *)options error:(NSError **)error
{
	EngineLock lock(g_engineMutex);
	@try
	{
		const char *fileBytesPointer = static_cast<const char *>(bytes.bytes);
		const size_t fileSize = bytes.length;
		int encoding = static_cast<int>(options.forcedCodePage);
		bool hasBOM = false;
		bool firstBlock = true;
		bool converterDecided = false;
		// ENC-EX-5: block one ended inside a UTF-8 character and the rest of it is UTF-8, so the
		// document is UTF-8 even though Utf8_16 judges the cut tail as invalid.
		bool utf8CutTail = false;
		bool utf8CutTailAscii = false;
		EolType eol = EolType::unknown;

		if (!isKnownCodePage(encoding))
		{
			if (error)
				*error = engineError([NSString stringWithFormat:@"Code page %d is not supported.", encoding]);
			return nil;
		}
		// The default code page is only a default, but it must be a real one: -1 or 65001 would
		// convert the bytes through nothing and yield garbage or an empty document.
		if (!hasTableForCodePage(static_cast<int>(options.defaultCodePage)))
		{
			if (error)
				*error = engineError([NSString stringWithFormat:@"The default code page %ld is not supported.",
													  (long)options.defaultCodePage]);
			return nil;
		}

		Utf8_16_Read unicodeConvertor;
		std::string document;
		std::vector<char> block(kBlockSize + 8);
		size_t carry = 0;
		size_t offset = 0;

		while (offset < fileSize)
		{
			const size_t read = std::min(kBlockSize - carry, fileSize - offset);
			std::memcpy(block.data() + carry, fileBytesPointer + offset, read);
			offset += read;
			const size_t lenFile = read + carry;

			if (firstBlock)
			{
				// ENC-EX-5: a BOM-less UTF-8 file whose first block ends inside a character. Utf8_16
				// judges the cut sequence as invalid (Utf8_16.cpp:73-102) and the file would load as
				// the default code page; leave that tail out of the UTF-8 test and of uchardet's
				// input when it is the only invalid sequence and the file continues.
				size_t detectedLength = lenFile;
				const bool fileContinues = offset < fileSize;
				if (fileContinues &&
					Utf8_16_Read::determineEncodingFromBOM(reinterpret_cast<const unsigned char *>(block.data()), lenFile) == uni8Bit)
				{
					const size_t tail = truncatedUtf8TailLength(block.data(), lenFile);
					if (tail > 0 && isUtf8Bytes(block.data(), lenFile - tail))
					{
						utf8CutTail = true;
						utf8CutTailAscii = isAsciiBytes(block.data(), lenFile - tail);
						detectedLength = lenFile - tail;
					}
				}

				// A BOM erases the encoding: the document is interpreted as UTF (Buffer.cpp:2252-2264).
				if (Utf8_16_Read::determineEncodingFromBOM(reinterpret_cast<const unsigned char *>(block.data()), lenFile) != uni8Bit)
				{
					encoding = -1;
					hasBOM = true;
				}
				else if (encoding == -1 && options.detectsEncoding)
				{
					encoding = detectCodepage(block.data(), detectedLength);
				}

				if (!isKnownCodePage(encoding))
				{
					if (error)
						*error = engineError([NSString stringWithFormat:@"Code page %d is not supported.", encoding]);
					return nil;
				}
				firstBlock = false;
			}

			size_t notProcessed = 0;
			if (encoding != -1)
			{
				if (encoding == kUtf8CodePage)
				{
					// Pass through UTF-8; Notepad++ does not validate it, so a character split by a
					// block boundary is still whole in the document.
					document.append(block.data(), lenFile);
				}
				else
				{
					int convertedLength = 0;
					int carryOver = 0;
					WcharMbcsConvertor &converter = WcharMbcsConvertor::getInstance();
					const char *converted = converter.encode(
						static_cast<UINT>(encoding), kUtf8CodePage, block.data(),
						static_cast<int>(lenFile), &convertedLength, &carryOver);
					if (converted && convertedLength > 0)
						document.append(converted, static_cast<size_t>(convertedLength));
					notProcessed = static_cast<size_t>(carryOver);
				}

				if (eol == EolType::unknown)
					eol = eolFormatForm(block.data(), lenFile);
			}
			else
			{
				// Unicode modes, or a block the detector had no answer for: Utf8_16_Read decides.
				const size_t convertedLength = unicodeConvertor.convert(block.data(), lenFile);
				converterDecided = true;
				UniMode uniMode = unicodeConvertor.getEncoding();
				if (utf8CutTail && uniMode == uni8Bit)
				{
					// ENC-EX-5: the block's only invalid sequence is the one the boundary cut, so the
					// document is UTF-8 (or pure ASCII) and every block passes through unchanged.
					uniMode = utf8CutTailAscii ? uni7Bit : uniUTF8_NoBOM;
					encoding = kUtf8CodePage;
				}
				// hasBOM covers uniUTF8, uni16BE and uni16LE; the rest are the BOM-less Unicode
				// modes and pure ASCII. Everything else means uni8Bit (Buffer.cpp:2316-2340).
				const bool plainUnicode = hasBOM || uniMode != uni8Bit;

				if (uniMode == uni7Bit)
					encoding = kUtf8CodePage;  // Buffer.cpp:2321-2322: currentSystemCodepage() is 65001

				if (plainUnicode)
				{
					if (convertedLength > 0)
						document.append(unicodeConvertor.getNewBuf(), convertedLength);

					if (eol == EolType::unknown)
						eol = eolFormatForm(unicodeConvertor.getNewBuf(), unicodeConvertor.getNewSize());
				}
				else
				{
					// ENC-SYS-1: bytes that are neither BOM-marked nor UTF-8 are text in the default
					// code page (Buffer.cpp:2333-2339), never raw ANSI in the document.
					encoding = static_cast<int>(options.defaultCodePage);
					if (!isKnownCodePage(encoding))
					{
						if (error)
							*error = engineError([NSString stringWithFormat:@"The default code page %d is not supported.", encoding]);
						return nil;
					}

					int convertedLength = 0;
					int carryOver = 0;
					WcharMbcsConvertor &converter = WcharMbcsConvertor::getInstance();
					const char *converted = converter.encode(
						static_cast<UINT>(encoding), kUtf8CodePage, block.data(),
						static_cast<int>(lenFile), &convertedLength, &carryOver);
					if (converted && convertedLength > 0)
						document.append(converted, static_cast<size_t>(convertedLength));
					notProcessed = static_cast<size_t>(carryOver);

					if (eol == EolType::unknown)
						eol = eolFormatForm(block.data(), lenFile);
				}
			}

			if (notProcessed > 0 && notProcessed <= lenFile)
			{
				carry = notProcessed;
				std::memcpy(block.data(), block.data() + lenFile - carry, carry);
			}
			else
			{
				carry = 0;
			}
		}

		// ENC-EX-1: a file that ends inside a multibyte character leaves bytes no complete character
		// can consume. Convert them once, leniently, so they become the code page's replacement
		// character instead of disappearing.
		if (carry > 0)
		{
			if (encoding == -1 || encoding == kUtf8CodePage)
			{
				document.append(block.data(), carry);
			}
			else
			{
				int convertedLength = 0;
				WcharMbcsConvertor &converter = WcharMbcsConvertor::getInstance();
				const char *converted = converter.encode(
					static_cast<UINT>(encoding), kUtf8CodePage, block.data(),
					static_cast<int>(carry), &convertedLength, nullptr);
				if (converted && convertedLength > 0)
					document.append(converted, static_cast<size_t>(convertedLength));
			}
		}

		// loadFileData, Buffer.cpp:2203-2209: an empty file is UTF-8 in the UTF-8 system mode.
		if (fileSize == 0 && encoding < 1)
			encoding = kUtf8CodePage;

		// What decided the encoding, before Notepad++ resolves it for the buffer: Utf8_16's own
		// answer when it ran, else UTF-8 for a detected or forced 65001, else "these bytes were not
		// UTF-8" — which is what ENC-SYS-1 converts from the default code page.
		UniMode detectedMode = converterDecided ? unicodeConvertor.getEncoding() : uni8Bit;
		if (utf8CutTail)
			detectedMode = utf8CutTailAscii ? uni7Bit : uniUTF8_NoBOM;
		else if (!converterDecided && encoding == kUtf8CodePage)
			detectedMode = uniUTF8_NoBOM;
		int resolvedEncoding = encoding;
		UniMode resolvedMode = detectedMode;
		resolveLoadedEncoding(resolvedEncoding, resolvedMode);

		NSData *documentBytes = [NSData dataWithBytes:document.data() length:document.size()];
		return [[NPCLoadResult alloc] initWithDetectedUniMode:(NPCUniMode)detectedMode
													  uniMode:(NPCUniMode)resolvedMode
													 codePage:resolvedEncoding
													   hasBOM:hasBOM
														  eol:npcEol(eol)
												documentBytes:documentBytes];
	}
	@catch (...)
	{
		if (error)
			*error = engineError(@"The engine could not load the file's bytes.");
		return nil;
	}
}

+ (NSData *)fileBytesForDocument:(NSData *)documentBytes
						 uniMode:(NPCUniMode)uniMode
						codePage:(NSInteger)codePage
						   error:(NSError **)error
{
	EngineLock lock(g_engineMutex);
	// Upstream's writeFile fails for a mode it does not know (Utf8_16.cpp:379, 429-433); returning
	// empty data instead would replace the user's file with nothing.
	if (uniMode < NPCUniMode8Bit || uniMode > NPCUniModeUTF16LENoBOM)
	{
		if (error)
			*error = engineError([NSString stringWithFormat:@"Unknown encoding mode %ld.", (long)uniMode]);
		return nil;
	}

	@try
	{
		const char *document = static_cast<const char *>(documentBytes.bytes);
		const size_t length = documentBytes.length;

		// saveBuffer, Buffer.cpp:1572-1574: UTF-8 without BOM is written as ANSI so the converter
		// neither adds a BOM nor converts anything, and Scintilla's bytes are copied directly.
		UniMode mode = static_cast<UniMode>(uniMode);
		if (mode == uniUTF8_NoBOM)
			mode = uni8Bit;

		std::string prepared;
		if (codePage == -1)
		{
			prepared.assign(document, length);
		}
		else
		{
			if (!isKnownCodePage(static_cast<int>(codePage)))
			{
				if (error)
					*error = engineError([NSString stringWithFormat:@"Code page %ld is not supported.", (long)codePage]);
				return nil;
			}
			prepared = convertBytes(document, length, kUtf8CodePage, static_cast<int>(codePage));
		}

		return fileBytes(prepared, mode);
	}
	@catch (...)
	{
		if (error)
			*error = engineError(@"The engine could not encode the document.");
		return nil;
	}
}

+ (NSIndexSet *)assignedBytesForCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(static_cast<uint32_t>(codePage));
	NSMutableIndexSet *assigned = [NSMutableIndexSet indexSet];
	if (!table)
		return assigned;
	for (NSUInteger byte = 0; byte < 256; ++byte)
	{
		if ((table->mbAssigned[byte / 8] & (1u << (byte % 8))) != 0)
			[assigned addIndex:byte];
	}
	return assigned;
}

+ (NSIndexSet *)leadBytesForCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(static_cast<uint32_t>(codePage));
	NSMutableIndexSet *leads = [NSMutableIndexSet indexSet];
	if (!table)
		return leads;
	for (NSUInteger byte = 0; byte < 256; ++byte)
	{
		if (table->leadBytes[byte] != 0)
			[leads addIndex:byte];
	}
	return leads;
}

+ (NSData *)assignedPairsForCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(static_cast<uint32_t>(codePage));
	std::vector<uint8_t> bits(8192, 0);
	if (table && table->dbcs)
	{
		for (size_t index = 0; index < 65536; ++index)
		{
			if (table->dbcs[index] != 0)
				bits[index / 8] |= static_cast<uint8_t>(1u << (index % 8));
		}
	}
	return [NSData dataWithBytes:bits.data() length:bits.size()];
}

+ (NSInteger)bytesForUnit:(uint16_t)unit inCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(static_cast<uint32_t>(codePage));
	if (!table)
		return -1;
	size_t low = 0;
	size_t high = table->wcCount;
	while (low < high)
	{
		const size_t middle = low + (high - low) / 2;
		if (table->wc[middle].unit == unit)
			return static_cast<NSInteger>(table->wc[middle].value);
		if (table->wc[middle].unit < unit)
			low = middle + 1;
		else
			high = middle;
	}
	return -1;
}

+ (BOOL)isDBCSLeadByte:(uint8_t)byte inCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	const tessera::codepages::CodePageTable *table =
		tessera::codepages::find(static_cast<uint32_t>(codePage));
	return table && table->leadBytes[byte] != 0 ? YES : NO;
}

+ (NSData *)documentBytesFromBytes:(NSData *)bytes codePage:(NSInteger)codePage error:(NSError **)error
{
	EngineLock lock(g_engineMutex);
	if (codePage == -1 || codePage == kUtf8CodePage)
		return [NSData dataWithBytes:bytes.bytes length:bytes.length];

	if (!isKnownCodePage(static_cast<int>(codePage)))
	{
		if (error)
			*error = engineError([NSString stringWithFormat:@"Code page %ld is not supported.", (long)codePage]);
		return nil;
	}

	@try
	{
		const std::string converted = convertBytes(
			static_cast<const char *>(bytes.bytes), bytes.length, static_cast<int>(codePage), kUtf8CodePage);
		return [NSData dataWithBytes:converted.data() length:converted.size()];
	}
	@catch (...)
	{
		if (error)
			*error = engineError(@"The engine could not decode the document.");
		return nil;
	}
}

+ (NSData *)documentBytesFromChunk:(NSData *)bytes
					  fromCodePage:(NSInteger)fromCodePage
						toCodePage:(NSInteger)toCodePage
				bytesNotProcessed:(NSInteger *)bytesNotProcessed
							 error:(NSError **)error
{
	EngineLock lock(g_engineMutex);
	if (!isKnownCodePage(static_cast<int>(fromCodePage)) ||
		!isKnownCodePage(static_cast<int>(toCodePage)))
	{
		if (error)
			*error = engineError(@"Unknown code page.");
		return nil;
	}

	@try
	{
		int convertedLength = 0;
		int carry = 0;
		WcharMbcsConvertor &converter = WcharMbcsConvertor::getInstance();
		const char *converted = converter.encode(
			static_cast<UINT>(fromCodePage), static_cast<UINT>(toCodePage),
			static_cast<const char *>(bytes.bytes), static_cast<int>(bytes.length), &convertedLength,
			&carry);
		if (bytesNotProcessed)
			*bytesNotProcessed = carry;
		if (!converted || convertedLength <= 0)
			return [NSData data];
		return [NSData dataWithBytes:converted length:static_cast<NSUInteger>(convertedLength)];
	}
	@catch (...)
	{
		if (error)
			*error = engineError(@"The engine could not convert the chunk.");
		return nil;
	}
}

+ (NSData *)bytesFromDocumentBytes:(NSData *)documentBytes codePage:(NSInteger)codePage error:(NSError **)error
{
	EngineLock lock(g_engineMutex);
	if (codePage == -1 || codePage == kUtf8CodePage)
		return [NSData dataWithBytes:documentBytes.bytes length:documentBytes.length];

	if (!isKnownCodePage(static_cast<int>(codePage)))
	{
		if (error)
			*error = engineError([NSString stringWithFormat:@"Code page %ld is not supported.", (long)codePage]);
		return nil;
	}

	@try
	{
		const std::string converted = convertBytes(
			static_cast<const char *>(documentBytes.bytes), documentBytes.length, kUtf8CodePage,
			static_cast<int>(codePage));
		return [NSData dataWithBytes:converted.data() length:converted.size()];
	}
	@catch (...)
	{
		if (error)
			*error = engineError(@"The engine could not encode the document.");
		return nil;
	}
}

+ (NSInteger)codePageForCharsetName:(NSString *)charsetName
{
	EngineLock lock(g_engineMutex);
	@try
	{
		return EncodingMapper::getInstance().getEncodingFromString(charsetName.UTF8String);
	}
	@catch (...)
	{
		return -1;
	}
}

+ (NSInteger)codePageForMenuIndex:(NSInteger)index
{
	EngineLock lock(g_engineMutex);
	@try
	{
		return EncodingMapper::getInstance().getEncodingFromIndex(static_cast<int>(index));
	}
	@catch (...)
	{
		return -1;
	}
}

+ (NSInteger)menuIndexForCodePage:(NSInteger)codePage
{
	EngineLock lock(g_engineMutex);
	@try
	{
		return EncodingMapper::getInstance().getIndexFromEncoding(static_cast<int>(codePage));
	}
	@catch (...)
	{
		return -1;
	}
}

+ (NSString *)detectedCharsetNameForBytes:(NSData *)bytes
{
	EngineLock lock(g_engineMutex);
	@try
	{
		uchardet_t detector = uchardet_new();
		uchardet_handle_data(detector, static_cast<const char *>(bytes.bytes), static_cast<int>(bytes.length));
		uchardet_data_end(detector);
		const char *charset = uchardet_get_charset(detector);
		NSString *name = charset ? [NSString stringWithUTF8String:charset] : @"";
		if (!name)
			name = @"";
		uchardet_delete(detector);
		return name;
	}
	@catch (...)
	{
		return @"";
	}
}

@end
