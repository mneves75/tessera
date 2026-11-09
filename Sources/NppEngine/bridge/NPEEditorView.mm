// Objective-C++ side of the façade declared in include/NppEngine.h.

#import "../include/NppEngine.h"

#import <string>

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
	if (self) {
		_scintillaView = [[ScintillaView alloc] initWithFrame:self.bounds];
		_scintillaView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
		_scintillaView.delegate = self;
		[self addSubview:_scintillaView];
	}
	return self;
}

- (instancetype)initWithCoder:(NSCoder *)coder {
	self = [super initWithCoder:coder];
	if (self) {
		_scintillaView = [[ScintillaView alloc] initWithFrame:self.bounds];
		_scintillaView.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
		_scintillaView.delegate = self;
		[self addSubview:_scintillaView];
	}
	return self;
}

- (void)dealloc {
	_scintillaView.delegate = nil;
}

#pragma mark - Scintilla passthrough

- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam {
	try {
		return (NSInteger)[_scintillaView message:message wParam:(uptr_t)wParam lParam:(sptr_t)lParam];
	} catch (const std::exception &) {
		// A C++ exception must never unwind through Swift frames.
		return 0;
	} catch (...) {
		return 0;
	}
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
						 userInfo:@{NSLocalizedDescriptionKey: @"Lexer name is not convertible to UTF-8."}];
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
								 [NSString stringWithFormat:@"Lexilla failed to create the lexer: %s",
									    exception.what()]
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
								 [NSString stringWithFormat:@"Lexilla has no lexer named \"%@\".", name]
						 }];
		}
		return NO;
	}
	// Scintilla takes ownership of the instance and deletes the previous one.
	[self message:SCI_SETILEXER wParam:0 lParam:(NSInteger)(intptr_t)lexer];
	return YES;
}

+ (NSArray<NSString *> *)lexerNames {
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
}

#pragma mark - Boost.Regex

- (NSString *)boostRegexErrorMessage {
	// ScintillaWin answers Message::GetBoostRegexErrmsg from this global; ScintillaCocoa has no such
	// case, so the Cocoa façade reads the same value directly.
	if (g_exceptionMessage.empty()) {
		return @"";
	}
	return [NSString stringWithUTF8String:g_exceptionMessage.c_str()] ?: @"";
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
