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

#if DEBUG
/// Set by NPETestRefuseNextDocumentLoad, and by nothing in the app: it lets a test reach the load
/// failure path, which no file on disk can provoke on demand.
static BOOL NPETestRefusesNextDocumentLoad = NO;

extern "C" void NPETestRefuseNextDocumentLoad(void) {
	NPETestRefusesNextDocumentLoad = YES;
}
#endif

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

/// The Scintilla messages that hand out or take an engine pointer.
///
/// `Scintilla.iface` declares them with its `pointer` type: the backend object, a function pointer
/// that bypasses this façade, the document and its references, the document's own text buffer and a
/// range inside it, a loader, and the lexer's private call and its instance. None of them may cross
/// into Swift (AGENTS.md, ADR 0004): a document is created, shown and released through the typed
/// entry points below, which keep the pointer in this file, and a lexer is installed by name.
/// `theRefusedMessagesCoverEveryPointerDeclarationInThePinnedInterface` checks this list against the
/// pinned interface, so a forgotten message cannot reopen the hole.
static const uint32_t NPEUnsafePointerMessages[] = {
	SCI_GETDIRECTFUNCTION,
	SCI_GETDIRECTSTATUSFUNCTION,
	SCI_GETDIRECTPOINTER,
	SCI_GETDOCPOINTER,
	SCI_SETDOCPOINTER,
	SCI_ADDREFDOCUMENT,
	SCI_RELEASEDOCUMENT,
	SCI_CREATEDOCUMENT,
	SCI_CREATELOADER,
	SCI_GETCHARACTERPOINTER,
	SCI_GETRANGEPOINTER,
	SCI_PRIVATELEXERCALL,
	SCI_SETILEXER,
};

/// True when `message` is one of the pointer messages the façade refuses.
static BOOL NPEIsUnsafePointerMessage(uint32_t message) {
	for (const uint32_t refused : NPEUnsafePointerMessages) {
		if (refused == message) {
			return YES;
		}
	}
	return NO;
}

@interface NPEDocument ()

/// The Scintilla document pointer, kept here so it never crosses the header. Held as an integer
/// because Swift must never see a C++ pointer, and `sptr_t` is an integer in Scintilla anyway.
@property (nonatomic) NSInteger pointer;

/// Set once the store's reference has been dropped: releasing twice would corrupt the count, and a
/// released document is refused by every entry point that takes one.
@property (nonatomic, readwrite) BOOL isReleased;

- (instancetype)initWithPointer:(NSInteger)pointer;

@end

@implementation NPEDocument

- (instancetype)initWithPointer:(NSInteger)pointer {
	self = [super init];
	if (self) {
		_pointer = pointer;
		_isReleased = NO;
	}
	return self;
}

@end

@implementation NPEViewState

- (instancetype)init {
	self = [super init];
	if (self) {
		_selectionMode = SC_SEL_STREAM;
		_foldedHeaderLines = @[];
	}
	return self;
}

@end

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
		// SCN_URIDROPPED carries the dropped path in `text` and sets no length
		// (scintilla/cocoa/ScintillaCocoa.mm:2148-2154).
		if (notification->nmhdr.code == SCN_URIDROPPED && notification->text != nullptr) {
			_text = [NSString stringWithUTF8String:notification->text] ?: @"";
		} else {
			_text = @"";
		}
	}
	return self;
}

@end

@interface NPEEditorView () <ScintillaNotificationProtocol>

/// A position inside the document: per-view state is restored into buffers that may have shrunk
/// since it was stored (a reload from disk), and Scintilla refuses a position past the end.
- (NSInteger)clampedPosition:(NSInteger)position length:(NSInteger)length;

/// The unfiltered passthrough the document entry points use, so no document pointer message is
/// reachable from Swift.
- (NSInteger)rawMessage:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam;

/// Makes this view's content view the window's first responder (SCI_GRABFOCUS).
- (void)grabFocus;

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

#pragma mark - Keyboard focus

/// SCI_GRABFOCUS: the content view takes the window's first responder. `makeFirstResponder:` refuses
/// a view that is not in the window's hierarchy, so a pane whose view is not on screen yet is handled
/// by `viewDidMoveToWindow` instead.
- (void)grabFocus {
	[self rawMessage:SCI_GRABFOCUS wParam:0 lParam:0];
}

- (void)setWantsKeyboardFocus:(BOOL)wantsKeyboardFocus {
	if (_wantsKeyboardFocus == wantsKeyboardFocus) {
		return;
	}
	_wantsKeyboardFocus = wantsKeyboardFocus;
	if (wantsKeyboardFocus && self.window != nil) {
		[self grabFocus];
	}
}

/// A revealed pane — the other view after a clone or a move, or an editor shown again after a view
/// was hidden — joins the window after the model already made it the active view, so the claim is
/// honoured here, when AppKit finally puts it on screen.
- (void)viewDidMoveToWindow {
	[super viewDidMoveToWindow];
	if (self.window != nil && _wantsKeyboardFocus) {
		[self grabFocus];
	}
}

