// NppCore's Objective-C++ façade over Notepad++'s languages-and-styles extract (ADR 0009).
//
// The C++ side is an extract: NppParameters.cpp holds the langs.xml/stylers.xml readers,
// BufferLanguage.cpp the file-to-language rules, ScintillaEditView.cpp the lexer setup, and
// NppLanguageStyles.cpp calls them. This file moves values between that and Objective-C, adapts the
// messaging protocol to the extract's ScintillaHost, and turns failures into NSError. No STL type and
// no C++ exception crosses NppCore.h.
//
// Only NppLanguageStyles.h is included: Notepad++'s `Style` cannot share this translation unit with
// Foundation's MacTypes.h `Style` typedef.

#import "NppCore.h"

#include <exception>
#include <memory>
#include <string>
#include <vector>

#include "NppLanguageStyles.h"

namespace {

NSString *const NPCStylesErrorDomain = @"NPCStylesErrorDomain";

enum {
	NPCStylesErrorMalformedLanguages = 1,
	NPCStylesErrorMalformedStyles = 2,
	NPCStylesErrorLexerUnavailable = 3,
	NPCStylesErrorEngineFailure = 4,
};

NSError *stylesError(NSInteger code, NSString *reason)
{
	return [NSError errorWithDomain:NPCStylesErrorDomain
							   code:code
						   userInfo:@{NSLocalizedDescriptionKey : reason ?: @"Unknown styles error"}];
}

/// A `std::wstring` holds one UTF-16 code unit per element (compat/windows.h), so the NSString round
/// trip goes through unichar, as NPCSession.mm does.
std::wstring wstringFromNSString(NSString *string)
{
	const NSUInteger length = string.length;
	std::wstring result;
	if (length == 0)
		return result;
	std::vector<unichar> units(length);
	[string getCharacters:units.data() range:NSMakeRange(0, length)];
	result.reserve(length);
	for (unichar unit : units)
		result.push_back(static_cast<wchar_t>(unit));
	return result;
}

NSString *stringFromWString(const std::wstring &string)
{
	if (string.empty())
		return @"";
	std::vector<unichar> units;
	units.reserve(string.size());
	for (wchar_t unit : string)
		units.push_back(static_cast<unichar>(unit & 0xFFFF));
	return [NSString stringWithCharacters:units.data() length:units.size()];
}

/// The extract's view of an Objective-C view. The first lexer failure is kept for the caller.
class MessagingHost final : public ScintillaHost
{
public:
	explicit MessagingHost(id<NPCScintillaMessaging> view) : _view(view) {}

	intptr_t message(unsigned int msg, uintptr_t wParam, intptr_t lParam) override
	{
		return [_view message:msg wParam:wParam lParam:lParam];
	}

	bool createLexer(const char *lexerName) override
	{
		NSString *name = lexerName ? [NSString stringWithUTF8String:lexerName] : nil;
		NSError *error = nil;
		const BOOL created = name ? [_view setLexerNamed:name error:&error] : NO;
		if (!created && !_lexerError)
		{
			_lexerError = stylesError(NPCStylesErrorLexerUnavailable,
				[NSString stringWithFormat:@"The view could not create the lexer \"%s\": %@",
					lexerName ? lexerName : "(null)", error.localizedDescription ?: @"no reason given"]);
		}
		return created;
	}

	NSError *lexerError() const { return _lexerError; }

private:
	id<NPCScintillaMessaging> _view;
	NSError *_lexerError = nil;
};

} // namespace

@implementation NPCLanguageStyles {
	std::unique_ptr<NppLanguageStyles> _styles;
	NSArray<NSString *> *_languageNames;
	NSInteger _defaultForegroundRGB;
	NSInteger _defaultBackgroundRGB;
	NSString *_defaultFontName;
	NSInteger _defaultFontSize;
}

+ (nullable instancetype)stylesWithLanguagesData:(NSData *)languagesData
                                      stylesData:(NSData *)stylesData
                                   fontInstalled:(BOOL (^)(NSString *))fontInstalled
                                           error:(NSError **)error
{
	try {
		std::function<bool(const std::wstring &)> question;
		if (fontInstalled) {
			BOOL (^block)(NSString *) = [fontInstalled copy];
			question = [block](const std::wstring &fontName) -> bool {
				return block(stringFromWString(fontName)) ? true : false;
			};
		}

		NppLanguageStyles::LoadResult result = NppLanguageStyles::LoadResult::ok;
		std::string message;
		std::unique_ptr<NppLanguageStyles> styles = NppLanguageStyles::load(
			languagesData.bytes, languagesData.length, stylesData.bytes, stylesData.length,
			std::move(question), &result, &message);
		if (!styles) {
			if (error) {
				const BOOL languages = result == NppLanguageStyles::LoadResult::malformedLanguages;
				*error = stylesError(languages ? NPCStylesErrorMalformedLanguages : NPCStylesErrorMalformedStyles,
					[NSString stringWithFormat:@"The %@ file is not readable XML: %s",
						languages ? @"languages" : @"styles", message.c_str()]);
			}
			return nil;
		}
		return [[self alloc] initWithStyles:std::move(styles)];
	} catch (const std::exception &exception) {
		if (error)
			*error = stylesError(NPCStylesErrorEngineFailure,
				[NSString stringWithFormat:@"Reading the styles failed: %s", exception.what()]);
		return nil;
	} catch (...) {
		if (error)
			*error = stylesError(NPCStylesErrorEngineFailure, @"Reading the styles failed.");
		return nil;
	}
}

