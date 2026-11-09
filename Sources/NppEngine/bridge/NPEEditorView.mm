// Objective-C++ side of the façade declared in include/NppEngine.h.

#import "../include/NppEngine.h"

#include <algorithm>
#include <cstring>
#include <exception>
#include <string>

#import "Scintilla.h"
#import "ScintillaView.h"
#import "ILexer.h"
#import "Lexilla.h"
#import "BoostRegexSearch.h"

extern "C" {
Scintilla::ILexer5 *CreateLexer(const char *name);
int GetLexerCount(void);
void GetLexerName(unsigned int index, char *name, int buflength);
}

enum {
	NPEEngineErrorUnknownLexer = 1,
	NPEEngineErrorEngineFailure = 2,
};

static NSString *const NPEEngineErrorDomain = @"com.mneves.tessera.NppEngine";

/// SCI_GETBOOSTREGEXERRMSG, with the semantics of scintilla/win32/ScintillaWin.cxx:2264-2275:
/// lParam 0 reports the required size (length + 1), otherwise the message is copied into the
/// caller's buffer and the copied length is returned.
static NSInteger NPECopyBoostRegexErrorMessage(NSUInteger wParam, NSInteger lParam) {
	const std::string &message = g_exceptionMessage;
	if (lParam == 0) {
		return (NSInteger)message.length() + 1;
	}
	if (wParam == 0) {
		return 0;
	}
	char *target = (char *)(intptr_t)lParam;
	const std::string::size_type copied = std::min<std::string::size_type>(wParam - 1, message.length());
	std::memcpy(target, message.c_str(), copied);
	target[copied] = '\0';
	return (NSInteger)copied;
}

@implementation NPENotification

- (instancetype)initWithNotification:(const SCNotification *)notification {
	self = [super init];
	if (self) {
		_code = (NSInteger)notification->nmhdr.code;
		_position = (NSInteger)notification->position;
		_modificationType = (NSInteger)notification->modificationType;
		_length = (NSInteger)notification->length;
		_linesAdded = (NSInteger)notification->linesAdded;
		_line = (NSInteger)notification->line;
		_ch = (NSInteger)notification->ch;
		_modifiers = (NSInteger)notification->modifiers;
		_updated = (NSInteger)notification->updated;
	}
	return self;
}

@end

@interface NPEEditorView () <ScintillaNotificationProtocol>
@end

@implementation NPEEditorView {
	ScintillaView *_scintillaView;
}

- (instancetype)initWithFrame:(NSRect)frameRect {
	self = [super initWithFrame:frameRect];
	if (self == nil) {
		return nil;
	}
	if (![self installScintillaView]) {
		return nil;
	}
	return self;
}

- (instancetype)initWithCoder:(NSCoder *)coder {
	self = [super initWithCoder:coder];
	if (self == nil) {
		return nil;
	}
	if (![self installScintillaView]) {
		return nil;
	}
	return self;
}

/// Builds the Scintilla control. Scintilla's Cocoa setup allocates and asks AppKit for fonts and
/// cursors, so this can fail; `catch (...)` also stops an AppKit exception (raising without an
/// NSApplication, for instance) from unwinding into Swift.
- (BOOL)installScintillaView {
	try {
		_scintillaView = [[ScintillaView alloc] initWithFrame:self.bounds];
		_scintillaView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
		_scintillaView.delegate = self;
		[self addSubview:_scintillaView];
		return _scintillaView != nil;
	} catch (const std::exception &exception) {
		NSLog(@"NppEngine: the Scintilla view could not be created: %s", exception.what());
		_scintillaView = nil;
		return NO;
	} catch (...) {
		NSLog(@"NppEngine: the Scintilla view could not be created");
		_scintillaView = nil;
		return NO;
	}
}

- (void)dealloc {
	_scintillaView.delegate = nil;
}

#pragma mark - Scintilla passthrough

- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam {
	if (message == SCI_GETBOOSTREGEXERRMSG) {
		return NPECopyBoostRegexErrorMessage(wParam, lParam);
	}
	// No try/catch here on purpose: ScintillaCocoa::WndProc already wraps every message
	// (scintilla/cocoa/ScintillaCocoa.mm:968-975) and turns a C++ exception into a Scintilla status
	// instead, so nothing can unwind through Swift. Callers that must trust a result read
	// SCI_GETSTATUS after the message.
	return (NSInteger)[_scintillaView message:message wParam:(uptr_t)wParam lParam:(sptr_t)lParam];
}

#pragma mark - Document