#pragma mark - Scintilla passthrough

- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam {
	// No Scintilla pointer crosses into Swift (AGENTS.md): a document is created, shown and released
	// through the typed entry points below, which keep the pointer inside this file.
	if (NPEIsUnsafePointerMessage(message)) {
		NSLog(@"NppEngine: message %u hands out an engine pointer and is not available through the façade",
			message);
		return 0;
	}
	return [self rawMessage:message wParam:wParam lParam:lParam];
}

/// The unfiltered passthrough the document entry points use. Nothing outside this file may call it.
- (NSInteger)rawMessage:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam {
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
	const NSInteger length = [self rawMessage:SCI_GETLENGTH wParam:0 lParam:0];
	if (length <= 0) {
		return [NSData data];
	}
	// The document's own buffer, so bytes past an embedded NUL survive the round trip.
	const void *characters =
		(const void *)[self rawMessage:SCI_GETCHARACTERPOINTER wParam:0 lParam:0];
	if (characters == nullptr) {
		return [NSData data];
	}
	return [NSData dataWithBytes:characters length:(NSUInteger)length];
}

- (BOOL)setDocumentBytes:(NSData *)bytes error:(NSError **)error {
	[self rawMessage:SCI_SETSTATUS wParam:SC_STATUS_OK lParam:0];
	[self rawMessage:SCI_CLEARALL wParam:0 lParam:0];
#if DEBUG
	if (NPETestRefusesNextDocumentLoad) {
		// Test-only: the failure an append can hit, reported the way the engine reports it — through
		// its own status — and without appending the bytes, which leaves the document cleared. Nothing
		// in the app sets this flag.
		NPETestRefusesNextDocumentLoad = NO;
		[self rawMessage:SCI_SETSTATUS wParam:SC_STATUS_FAILURE lParam:0];
	} else
#endif
	if (bytes.length > 0) {
		// SCI_APPENDTEXT takes a counted string, unlike SCI_SETTEXT's NUL-terminated one.
		[self rawMessage:SCI_APPENDTEXT
			 wParam:bytes.length
			 lParam:(NSInteger)(const void *)bytes.bytes];
	}
	// A zero result can be a failure: ScintillaCocoa::WndProc turns an exception into a status and
	// returns 0 (scintilla/cocoa/ScintillaCocoa.mm:968-975), so the status is read back through the
	// engine, not assumed from the call.
	const NSInteger status = [self rawMessage:SCI_GETSTATUS wParam:0 lParam:0];
	if (status == SC_STATUS_OK) {
		return YES;
	}
	NSLog(@"NppEngine: the document could not take %lu bytes (status %ld)",
		(unsigned long)bytes.length, (long)status);
	if (error) {
		*error = [NSError errorWithDomain:NPEEngineErrorDomain
					     code:NPEEngineErrorEngineFailure
					 userInfo:@{
						 NSLocalizedDescriptionKey:
							 [NSString stringWithFormat:
								       @"The engine could not load the document (status %ld).",
								       (long)status]
					 }];
	}
	return NO;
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
	[self rawMessage:SCI_SETILEXER wParam:0 lParam:(NSInteger)(intptr_t)lexer];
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
	const NSInteger length = [self rawMessage:SCI_GETBOOSTREGEXERRMSG wParam:0 lParam:0];
	if (length <= 1) {
		return @"";
	}
	NSMutableData *buffer = [NSMutableData dataWithLength:(NSUInteger)length];
	const NSInteger copied = [self rawMessage:SCI_GETBOOSTREGEXERRMSG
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

#pragma mark - Documents

- (NPEDocument *)createDocumentForLargeFile:(BOOL)isLargeFile error:(NSError **)error {
	// Buffer.cpp:1000-1004: every document is created with 64-bit positions, and a file past the
	// large-file threshold is created without a style array as well, which halves its memory.
	// Buffer.cpp:1804 does the same for an untitled document.
	const NSInteger options = isLargeFile
		? (SC_DOCUMENTOPTION_STYLES_NONE | SC_DOCUMENTOPTION_TEXT_LARGE)
		: SC_DOCUMENTOPTION_TEXT_LARGE;
	const NSInteger pointer = [self rawMessage:SCI_CREATEDOCUMENT wParam:0 lParam:options];
	if (pointer == 0) {
		NSLog(@"NppEngine: the engine could not create a document");
		if (error) {
			*error = [NSError errorWithDomain:NPEEngineErrorDomain
						     code:NPEEngineErrorEngineFailure
						 userInfo:@{
							 NSLocalizedDescriptionKey:
								 @"The engine could not create a document."
						 }];
		}
		return nil;
	}
	return [[NPEDocument alloc] initWithPointer:pointer];
}

- (BOOL)showDocument:(NPEDocument *)document {
	// A released document has no Scintilla reference left: setting it would hand the engine a
	// dangling pointer, which is what a buffer closed while a question about it was pending does.
	if (document.isReleased) {
		NSLog(@"NppEngine: refusing to show a released document");
		return NO;
	}
	// Editor.cxx:5556-5567: a nil document gets a fresh empty one, and the view releases what it
	// held, so the caller's reference is untouched either way.
	[self rawMessage:SCI_SETDOCPOINTER wParam:0 lParam:document ? document.pointer : 0];
	return YES;
}

- (void)readViewState:(NPEViewState *)state {
	state.caretPosition = [self rawMessage:SCI_GETCURRENTPOS wParam:0 lParam:0];
	state.anchorPosition = [self rawMessage:SCI_GETANCHOR wParam:0 lParam:0];
	state.selectionMode = [self rawMessage:SCI_GETSELECTIONMODE wParam:0 lParam:0];
	// `saveCurrentPos` stores the document line the top display line belongs to
	// (ScintillaEditView.cpp:2209-2218), and the restore converts it back through
	// SCI_VISIBLEFROMDOCLINE, so a fold above the first visible line keeps its place.
	const NSInteger displayedLine = [self rawMessage:SCI_GETFIRSTVISIBLELINE wParam:0 lParam:0];
	state.firstVisibleLine =
		[self rawMessage:SCI_DOCLINEFROMVISIBLE wParam:(NSUInteger)MAX(displayedLine, 0) lParam:0];
	state.xOffset = [self rawMessage:SCI_GETXOFFSET wParam:0 lParam:0];

	// `ScintillaEditView::getCurrentFoldStates` (ScintillaEditView.cpp:2410-2427) walks the
	// contracted folds instead of testing every line.
	NSMutableArray<NSNumber *> *folded = [NSMutableArray array];
	NSInteger line = 0;
	for (;;) {
		const NSInteger found = [self rawMessage:SCI_CONTRACTEDFOLDNEXT wParam:(NSUInteger)line lParam:0];
		if (found < 0) {
			break;
		}
		[folded addObject:@(found)];
		line = found + 1;
	}
	state.foldedHeaderLines = folded;
}

- (void)applyViewState:(NPEViewState *)state {
	const NSInteger length = [self rawMessage:SCI_GETLENGTH wParam:0 lParam:0];
	const NSInteger caret = [self clampedPosition:state.caretPosition length:length];
	const NSInteger anchor = [self clampedPosition:state.anchorPosition length:length];

	// `syncFoldStateWith` first (ScintillaEditView.cpp:2428-2449): collapse the folds this view had.
	// A fold level only exists after the text has been styled, which the caller does before this.
	for (NSNumber *header in state.foldedHeaderLines) {
		const NSInteger line = header.integerValue;
		if (line < 0 || line >= [self rawMessage:SCI_GETLINECOUNT wParam:0 lParam:0]) {
			continue;
		}
		const NSInteger level = [self rawMessage:SCI_GETFOLDLEVEL wParam:(NSUInteger)line lParam:0];
		if ((level & SC_FOLDLEVELHEADERFLAG) == 0) {
			continue;
		}
		if ([self rawMessage:SCI_GETFOLDEXPANDED wParam:(NSUInteger)line lParam:0] != 0) {
			[self rawMessage:SCI_TOGGLEFOLD wParam:(NSUInteger)line lParam:0];
		}
	}

	// `restoreCurrentPosPreStep` (ScintillaEditView.cpp:2234-2264). SCI_SETSELECTIONMODE turns
	// move-extends-selection on (`Editor::SetSelectionMode`, Editor.cxx:6231-6238), which would make
	// an arrow key extend the selection and the next typed character replace it; SCI_CANCEL turns it
	// off again, in upstream's order (ScintillaEditView.cpp:2239-2242).
	[self rawMessage:SCI_SETSELECTIONMODE wParam:(NSUInteger)state.selectionMode lParam:0];
	[self rawMessage:SCI_SETANCHOR wParam:(NSUInteger)anchor lParam:0];
	[self rawMessage:SCI_SETCURRENTPOS wParam:(NSUInteger)caret lParam:0];
	[self rawMessage:SCI_CANCEL wParam:0 lParam:0];
	[self rawMessage:SCI_SETXOFFSET wParam:(NSUInteger)MAX(state.xOffset, 0) lParam:0];
	[self rawMessage:SCI_CHOOSECARETX wParam:0 lParam:0];
	// The stored line is a document line (saveCurrentPos); the view wants the display line it is on.
	const NSInteger docLine = MAX(state.firstVisibleLine, 0);
	const NSInteger visibleLine = [self rawMessage:SCI_VISIBLEFROMDOCLINE wParam:(NSUInteger)docLine lParam:0];
	[self rawMessage:SCI_SETFIRSTVISIBLELINE wParam:(NSUInteger)MAX(visibleLine, 0) lParam:0];
}

- (NSInteger)clampedPosition:(NSInteger)position length:(NSInteger)length {
	return MIN(MAX(position, 0), MAX(length, 0));
}

- (void)releaseDocument:(NPEDocument *)document {
	if (document.isReleased) {
		return;
	}
	document.isReleased = YES;
	[self rawMessage:SCI_RELEASEDOCUMENT wParam:0 lParam:document.pointer];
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
