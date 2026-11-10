// Tessera's Objective-C façade over Notepad++ v8.9.9's editing engine.
//
// This is the only NppEngine header Swift imports, and it is pure Objective-C on purpose: upstream
// Scintilla.h adds a C++ block (std::vector and std::pair structs) and ScintillaView.h imports it,
// so neither can be imported by Swift. No STL type, Scintilla pointer or C++ exception crosses the
// boundary; C++ exceptions are caught in NPEEditorView.mm and surface as NO / NSError.

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>

// SwiftPM uses include/NppEngine.h as the module's umbrella header, so the test-only C entry points
// have to be reachable from here; they stay in their own header and no app code calls them.
#import "NppEngineTesting.h"

NS_ASSUME_NONNULL_BEGIN

/// One Scintilla notification, flattened to plain Objective-C values.
/// `code` is a SCN_* notification number; the remaining fields mirror SCNotification.
@interface NPENotification : NSObject

@property (nonatomic, readonly) NSInteger code;
@property (nonatomic, readonly) NSInteger position;
@property (nonatomic, readonly) NSInteger modificationType;
@property (nonatomic, readonly) NSInteger length;
@property (nonatomic, readonly) NSInteger linesAdded;
@property (nonatomic, readonly) NSInteger line;
@property (nonatomic, readonly) NSInteger ch;
@property (nonatomic, readonly) NSInteger modifiers;
@property (nonatomic, readonly) NSInteger updated;

@end

@class NPEEditorView;

/// One Scintilla document, owned by Tessera's buffer store (ADR 0004).
///
/// The document pointer stays inside the bridge: NPEEditorView creates it (SCI_CREATEDOCUMENT),
/// shows it in a view (SCI_SETDOCPOINTER) and drops the store's reference (SCI_RELEASEDOCUMENT). A
/// document outlives the view that created it and is shared by every view showing it, which is how a
/// clone shares text and undo (VIEW-MOVE-1).
@interface NPEDocument : NSObject
@end

/// A view's caret, selection and scroll position and its folded header lines.
///
/// Notepad++ keeps these per view, not per buffer (`Buffer::Position` and
/// `Buffer::_lineStateVector`, Buffer.cpp:748-772), and re-applies them after every
/// SCI_SETDOCPOINTER (`ScintillaEditView::activateBuffer`, ScintillaEditView.cpp:2342-2408).
@interface NPEViewState : NSObject

/// Byte offsets into the document, as every Scintilla position is (ADR 0006).
@property (nonatomic) NSInteger caretPosition;
@property (nonatomic) NSInteger anchorPosition;
/// One of the SC_SEL_* selection modes.
@property (nonatomic) NSInteger selectionMode;
/// Line numbers, not byte offsets: the first visible line, and the horizontal scroll offset.
@property (nonatomic) NSInteger firstVisibleLine;
@property (nonatomic) NSInteger xOffset;
/// The header lines of the folds this view keeps collapsed (SCI_CONTRACTEDFOLDNEXT).
@property (nonatomic, copy) NSArray<NSNumber *> *foldedHeaderLines;

@end

/// Receives the editor's notifications on the main thread.
NS_SWIFT_UI_ACTOR
@protocol NPEEditorViewDelegate <NSObject>

- (void)editorView:(NPEEditorView *)editorView didReceive:(NPENotification *)notification;

@end

/// A view hosting Notepad++'s Scintilla Cocoa control.
///
/// The document lives in Scintilla: text, styling and undo are the engine's, never the view's.
/// Both initialisers return nil when the engine cannot be built (Scintilla's Cocoa setup allocates
/// and asks AppKit for fonts and cursors), after logging the reason.
@interface NPEEditorView : NSView

// NSView declares these initialisers nonnull, but building the engine can fail; the narrowed
// contract is deliberate, so the annotation conflict the override would report is silenced here
// rather than left as noise in every consumer.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wnullability"
/// Returns nil when the engine cannot be built; the reason is logged.
- (nullable instancetype)initWithFrame:(NSRect)frameRect;
/// Returns nil when the engine cannot be built; the reason is logged.
- (nullable instancetype)initWithCoder:(NSCoder *)coder;
#pragma clang diagnostic pop

@property (nonatomic, weak, nullable) id<NPEEditorViewDelegate> delegate;

/// Raw Scintilla message passthrough (`wParam`/`lParam` follow Scintilla's own conventions).
/// Returns the message result; message numbers are the SCI_* values.
/// SCI_GETBOOSTREGEXERRMSG (5000) is answered here with the Windows semantics, because only
/// Scintilla's Windows backend implements it.
- (NSInteger)message:(uint32_t)message wParam:(NSUInteger)wParam lParam:(NSInteger)lParam;

/// The whole document as its stored bytes (the Cocoa layer always runs in UTF-8).
@property (nonatomic, copy) NSData *documentBytes;

/// Installs the Lexilla lexer with this name. Returns NO when Lexilla has no such lexer.
/// Returns NO on engine failure (for example a C++ exception), which is reported through `error`.
- (BOOL)setLexerNamed:(NSString *)name error:(NSError *_Nullable *_Nullable)error;

/// Every lexer name Lexilla was built with, including Notepad++'s own user-defined-language lexer.
@property (class, nonatomic, readonly) NSArray<NSString *> *lexerNames;

/// The message Boost.Regex reported for the last failing search ("" when there was none).
@property (nonatomic, readonly, copy) NSString *boostRegexErrorMessage;

#pragma mark - Documents

/// Creates a document holding one reference for the caller (SCI_CREATEDOCUMENT).
///
/// `largePositions` asks for Notepad++'s large-file document, styles-free with 64-bit positions
/// (Buffer.cpp:1002-1008). Returns nil on failure, after logging the reason.
- (nullable NPEDocument *)createDocument:(BOOL)largePositions
                                   error:(NSError *_Nullable *_Nullable)error;

/// Shows `document` in this view, or detaches the view when it is nil (SCI_SETDOCPOINTER). Scintilla
/// takes its own reference on the new document and drops the one it held on the old one, so the
/// caller's reference survives the swap.
- (void)showDocument:(nullable NPEDocument *)document NS_SWIFT_NAME(showDocument(_:));

/// Reads this view's caret, selection, scroll position and folded header lines into `state`.
- (void)readViewState:(NPEViewState *)state NS_SWIFT_NAME(readViewState(into:));

/// Applies `state` to the document this view shows: folds first, then caret and scroll position, in
/// Notepad++'s order (`syncFoldStateWith`, then `restoreCurrentPosPreStep`).
- (void)applyViewState:(NPEViewState *)state NS_SWIFT_NAME(applyViewState(_:));

/// Drops the caller's reference (SCI_RELEASEDOCUMENT). The document is destroyed once nothing shows
/// it any more, so its owner detaches it from every view first.
- (void)releaseDocument:(NPEDocument *)document NS_SWIFT_NAME(releaseDocument(_:));

@end

NS_ASSUME_NONNULL_END