- (NSData *)documentBytes {
	const NSInteger length = [self message:SCI_GETLENGTH wParam:0 lParam:0];
	if (length <= 0) {
		return [NSData data];
	}
	// The document's own buffer, so bytes past an embedded NUL survive the round trip.
	const void *characters =
		(const void *)[self message:SCI_GETCHARACTERPOINTER wParam:0 lParam:0];
	if (characters == nullptr) {
		return [NSData data];
	}
	return [NSData dataWithBytes:characters length:(NSUInteger)length];
}

- (void)setDocumentBytes:(NSData *)bytes {
	[self message:SCI_CLEARALL wParam:0 lParam:0];
	// SCI_APPENDTEXT takes a counted string, unlike SCI_SETTEXT's NUL-terminated one.
	if (bytes.length > 0) {
		[self message:SCI_APPENDTEXT
			 wParam:bytes.length
			 lParam:(NSInteger)(const void *)bytes.bytes];
	}
}

#pragma mark - Lexers

- (BOOL)setLexerNamed:(NSString *)name error:(NSError **)error {
	const char *utf8Name = name.UTF8String;
	if (utf8Name == nullptr) {
		if (error) {
			*error = [NSError errorWithDomain:NPEEngineErrorDomain
						     code:NPEEngineErrorUnknownLexer
						 userInfo:@{
							 NSLocalizedDescriptionKey:
								 @"Lexer name is not convertible to UTF-8."
						 }];
		}
		return NO;
	}
	Scintilla::ILexer5 *lexer = nullptr;
	try {
		lexer = CreateLexer(utf8Name);
	} catch (const std::exception &exception) {
		if (error) {
			*error = [NSError errorWithDomain:NPEEngineErrorDomain
						     code:NPEEngineErrorEngineFailure
						 userInfo:@{
							 NSLocalizedDescriptionKey:
								 [NSString stringWithFormat:
									       @"Lexilla failed to create the lexer: %s",
									       exception.what()]
						 }];
		}
		return NO;
	} catch (...) {
		if (error) {
			*error = [NSError errorWithDomain:NPEEngineErrorDomain
						     code:NPEEngineErrorEngineFailure
						 userInfo:@{
							 NSLocalizedDescriptionKey:
								 @"Lexilla failed to create the lexer."
						 }];
		}
		return NO;
	}
	if (lexer == nullptr) {
		if (error) {
			*error = [NSError errorWithDomain:NPEEngineErrorDomain
						     code:NPEEngineErrorUnknownLexer
						 userInfo:@{
							 NSLocalizedDescriptionKey:
								 [NSString stringWithFormat:
									       @"Lexilla has no lexer named \"%@\".", name]
						 }];
		}
		return NO;
	}
	// Scintilla takes ownership of the instance and deletes the previous one.
	[self message:SCI_SETILEXER wParam:0 lParam:(NSInteger)(intptr_t)lexer];
	return YES;
}

+ (NSArray<NSString *> *)lexerNames {
	try {
		const int count = GetLexerCount();
		NSMutableArray<NSString *> *names = [NSMutableArray arrayWithCapacity:(NSUInteger)count];
		for (int index = 0; index < count; index++) {
			char buffer[256] = {0};
			GetLexerName((unsigned int)index, buffer, (int)sizeof buffer);
			NSString *name = [NSString stringWithUTF8String:buffer];
			if (name) {
				[names addObject:name];
			}
		}
		return names;
	} catch (const std::exception &exception) {
		NSLog(@"NppEngine: the lexer catalogue is unavailable: %s", exception.what());
	} catch (...) {
		NSLog(@"NppEngine: the lexer catalogue is unavailable");
	}
	return @[];
}

#pragma mark - Boost.Regex

- (NSString *)boostRegexErrorMessage {
	const NSInteger length = [self message:SCI_GETBOOSTREGEXERRMSG wParam:0 lParam:0];
	if (length <= 1) {
		return @"";
	}
	NSMutableData *buffer = [NSMutableData dataWithLength:(NSUInteger)length];
	const NSInteger copied = [self message:SCI_GETBOOSTREGEXERRMSG
				       wParam:(NSUInteger)length
				       lParam:(NSInteger)buffer.mutableBytes];
	if (copied <= 0) {
		return @"";
	}
	NSString *message = [[NSString alloc] initWithBytes:buffer.bytes
						    length:(NSUInteger)copied
						  encoding:NSUTF8StringEncoding];
	return message ?: @"";
}

#pragma mark - ScintillaNotificationProtocol

- (void)notification:(SCNotification *)notification {
	if (self.delegate == nil) {
		return;
	}
	NPENotification *flattened = [[NPENotification alloc] initWithNotification:notification];
	[self.delegate editorView:self didReceive:flattened];
}

@end
