// Tessera's Objective-C façade over Notepad++ v8.9.9's editing engine.
//
// This is the only NppEngine header Swift imports, and it is pure Objective-C on purpose: upstream
// Scintilla.h adds a C++ block (std::vector and std::pair structs) and ScintillaView.h imports it,
// so neither can be imported by Swift. No STL type, Scintilla pointer or C++ exception crosses the
// boundary; C++ exceptions are caught in NPEEditorView.mm and surface as NO / NSError.

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>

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

/// Receives the editor's notifications on the main thread.
NS_SWIFT_UI_ACTOR
@protocol NPEEditorViewDelegate <NSObject>

- (void)editorView:(NPEEditorView *)editorView didReceive:(NPENotification *)notification;

@end

/// A view hosting Notepad++'s Scintilla Cocoa control.
///
/// The document lives in Scintilla: text, styling and undo are the engine's, never the view's.
@interface NPEEditorView : NSView

@property (nonatomic, weak, nullable) id<NPEEditorViewDelegate> delegate;

/// Raw Scintilla message passthrough (`wParam`/`lParam` follow Scintilla's own conventions).
/// Returns the message result; message numbers are the SCI_* values.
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

@end

NS_ASSUME_NONNULL_END
