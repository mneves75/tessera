// Hardening K5, harness 1: hostile bytes into Notepad++'s loader and language detection.
//
// Each input is loaded by NPCEncoding the way Buffer.cpp:2309-2340 loads a file, once per default
// code page the app offers (DefaultCodePage.table, passed in by tools/fuzz.sh as FUZZ_CODEPAGES),
// with encoding detection on and off; then the same bytes go through content language detection
// (detectLanguageFromTextBeginning) under a file name with no extension, so the name decides nothing.

#import <Foundation/Foundation.h>

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <vector>

#import "NppCore.h"

static NPCLanguageStyles *languageStyles;
static std::vector<NSInteger> codePages;

static NSData *fileOrDie(NSString *path) {
	NSData *data = [NSData dataWithContentsOfFile:path];
	if (data == nil) {
		fprintf(stderr, "loader: cannot read %s\n", path.UTF8String);
		exit(2);
	}
	return data;
}

extern "C" int LLVMFuzzerInitialize(int *, char ***) {
	@autoreleasepool {
		const char *models = getenv("FUZZ_MODELS");
		const char *pages = getenv("FUZZ_CODEPAGES");
		if (models == nullptr || pages == nullptr) {
			fprintf(stderr, "loader: FUZZ_MODELS and FUZZ_CODEPAGES must be set (tools/fuzz.sh sets them)\n");
			exit(2);
		}
		for (NSString *page in [@(pages) componentsSeparatedByString:@","]) {
			codePages.push_back(page.integerValue);
		}
		NSString *directory = @(models);
		NSError *error = nil;
		languageStyles = [NPCLanguageStyles
			stylesWithLanguagesData:fileOrDie([directory stringByAppendingPathComponent:@"langs.model.xml"])
			             stylesData:fileOrDie([directory stringByAppendingPathComponent:@"stylers.model.xml"])
			          fontInstalled:nil
			                  error:&error];
		if (languageStyles == nil || codePages.empty()) {
			fprintf(stderr, "loader: setup failed: %s\n", error.localizedDescription.UTF8String ?: "no code pages");
			exit(2);
		}
		fprintf(stderr, "loader: %zu default code pages, detection on and off\n", codePages.size());
	}
	return 0;
}

extern "C" int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
	@autoreleasepool {
		NSData *bytes = [NSData dataWithBytesNoCopy:(void *)data length:size freeWhenDone:NO];
		for (NSInteger page : codePages) {
			for (BOOL detects : {YES, NO}) {
				NPCLoadOptions *options = [NPCLoadOptions defaultOptions];
				options.defaultCodePage = page;
				options.detectsEncoding = detects;
				NSError *error = nil;
				// A refusal is an answer, not a finding; only a sanitizer report is.
				(void)[NPCEncoding loadBytes:bytes options:options error:&error];
			}
		}
		(void)[NPCEncoding detectedCharsetNameForBytes:bytes];
		(void)[languageStyles languageNameForFileName:@"fuzz-input" firstBytes:bytes];
	}
	return 0;
}
