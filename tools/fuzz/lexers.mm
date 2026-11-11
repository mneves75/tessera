// Hardening K5, harness 2: hostile bytes styled by every Lexilla lexer the language table names.
//
// Goes through the app's own bridges: one offscreen NPEEditorView per lexer, set up once by
// NPCLanguageStyles' defineDocType extract (keywords, properties, substyles, as the app applies
// them); each input replaces the document and is styled to the end (SCI_COLOURISE 0, -1). The
// languages come from ScintillaEditView.cpp's _langNameInfoArray, passed in by tools/fuzz.sh as
// FUZZ_LANGUAGES. Each language is applied as the app applies it; when that installs another
// lexer than the table's column, the table's lexer is also set by name. One view per distinct
// installed lexer; "null", "user" and "searchResult" are skipped (reasons below).

#import <AppKit/AppKit.h>

#include <cstdint>
#include <cstdio>
#include <cstdlib>

#import "NppCore.h"
#import "NppEngine.h"
#include "Scintilla.h"

static NSMutableArray<NPEEditorView *> *views;
static NSMutableArray<NSString *> *lexers;

static NSData *fileOrDie(NSString *path) {
	NSData *data = [NSData dataWithContentsOfFile:path];
	if (data == nil) {
		fprintf(stderr, "lexers: cannot read %s\n", path.UTF8String);
		exit(2);
	}
	return data;
}

extern "C" int LLVMFuzzerInitialize(int *, char ***) {
	@autoreleasepool {
		const char *models = getenv("FUZZ_MODELS");
		const char *languages = getenv("FUZZ_LANGUAGES");
		if (models == nullptr || languages == nullptr) {
			fprintf(stderr, "lexers: FUZZ_MODELS and FUZZ_LANGUAGES must be set (tools/fuzz.sh sets them)\n");
			exit(2);
		}
		[NSApplication sharedApplication];
		NSString *directory = @(models);
		NSError *error = nil;
		NPCLanguageStyles *styles = [NPCLanguageStyles
			stylesWithLanguagesData:fileOrDie([directory stringByAppendingPathComponent:@"langs.model.xml"])
			             stylesData:fileOrDie([directory stringByAppendingPathComponent:@"stylers.model.xml"])
			          fontInstalled:nil
			                  error:&error];
		if (styles == nil) {
			fprintf(stderr, "lexers: styles failed: %s\n", error.localizedDescription.UTF8String);
			exit(2);
		}
		views = [NSMutableArray array];
		lexers = [NSMutableArray array];
		NSMutableArray<NSString *> *failed = [NSMutableArray array];
		// keep: the view joins the run unless a view with the same installed lexer already did.
		BOOL (^keep)(NPEEditorView *, NSString *) = ^BOOL(NPEEditorView *view, NSString *what) {
			char installed[64] = {0};
			if ([view message:SCI_GETLEXERLANGUAGE wParam:0 lParam:0] >= (NSInteger)sizeof installed) {
				[failed addObject:[what stringByAppendingString:@": lexer name too long"]];
				return NO;
			}
			[view message:SCI_GETLEXERLANGUAGE wParam:0 lParam:(NSInteger)(intptr_t)installed];
			NSString *name = @(installed).lowercaseString;
			if ([name isEqualToString:@"null"] || [lexers containsObject:name]) {
				return NO;
			}
			// Proof the lexer styles: a sample is styled to its end. escseq styles only the lines that
			// hold a control sequence (LexEscSeq.cxx:371), so its sample holds one. Hostile input is
			// not held to this: some lexers stop at a NUL byte, and LexCaml styles past the end on
			// 0xFE (LexCaml.cxx:303); neither is a sanitizer report.
			NSData *sample = [@"\x1b[1mx = 1 // a\n" dataUsingEncoding:NSUTF8StringEncoding];
			NSError *sampleError = nil;
			if (![view setDocumentBytes:sample error:&sampleError]) {
				[failed addObject:[what stringByAppendingString:@": sample refused"]];
				return NO;
			}
			[view message:SCI_COLOURISE wParam:0 lParam:-1];
			NSInteger styled = [view message:SCI_GETENDSTYLED wParam:0 lParam:0];
			if (styled < (NSInteger)sample.length) {
				[failed addObject:[NSString stringWithFormat:@"%@ (%@ styled %ld of %lu sample bytes)", what,
				                                             name, (long)styled, (unsigned long)sample.length]];
				return NO;
			}
			[views addObject:view];
			[lexers addObject:name];
			return YES;
		};
		for (NSString *language in [@(languages) componentsSeparatedByString:@","]) {
			NSString *lexer = [styles lexerNameForLanguage:language];
			// Two lexers style nothing without state the host sets and a document cannot supply:
			// "user" needs a user-defined-language definition (Notepad++'s setUserLexer), and
			// "searchResult" needs the Find Results view's markings, passed as a raw pointer in the
			// "@MarkingsStruct" property (LexSearchResult.cxx:117-125).
			if (lexer == nil || [lexer isEqualToString:@"null"] || [lexer isEqualToString:@"user"]
			    || [lexer isEqualToString:@"searchResult"]) {
				continue;
			}
			// The language as the app applies it: keywords, properties and the lexer defineDocType
			// installs, which is not always the table's column (php installs hypertext).
			NPEEditorView *applied = [[NPEEditorView alloc] initWithFrame:NSMakeRect(0, 0, 800, 600)];
			if (applied == nil
			    || ![styles applyLanguage:language toView:(id<NPCScintillaMessaging>)applied error:&error]) {
				[failed addObject:[NSString stringWithFormat:@"%@ (apply)", language]];
				continue;
			}
			keep(applied, language);
			// The table's own lexer too, by name, when the apply installed another one (php installs
			// hypertext; the table names phpscript).
			if (![lexers containsObject:lexer.lowercaseString]) {
				NPEEditorView *named = [[NPEEditorView alloc] initWithFrame:NSMakeRect(0, 0, 800, 600)];
				if (named == nil || ![named setLexerNamed:lexer error:&error]) {
					[failed addObject:[NSString stringWithFormat:@"%@ (%@ by name)", language, lexer]];
					continue;
				}
				keep(named, lexer);
			}
		}
		fprintf(stderr, "lexers: %lu lexers: %s\n", (unsigned long)lexers.count,
		        [lexers componentsJoinedByString:@" "].UTF8String);
		if (failed.count > 0) {
			// Every lexer the table names must be fuzzed; a missing one is a setup failure.
			fprintf(stderr, "lexers: could not set up: %s\n", [failed componentsJoinedByString:@", "].UTF8String);
			exit(2);
		}
	}
	return 0;
}

extern "C" int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	@autoreleasepool {
		NSData *bytes = [NSData dataWithBytesNoCopy:(void *)data length:size freeWhenDone:NO];
		for (NPEEditorView *view in views) {
			NSError *error = nil;
			if (![view setDocumentBytes:bytes error:&error]) {
				fprintf(stderr, "lexers: the engine refused %zu bytes: %s\n", size,
				        error.localizedDescription.UTF8String);
				abort();
			}
			// As Editor.swift does after every load: without it each input's ClearAll keeps the
			// previous input in the undo history, and the views grow until the RSS limit.
			[view message:SCI_EMPTYUNDOBUFFER wParam:0 lParam:0];
			[view message:SCI_COLOURISE wParam:0 lParam:-1];
		}
	}
	return 0;
}