- (instancetype)initWithStyles:(std::unique_ptr<NppLanguageStyles>)styles
{
	self = [super init];
	if (self) {
		_styles = std::move(styles);

		NSMutableArray<NSString *> *names = [NSMutableArray array];
		for (const std::wstring &name : _styles->languageNames())
			[names addObject:stringFromWString(name)];
		_languageNames = [names copy];

		const NppLanguageStyles::DefaultStyle defaultStyle = _styles->defaultStyle();
		_defaultForegroundRGB = defaultStyle.foregroundRGB;
		_defaultBackgroundRGB = defaultStyle.backgroundRGB;
		_defaultFontName = defaultStyle.fontName.empty() ? nil : stringFromWString(defaultStyle.fontName);
		_defaultFontSize = defaultStyle.fontSize;
	}
	return self;
}

- (NSArray<NSString *> *)languageNames { return _languageNames; }
- (NSInteger)defaultForegroundRGB { return _defaultForegroundRGB; }
- (NSInteger)defaultBackgroundRGB { return _defaultBackgroundRGB; }
- (NSString *)defaultFontName { return _defaultFontName; }
- (NSInteger)defaultFontSize { return _defaultFontSize; }

- (NSString *)languageNameForFileName:(NSString *)fileName firstBytes:(NSData *)firstBytes
{
	try {
		return stringFromWString(_styles->languageNameForFile(wstringFromNSString(fileName),
			firstBytes ? static_cast<const unsigned char *>(firstBytes.bytes) : nullptr,
			firstBytes ? firstBytes.length : 0));
	} catch (...) {
		return @"normal";
	}
}

- (NSString *)shortNameForLanguage:(NSString *)languageName
{
	try {
		std::wstring shortName;
		return NppLanguageStyles::tableRow(wstringFromNSString(languageName), &shortName, nullptr, nullptr)
			? stringFromWString(shortName) : nil;
	} catch (...) {
		return nil;
	}
}

- (NSString *)longNameForLanguage:(NSString *)languageName
{
	try {
		std::wstring longName;
		return NppLanguageStyles::tableRow(wstringFromNSString(languageName), nullptr, &longName, nullptr)
			? stringFromWString(longName) : nil;
	} catch (...) {
		return nil;
	}
}

- (NSString *)lexerNameForLanguage:(NSString *)languageName
{
	try {
		std::string lexerName;
		return NppLanguageStyles::tableRow(wstringFromNSString(languageName), nullptr, nullptr, &lexerName)
			? [NSString stringWithUTF8String:lexerName.c_str()] : nil;
	} catch (...) {
		return nil;
	}
}

- (NSString *)sessionNameForLanguage:(NSString *)languageName
{
	try {
		return stringFromWString(_styles->sessionName(wstringFromNSString(languageName)));
	} catch (...) {
		return @"None (Normal Text)";
	}
}

- (NSString *)languageForSessionName:(NSString *)sessionName
{
	try {
		return stringFromWString(_styles->languageForSessionName(wstringFromNSString(sessionName)));
	} catch (...) {
		return @"normal";
	}
}

/// Runs `body` with a host over `view`, and reports a lexer the view could not create or a C++
/// exception as an error.
- (BOOL)withView:(id<NPCScintillaMessaging>)view
           error:(NSError **)error
            body:(void (^)(NppLanguageStyles &styles, ScintillaHost &host))body
{
	MessagingHost host(view);
	try {
		body(*_styles, host);
	} catch (const std::exception &exception) {
		if (error)
			*error = stylesError(NPCStylesErrorEngineFailure,
				[NSString stringWithFormat:@"Styling the view failed: %s", exception.what()]);
		return NO;
	} catch (...) {
		if (error)
			*error = stylesError(NPCStylesErrorEngineFailure, @"Styling the view failed.");
		return NO;
	}
	if (NSError *lexerError = host.lexerError()) {
		if (error)
			*error = lexerError;
		return NO;
	}
	return YES;
}

- (BOOL)applyLanguage:(NSString *)languageName
               toView:(id<NPCScintillaMessaging>)view
                error:(NSError **)error
{
	return [self withView:view error:error body:^(NppLanguageStyles &styles, ScintillaHost &host) {
		styles.applyLanguage(host, wstringFromNSString(languageName));
	}];
}

- (BOOL)applyGlobalStylesToView:(id<NPCScintillaMessaging>)view error:(NSError **)error
{
	return [self withView:view error:error body:^(NppLanguageStyles &styles, ScintillaHost &host) {
		styles.applyGlobalStyles(host);
	}];
}

- (BOOL)updateLineNumberWidthOfView:(id<NPCScintillaMessaging>)view error:(NSError **)error
{
	return [self withView:view error:error body:^(NppLanguageStyles &styles, ScintillaHost &host) {
		styles.updateLineNumberWidth(host);
	}];
}

@end
