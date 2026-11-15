/* Notepad++ v8.9.9's session.xml reader and writer, extracted for Tessera (ADR 0007).
 *
 * Reader: NppParameters::getSessionFromXmlTree, Parameters.cpp:3416-3755.
 * Writer: NppParameters::writeSession, Parameters.cpp:4830-5013.
 *
 * The bodies below are the upstream ones. Each change is a Win32, UI or file-system call and carries
 * `// upstream Parameters.cpp:<line>: <what changed>` immediately above it. Nothing else differs:
 * the attribute order, the defaults, the FILETIME pair, the mark and fold lists and the backup-path
 * confinement are upstream's.
 */

#include "NppSession.h"

#include "NppXml.h"  // vendored byte-identical: PowerEditor/src/NppXml.h

#include <pugixml.hpp>

#include <algorithm>
#include <array>
#include <cctype>
#include <cerrno>
#include <cinttypes>
#include <cstdlib>
#include <cstdio>
#include <cstring>
#include <cwctype>
#include <fcntl.h>
#include <sstream>
#include <string>
#include <sys/stat.h>
#include <unistd.h>

namespace
{
	// MARK: - Strings

	// upstream Common.cpp:605-616: string2wstring, copied. One wchar_t element is one UTF-16 code
	// unit on this build (compat/windows.h documents the same convention for MultiByteToWideChar).
	std::wstring string2wstring(const std::string& rString, UINT codepage = CP_UTF8)
	{
		// includes null terminator
		const int len = ::MultiByteToWideChar(codepage, 0, rString.c_str(), -1, nullptr, 0);
		if (len > 0)
		{
			auto str = std::wstring(static_cast<size_t>(len), L'\0');
			::MultiByteToWideChar(codepage, 0, rString.c_str(), -1, str.data(), len);
			str.resize(static_cast<size_t>(len) - 1); // remove extra null terminator
			return str;
		}
		return std::wstring();
	}

	// upstream Common.cpp:619-630
	std::string wstring2string(const std::wstring& rwString, UINT codepage = CP_UTF8)
	{
		const int len = ::WideCharToMultiByte(codepage, 0, rwString.c_str(), -1, nullptr, 0, nullptr, nullptr);
		if (len > 0)
		{
			auto str = std::string(static_cast<size_t>(len), '\0');
			::WideCharToMultiByte(codepage, 0, rwString.c_str(), -1, str.data(), len, nullptr, nullptr);
			str.resize(static_cast<size_t>(len) - 1); // remove extra null terminator
			return str;
		}
		return std::string();
	}

	// upstream Common.cpp:816-821: stringToLower. getSysLocale() is not part of this extract, so
	// the code unit's own lowercase is used; on Windows' ordinal comparisons that is the same answer
	// for the ASCII paths a session holds.
	std::wstring stringToLower(std::wstring strToConvert)
	{
		std::transform(strToConvert.begin(), strToConvert.end(), strToConvert.begin(),
			[](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
		return strToConvert;
	}

	// Parameters.cpp:719-730
	bool getBoolAttribute(const NppXml::Element& elem, const char* name, bool defaultVal = false,
		const std::array<const char*, 2>& strs2cmp = { "yes", "no" })
	{
		const char* str = NppXml::attribute(elem, name);
		if (str)
		{
			if (std::strcmp(str, strs2cmp[0]) == 0)
				return true;
			if (std::strcmp(str, strs2cmp[1]) == 0)
				return false;
		}
		return defaultVal;
	}

	// Parameters.cpp:714-718: setBoolAttribute writes yes/no.
	bool setBoolAttribute(NppXml::Element& elem, const char* name, bool value)
	{
		return NppXml::setAttribute(elem, name, value ? "yes" : "no");
	}

	// MARK: - Paths

	// upstream Parameters.cpp:3577-3621: PathCanonicalize, GetFullPathNameW, PathFindFileNameW and
	// CompareStringOrdinal are Win32 path calls. These three helpers answer the same questions over
	// POSIX paths and keep both separators, because a session written on Windows names its payloads
	// with backslashes and must still be confined to this machine's backup folder.

	std::string fileNamePart(const std::string& path)
	{
		const auto pos = path.find_last_of("/\\");
		return pos == std::string::npos ? path : path.substr(pos + 1);
	}

	/// Lexical normalisation: both separators become '/', "." and ".." are resolved, repeated
	/// separators collapse. No file system access and no symlink resolution, like PathCanonicalize.
	std::string normalizePath(const std::string& path)
	{
		std::string input = path;
		std::replace(input.begin(), input.end(), '\\', '/');

		const bool absolute = !input.empty() && input[0] == '/';
		std::vector<std::string> parts;
		size_t position = 0;
		while (position <= input.size())
		{
			const size_t next = input.find('/', position);
			const size_t end = next == std::string::npos ? input.size() : next;
			std::string part = input.substr(position, end - position);
			if (part == "..")
			{
				if (!parts.empty() && parts.back() != "..")
					parts.pop_back();
				else if (!absolute)
					parts.push_back(part);
			}
			else if (!part.empty() && part != ".")
			{
				parts.push_back(part);
			}
			if (next == std::string::npos)
				break;
			position = next + 1;
		}

		std::string result = absolute ? "/" : "";
		for (size_t i = 0; i < parts.size(); ++i)
		{
			if (i)
				result += '/';
			result += parts[i];
		}
		return result.empty() ? "." : result;
	}

	/// CompareStringOrdinal(…, TRUE) — a case-insensitive prefix test — over the normalised form.
	bool pathIsConfinedTo(const std::string& directory, const std::string& path)
	{
		std::string dir = normalizePath(directory);
		if (dir.empty())
			return false;
		if (dir.back() != '/')
			dir += '/';
		std::string candidate = normalizePath(path);
		if (candidate.size() < dir.size())
			return false;
		for (size_t i = 0; i < dir.size(); ++i)
		{
			if (std::tolower(static_cast<unsigned char>(dir[i]))
				!= std::tolower(static_cast<unsigned char>(candidate[i])))
				return false;
		}
		return true;
	}

	// MARK: - Unknown content

	using NameList = std::vector<const char*>;

	bool isKnownName(const char* name, const NameList& known)
	{
		for (const char* candidate : known)
		{
			if (std::strcmp(name, candidate) == 0)
				return true;
		}
		return false;
	}

	const NameList kNotepadPlusAttributes;
	const NameList kSessionAttributes { "activeView" };
	const NameList kViewAttributes { "activeIndex" };
	const NameList kFileAttributes {
		"firstVisibleLine", "xOffset", "scrollWidth", "startPos", "endPos", "selMode", "offset",
		"wrapCount", "lang", "encoding", "userReadOnly", "filename", "backupFilePath",
		"originalFileLastModifTimestamp", "originalFileLastModifTimestampHigh", "tabColourId", "RTL",
		"tabPinned", "untitleTabRenamed", "mapFirstVisibleDisplayLine", "mapFirstVisibleDocLine",
		"mapLastVisibleDocLine", "mapNbLine", "mapHigherPos", "mapWidth", "mapHeight",
		"mapKByteInDoc", "mapWrapIndentMode", "mapIsWrap",
	};
	const NameList kLineAttributes { "line" };
	// A Mark or Fold has no known children; a child named `line` is unknown content like any other.
	const NameList kNoLineChildren;
	const NameList kFileBrowserAttributes { "latestSelectedItem" };
	const NameList kRootAttributes { "foldername" };
	const NameList kExpandedAttributes { "path" };

	/// Copies every attribute `node`'s writer does not produce, in the file's own order, after the
	/// known ones (docs/spec/02-formats/session.md, "Unknown attributes and elements are preserved").
	void copyUnknownAttributes(const pugi::xml_node& from, pugi::xml_node to, const NameList& known)
	{
		if (!from || !to)
			return;
		for (pugi::xml_attribute attribute = from.first_attribute(); attribute;
			attribute = attribute.next_attribute())
		{
			if (isKnownName(attribute.name(), known))
				continue;
			if (to.attribute(attribute.name()))
				continue;
			to.append_attribute(attribute.name()).set_value(attribute.value());
		}
	}

	/// The child elements this build does not write, appended after the known ones.
	void copyUnknownChildren(const pugi::xml_node& from, pugi::xml_node to, const NameList& known)
	{
		if (!from || !to)
			return;
		for (pugi::xml_node child = from.first_child(); child; child = child.next_sibling())
		{
			if (child.type() != pugi::node_element)
				continue;
			if (isKnownName(child.name(), known))
				continue;
			to.append_copy(child);
		}
	}

	std::vector<pugi::xml_node> childrenNamed(const pugi::xml_node& parent, const char* name)
	{
		std::vector<pugi::xml_node> children;
		for (pugi::xml_node node = NppXml::firstChildElement(parent, name); node;
			node = NppXml::nextSiblingElement(node, name))
		{
			children.push_back(node);
		}
		return children;
	}

	/// Carries the unknown content of `<Mark>`/`<Fold>` entries across a rewrite, matched by the line
	/// each one names — never by position.
	///
	/// After a bookmark is removed from line 10, line 20 must keep its own unknown attribute, and the
	/// removed line's content must not move onto it. `line` is a known *attribute*; a child element
	/// called `line` is unknown content and is preserved with the rest.
	void mergeLineChildren(const pugi::xml_node& from, pugi::xml_node to, const char* name)
	{
		const auto oldChildren = childrenNamed(from, name);
		for (const pugi::xml_node newChild : childrenNamed(to, name))
		{
			const char* line = NppXml::attribute(newChild, "line");
			if (!line)
				continue;
			for (const pugi::xml_node oldChild : oldChildren)
			{
				const char* oldLine = NppXml::attribute(oldChild, "line");
				if (!oldLine || std::strcmp(oldLine, line) != 0)
					continue;
				copyUnknownAttributes(oldChild, newChild, kLineAttributes);
				copyUnknownChildren(oldChild, newChild, kNoLineChildren);
				break;
			}
		}
	}

	/// One old `<File>` entry and the view it was written under.
	struct OldFile
	{
		std::string name;
		const char* view;
		pugi::xml_node node;
	};

	/// The old entry a new one replaces: the same file in the same view, or — when that file has
	/// moved — the single entry with that name in the other view.
	///
	/// There is deliberately no positional fallback: after `[A, B]` becomes `[C, B]`, C is a
	/// different file and must not inherit A's unknown content.
	pugi::xml_node matchingOldFile(
		const std::vector<OldFile>& olds, const char* view, const char* name)
	{
		pugi::xml_node sameView;
		std::vector<pugi::xml_node> otherView;
		for (const OldFile& old : olds)
		{
			if (old.name != name)
				continue;
			if (std::strcmp(old.view, view) == 0)
			{
				if (!sameView)
					sameView = old.node;
			}
			else
			{
				otherView.push_back(old.node);
			}
		}
		if (sameView)
			return sameView;
		return otherView.size() == 1 ? otherView.front() : pugi::xml_node();
	}

	std::vector<OldFile> oldFilesOf(const pugi::xml_node& oldSession)
	{
		std::vector<OldFile> olds;
		for (const char* viewName : { "mainView", "subView" })
		{
			const pugi::xml_node view = NppXml::firstChildElement(oldSession, viewName);
			if (!view)
				continue;
			for (const pugi::xml_node file : childrenNamed(view, "File"))
			{
				if (const char* name = NppXml::attribute(file, "filename"))
					olds.push_back(OldFile{name, viewName, file});
			}
		}
		return olds;
	}

	void mergeFiles(
		const std::vector<OldFile>& olds, const char* viewName, const pugi::xml_node& oldView,
		pugi::xml_node newView)
	{
		(void)oldView;
		for (const pugi::xml_node newFile : childrenNamed(newView, "File"))
		{
			const char* name = NppXml::attribute(newFile, "filename");
			if (!name)
				continue;
			const pugi::xml_node oldFile = matchingOldFile(olds, viewName, name);
			if (!oldFile)
				continue;
			copyUnknownAttributes(oldFile, newFile, kFileAttributes);
			mergeLineChildren(oldFile, newFile, "Mark");
			mergeLineChildren(oldFile, newFile, "Fold");
			copyUnknownChildren(oldFile, newFile, { "Mark", "Fold" });
		}
	}

	void mergeFileBrowser(const pugi::xml_node& oldSession, pugi::xml_node newSession)
	{
		const pugi::xml_node oldBrowser = NppXml::firstChildElement(oldSession, "FileBrowser");
		pugi::xml_node newBrowser = NppXml::firstChildElement(newSession, "FileBrowser");
		if (!oldBrowser || !newBrowser)
			return;
		copyUnknownAttributes(oldBrowser, newBrowser, kFileBrowserAttributes);

		const auto oldRoots = childrenNamed(oldBrowser, "root");
		const auto newRoots = childrenNamed(newBrowser, "root");
		for (size_t i = 0; i < newRoots.size() && i < oldRoots.size(); ++i)
		{
			copyUnknownAttributes(oldRoots[i], newRoots[i], kRootAttributes);
			const auto oldExpanded = childrenNamed(oldRoots[i], "expanded");
			const auto newExpanded = childrenNamed(newRoots[i], "expanded");
			for (size_t j = 0; j < newExpanded.size() && j < oldExpanded.size(); ++j)
				copyUnknownAttributes(oldExpanded[j], newExpanded[j], kExpandedAttributes);
			copyUnknownChildren(oldRoots[i], newRoots[i], { "expanded" });
		}
		copyUnknownChildren(oldBrowser, newBrowser, { "root" });
	}

	/// Carries the previous file's unknown content into the document this build produced.
	void mergeUnknowns(const pugi::xml_document& previous, pugi::xml_document& produced)
	{
		const pugi::xml_node oldRoot = NppXml::firstChildElement(previous.root(), "NotepadPlus");
		pugi::xml_node newRoot = NppXml::firstChildElement(produced.root(), "NotepadPlus");
		if (!oldRoot || !newRoot)
			return;
		copyUnknownAttributes(oldRoot, newRoot, kNotepadPlusAttributes);

		const pugi::xml_node oldSession = NppXml::firstChildElement(oldRoot, "Session");
		pugi::xml_node newSession = NppXml::firstChildElement(newRoot, "Session");
		if (oldSession && newSession)
		{
			copyUnknownAttributes(oldSession, newSession, kSessionAttributes);
			const std::vector<OldFile> olds = oldFilesOf(oldSession);
			for (const char* viewName : { "mainView", "subView" })
			{
				const pugi::xml_node oldView = NppXml::firstChildElement(oldSession, viewName);
				pugi::xml_node newView = NppXml::firstChildElement(newSession, viewName);
				if (!newView)
					continue;
				if (oldView)
					copyUnknownAttributes(oldView, newView, kViewAttributes);
				mergeFiles(olds, viewName, oldView, newView);
				if (oldView)
					copyUnknownChildren(oldView, newView, { "File" });
			}
			mergeFileBrowser(oldSession, newSession);
			copyUnknownChildren(oldSession, newSession, { "mainView", "subView", "FileBrowser" });
		}
		copyUnknownChildren(oldRoot, newRoot, { "Session" });
	}
}

namespace NppSession
{
	// MARK: - Reader (Parameters.cpp:3416-3755)

	bool isUncPath(const std::string& path)
	{
		// upstream MISC/Common/Common.cpp:1863-1882: any pair of leading separators starts a UNC path,
		// plus the extended-length \\?\UNC\ form.
		auto isPathSep = [](char c) { return c == '\\' || c == '/'; };
		if (path.size() >= 4 && isPathSep(path[0]) && isPathSep(path[1]) && path[2] == '?'
			&& isPathSep(path[3]))
		{
			const std::string rest = path.substr(4);
			auto asciiCaseInsensitivePrefix = [&rest](const char* prefix) {
				for (size_t i = 0; i < 4; ++i)
				{
					if (i >= rest.size())
						return false;
					if (std::tolower(static_cast<unsigned char>(rest[i]))
						!= std::tolower(static_cast<unsigned char>(prefix[i])))
						return false;
				}
				return true;
			};
			return asciiCaseInsensitivePrefix("UNC\\") || asciiCaseInsensitivePrefix("UNC/");
		}
		return path.size() >= 2 && isPathSep(path[0]) && isPathSep(path[1]);
	}

	ReadResult getSessionFromXmlTree(
		const pugi::xml_document& doc, Session& session, const Environment& environment,
		bool detectNetworkPath, bool* needsFileUpdate)
	{
		if (needsFileUpdate)
			*needsFileUpdate = false;

		NppXml::Element root = NppXml::firstChildElement(doc.root(), "NotepadPlus");
		if (!root)
			return ReadResult::notASession;

		NppXml::Element sessionRoot = NppXml::firstChildElement(root, "Session");
		if (!sessionRoot)
			return ReadResult::notASession;

		bool bNeedsSessionXmlFileUpdateAfter = false;

		const int index = NppXml::intAttribute(sessionRoot, "activeView", -1);
		if (index >= 0)
		{
			session._activeView = static_cast<size_t>(index);
		}

		static constexpr size_t nbView = 2;
		NppXml::Element viewRoots[nbView] {
			NppXml::firstChildElement(sessionRoot, "mainView"),
			NppXml::firstChildElement(sessionRoot, "subView")
		};

		// upstream Parameters.cpp:3443-3470: HINSTANCE/HWND and the "are we exiting" flag exist to
		// decide whether the whitelist dialog may be shown. Here the host callback decides, so the
		// window handles and the exit flag are gone.
		auto asksNetworkPath = [&](const std::string& utf8Path) {
			if (!detectNetworkPath || !environment.allowsNetworkPath)
				return true;
			if (!isUncPath(utf8Path))
				return true;
			return environment.allowsNetworkPath(utf8Path);
		};

		for (size_t k = 0; k < nbView; ++k)
		{
			if (viewRoots[k])
			{
				const int index2 = NppXml::intAttribute(viewRoots[k], "activeIndex", -1);
				if (index2 >= 0)
				{
					if (k == 0)
						session._activeMainIndex = static_cast<size_t>(index2);
					else // k == 1
						session._activeSubIndex = static_cast<size_t>(index2);
				}

				for (NppXml::Element childNode = NppXml::firstChildElement(viewRoots[k], "File"), nextNode;
					childNode;
					childNode = nextNode)
				{
					// cache the possible next sibling before doing anything else
					nextNode = NppXml::nextSiblingElement(childNode, "File");

					const char* fileName = NppXml::attribute(childNode, "filename");
					if (!fileName)
						continue;

					const std::wstring wstrFileName = string2wstring(fileName);

					// upstream Parameters.cpp:3477-3509: the server whitelist and its dialog become
					// one host question; a "no" skips the entry and marks the file for an update.
					if (!asksNetworkPath(fileName))
					{
						bNeedsSessionXmlFileUpdateAfter = true;
						NppXml::deleteChild(viewRoots[k], childNode);
						continue;
					}

					Position position{
						._firstVisibleLine = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "firstVisibleLine", 0)),
						._startPos = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "startPos", 0)),
						._endPos = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "endPos", 0)),
						._xOffset = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "xOffset", 0)),
						._selMode = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "selMode", 0)),
						._scrollWidth = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "scrollWidth", 1)),
						._offset = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "offset", 0)),
						._wrapCount = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "wrapCount", 0))
					};

					MapPosition mapPosition{
						._firstVisibleDisplayLine = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapFirstVisibleDisplayLine", -1)),
						._firstVisibleDocLine = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapFirstVisibleDocLine", -1)),
						._lastVisibleDocLine = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapLastVisibleDocLine", -1)),
						._nbLine = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapNbLine", -1)),
						._higherPos = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapHigherPos", -1)),
						._width = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapWidth", -1)),
						._height = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapHeight", -1)),
						._wrapIndentMode = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapWrapIndentMode", -1)),
						._KByteInDoc = static_cast<intptr_t>(NppXml::int64Attribute(childNode, "mapKByteInDoc", MapPosition::getMaxPeekLenInKB())),
						._isWrap = getBoolAttribute(childNode, "mapIsWrap")
					};

					const char* langName = NppXml::attribute(childNode, "lang");
					const std::wstring wstrLangName = langName ? string2wstring(langName) : L"";

					const char* backupFilePath = NppXml::attribute(childNode, "backupFilePath");
					// upstream Parameters.cpp:3541: WcharMbcsConvertor::char2wchar. That converter is a
					// process-wide singleton with one mutable buffer per direction, shared with the
					// encoding layer's lock, so the session uses the caller-owned conversion every
					// other string here already uses.
					const std::wstring wstrBackupFilePath = string2wstring(backupFilePath ? backupFilePath : "");

					// upstream Parameters.cpp:3543-3575
					if (!asksNetworkPath(backupFilePath ? backupFilePath : ""))
					{
						bNeedsSessionXmlFileUpdateAfter = true;
						NppXml::deleteChild(viewRoots[k], childNode);
						continue;
					}

					// upstream Parameters.cpp:3577-3621: PathCanonicalize and GetFullPathNameW become
					// the lexical POSIX helpers above; the confinement rule is unchanged, so a path a
					// session points at outside `<settings>/backup/` is reduced to its file name
					// inside that folder.
					std::wstring normalizedBackupFilePath;
					const std::string backupPathUTF8 = wstring2string(wstrBackupFilePath);
					if (!backupPathUTF8.empty())
					{
						std::string candidate = normalizePath(backupPathUTF8);
						if (!pathIsConfinedTo(environment.backupDirectory, candidate))
						{
							std::string safePath = normalizePath(environment.backupDirectory);
							if (!safePath.empty() && safePath.back() != '/')
								safePath += '/';
							safePath += fileNamePart(candidate);
							candidate = safePath;
						}
						normalizedBackupFilePath = string2wstring(candidate);
					}

					FILETIME fileModifiedTimestamp {
						.dwLowDateTime = static_cast<DWORD>(NppXml::uint64Attribute(childNode, "originalFileLastModifTimestamp", 0)),
						.dwHighDateTime = static_cast<DWORD>(NppXml::uint64Attribute(childNode, "originalFileLastModifTimestampHigh", 0))
					};

					const int encoding = NppXml::intAttribute(childNode, "encoding", -1);

					const bool isUserReadOnly = getBoolAttribute(childNode, "userReadOnly");
					const bool isPinned = getBoolAttribute(childNode, "tabPinned");
					const bool isUntitleTabRenamed = getBoolAttribute(childNode, "untitleTabRenamed");

					sessionFileInfo sfi(wstrFileName.c_str(), wstrLangName.c_str(), encoding,
						isUserReadOnly, isPinned, isUntitleTabRenamed,
						position, normalizedBackupFilePath.c_str(), fileModifiedTimestamp, mapPosition);

					sfi._individualTabColour = NppXml::intAttribute(childNode, "tabColourId", -1);
					sfi._isRTL = getBoolAttribute(childNode, "RTL");

					for (NppXml::Element markNode = NppXml::firstChildElement(childNode, "Mark");
						markNode;
						markNode = NppXml::nextSiblingElement(markNode, "Mark"))
					{
						const auto lineNumber = static_cast<intptr_t>(NppXml::int64Attribute(markNode, "line", -1));
						if (lineNumber > -1)
						{
							sfi._marks.push_back(static_cast<size_t>(lineNumber));
						}
					}

					for (NppXml::Element foldNode = NppXml::firstChildElement(childNode, "Fold");
						foldNode;
						foldNode = NppXml::nextSiblingElement(foldNode, "Fold"))
					{
						const auto lineNumber = static_cast<intptr_t>(NppXml::int64Attribute(foldNode, "line", -1));
						if (lineNumber > -1)
						{
							sfi._foldStates.push_back(static_cast<size_t>(lineNumber));
						}
					}
					if (k == 0)
						session._mainViewFiles.push_back(sfi);
					else // k == 1
						session._subViewFiles.push_back(sfi);
				}
			}
		}

		// Node structure and naming corresponds to config.xml
		NppXml::Element fileBrowserRoot = NppXml::firstChildElement(sessionRoot, "FileBrowser");
		if (fileBrowserRoot)
		{
			const char* selectedItemPath = NppXml::attribute(fileBrowserRoot, "latestSelectedItem");
			if (selectedItemPath && selectedItemPath[0])
			{
				session._fileBrowserSelectedItem = string2wstring(selectedItemPath);
			}

			for (NppXml::Element childNode = NppXml::firstChildElement(fileBrowserRoot, "root"), nextNode;
				childNode;
				childNode = nextNode)
			{
				nextNode = NppXml::nextSiblingElement(childNode, "root");

				const char* fileName = NppXml::attribute(childNode, "foldername");
				if (!fileName || !fileName[0])
					continue;

				std::wstring rootFolder = string2wstring(fileName);

				// upstream Parameters.cpp:3689-3717
				if (!asksNetworkPath(fileName))
				{
					bNeedsSessionXmlFileUpdateAfter = true;
					NppXml::deleteChild(fileBrowserRoot, childNode);
					continue;
				}

				std::wstring lowerRoot = stringToLower(rootFolder);
				FileBrowserRootsInfo fileRootInfo(std::move(rootFolder));

				std::unordered_set<std::wstring> seenLower;
				for (NppXml::Element expNode = NppXml::firstChildElement(childNode, "expanded");
					expNode;
					expNode = NppXml::nextSiblingElement(expNode, "expanded"))
				{
					const char* pathAttr = NppXml::attribute(expNode, "path");
					if (!pathAttr || !pathAttr[0])
						continue;

					std::wstring expandedPath = string2wstring(pathAttr);
					std::wstring lowerExpanded = stringToLower(expandedPath);

					if (lowerExpanded.rfind(lowerRoot, 0) != 0)
						continue;

					auto inserted = seenLower.insert(std::move(lowerExpanded));
					if (!inserted.second)
						continue;

					fileRootInfo._expandedPaths.insert(std::move(expandedPath));
				}

				session._fileBrowserRoots.push_back(std::move(fileRootInfo));
			}
		}

		// upstream Parameters.cpp:3746-3751: the update itself is the caller's, because it rewrites
		// the file through SES-WRITE-1's procedure.
		if (needsFileUpdate)
			*needsFileUpdate = bNeedsSessionXmlFileUpdateAfter;

		return ReadResult::ok;
	}

	// MARK: - Writer (Parameters.cpp:4830-4930)

	std::string serializeSession(const Session& session, const pugi::xml_document* previous)
	{
		pugi::xml_document document;
		NppXml::Document pXmlSessionDoc = &document;
		NppXml::createNewDeclaration(pXmlSessionDoc);
		NppXml::Element root = NppXml::createChildElement(pXmlSessionDoc, "NotepadPlus");

		if (root)
		{
			NppXml::Element sessionNode = NppXml::createChildElement(root, "Session");
			NppXml::setAttribute(sessionNode, "activeView", session._activeView);

			struct ViewElem {
				NppXml::Element viewNode;
				const std::vector<sessionFileInfo>* viewFiles = nullptr;
				size_t activeIndex = 0;
			};

			static constexpr int nbElem = 2;
			ViewElem viewElems[nbElem]{
				ViewElem{.viewNode = NppXml::createChildElement(sessionNode, "mainView"), .viewFiles = &session._mainViewFiles, .activeIndex = session._activeMainIndex},
				ViewElem{.viewNode = NppXml::createChildElement(sessionNode, "subView"), .viewFiles = &session._subViewFiles, .activeIndex = session._activeSubIndex}
			};

			for (size_t k = 0; k < nbElem; ++k)
			{
				NppXml::setAttribute(viewElems[k].viewNode, "activeIndex", viewElems[k].activeIndex);
				const std::vector<sessionFileInfo>& viewSessionFiles = *(viewElems[k].viewFiles);

				for (const auto& vsFile : viewSessionFiles)
				{
					NppXml::Element fileNameNode = NppXml::createChildElement(viewElems[k].viewNode, "File");

					NppXml::setAttribute(fileNameNode, "firstVisibleLine", static_cast<int64_t>(vsFile._firstVisibleLine));
					NppXml::setAttribute(fileNameNode, "xOffset", static_cast<int64_t>(vsFile._xOffset));
					NppXml::setAttribute(fileNameNode, "scrollWidth", static_cast<int64_t>(vsFile._scrollWidth));
					NppXml::setAttribute(fileNameNode, "startPos", static_cast<int64_t>(vsFile._startPos));
					NppXml::setAttribute(fileNameNode, "endPos", static_cast<int64_t>(vsFile._endPos));
					NppXml::setAttribute(fileNameNode, "selMode", static_cast<int64_t>(vsFile._selMode));
					NppXml::setAttribute(fileNameNode, "offset", static_cast<int64_t>(vsFile._offset));
					NppXml::setAttribute(fileNameNode, "wrapCount", static_cast<int64_t>(vsFile._wrapCount));
					NppXml::setAttribute(fileNameNode, "lang", wstring2string(vsFile._langName));
					NppXml::setAttribute(fileNameNode, "encoding", vsFile._encoding);
					setBoolAttribute(fileNameNode, "userReadOnly", (vsFile._isUserReadOnly && !vsFile._isMonitoring));
					NppXml::setAttribute(fileNameNode, "filename", wstring2string(vsFile._fileName));
					NppXml::setAttribute(fileNameNode, "backupFilePath", wstring2string(vsFile._backupFilePath));
					NppXml::setAttribute(fileNameNode, "originalFileLastModifTimestamp", static_cast<uint64_t>(vsFile._originalFileLastModifTimestamp.dwLowDateTime));
					NppXml::setAttribute(fileNameNode, "originalFileLastModifTimestampHigh", static_cast<uint64_t>(vsFile._originalFileLastModifTimestamp.dwHighDateTime));
					NppXml::setAttribute(fileNameNode, "tabColourId", vsFile._individualTabColour);
					setBoolAttribute(fileNameNode, "RTL", vsFile._isRTL);
					setBoolAttribute(fileNameNode, "tabPinned", vsFile._isPinned);

					// Save this info only when it's an untitled entry
					if (vsFile._isUntitledTabRenamed)
						NppXml::setAttribute(fileNameNode, "untitleTabRenamed", "yes");

					// docMap
					NppXml::setAttribute(fileNameNode, "mapFirstVisibleDisplayLine", static_cast<int64_t>(vsFile._mapPos._firstVisibleDisplayLine));
					NppXml::setAttribute(fileNameNode, "mapFirstVisibleDocLine", static_cast<int64_t>(vsFile._mapPos._firstVisibleDocLine));
					NppXml::setAttribute(fileNameNode, "mapLastVisibleDocLine", static_cast<int64_t>(vsFile._mapPos._lastVisibleDocLine));
					NppXml::setAttribute(fileNameNode, "mapNbLine", static_cast<int64_t>(vsFile._mapPos._nbLine));
					NppXml::setAttribute(fileNameNode, "mapHigherPos", static_cast<int64_t>(vsFile._mapPos._higherPos));
					NppXml::setAttribute(fileNameNode, "mapWidth", static_cast<int64_t>(vsFile._mapPos._width));
					NppXml::setAttribute(fileNameNode, "mapHeight", static_cast<int64_t>(vsFile._mapPos._height));
					NppXml::setAttribute(fileNameNode, "mapKByteInDoc", static_cast<int64_t>(vsFile._mapPos._KByteInDoc));
					NppXml::setAttribute(fileNameNode, "mapWrapIndentMode", static_cast<int64_t>(vsFile._mapPos._wrapIndentMode));
					setBoolAttribute(fileNameNode, "mapIsWrap", vsFile._mapPos._isWrap);

					for (const auto& markLine : vsFile._marks)
					{
						NppXml::Element markNode = NppXml::createChildElement(fileNameNode, "Mark");
						NppXml::setAttribute(markNode, "line", markLine);
					}

					for (const auto& foldLine : vsFile._foldStates)
					{
						NppXml::Element foldNode = NppXml::createChildElement(fileNameNode, "Fold");
						NppXml::setAttribute(foldNode, "line", foldLine);
					}
				}
			}

			if (session._includeFileBrowser)
			{
				// Node structure and naming corresponds to config.xml
				NppXml::Element fileBrowserRootNode = NppXml::createChildElement(sessionNode, "FileBrowser");
				NppXml::setAttribute(fileBrowserRootNode, "latestSelectedItem", wstring2string(session._fileBrowserSelectedItem));
				for (const auto& fbRootInfo : session._fileBrowserRoots)
				{
					NppXml::Element fileNameNode = NppXml::createChildElement(fileBrowserRootNode, "root");
					NppXml::setAttribute(fileNameNode, "foldername", wstring2string(fbRootInfo._root));

					// upstream Parameters.cpp:4917-4922 iterates the unordered_set directly. Its order
					// is not a file's order, so sorting keeps the output deterministic — which is what
					// makes a session diff cleanly. The only change in these lines.
					std::vector<std::wstring> expanded(fbRootInfo._expandedPaths.begin(), fbRootInfo._expandedPaths.end());
					std::sort(expanded.begin(), expanded.end());
					for (const auto& path : expanded)
					{
						NppXml::Element expNode = NppXml::createChildElement(fileNameNode, "expanded");
						NppXml::setAttribute(expNode, "path", wstring2string(path));
					}
				}
			}
		}

		// docs/spec/02-formats/session.md: unknown attributes and elements of the file being replaced
		// survive the rewrite (extension over upstream, which builds a fresh document).
		if (previous)
			mergeUnknowns(*previous, document);

		// upstream Parameters.cpp:4958: NppXml::saveFile(document, path) writes to the file; here the
		// bytes go back to the caller so EditorKit can do SES-WRITE-1's backup and verification.
		std::ostringstream output;
		document.save(output, "    ", pugi::format_indent | pugi::format_save_file_text);
		return output.str();
	}

	// MARK: - Atomic write

	bool writeSessionFile(const std::string& contents, const std::string& path, std::string* errorMessage)
	{
		// A sibling temporary file with an unpredictable name, created exclusively and without
		// following a link: a predictable `.tmp` next to the session could be a symlink planted by
		// another program, and O_TRUNC would truncate whatever it points at.
		mode_t mode = 0644;
		struct stat existing {};
		if (::stat(path.c_str(), &existing) == 0)
			mode = existing.st_mode & 0777;

		std::string temporary;
		int fd = -1;
		for (int attempt = 0; attempt < 16 && fd < 0; ++attempt)
		{
			uint64_t random = 0;
			arc4random_buf(&random, sizeof(random));
			char suffix[24];
			std::snprintf(suffix, sizeof(suffix), ".tmp.%016llx", static_cast<unsigned long long>(random));
			temporary = path + suffix;
			fd = ::open(temporary.c_str(),
				O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, mode);
			if (fd < 0 && errno != EEXIST)
				break;
		}
		if (fd < 0)
		{
			if (errorMessage)
				*errorMessage = std::string("open: ") + std::strerror(errno);
			return false;
		}

		size_t written = 0;
		while (written < contents.size())
		{
			const ssize_t count = ::write(fd, contents.data() + written, contents.size() - written);
			if (count <= 0)
			{
				if (errorMessage)
					*errorMessage = std::string("write: ") + std::strerror(errno);
				::close(fd);
				::unlink(temporary.c_str());
				return false;
			}
			written += static_cast<size_t>(count);
		}

		if (::fsync(fd) != 0)
		{
			if (errorMessage)
				*errorMessage = std::string("fsync: ") + std::strerror(errno);
			::close(fd);
			::unlink(temporary.c_str());
			return false;
		}
		if (::close(fd) != 0)
		{
			if (errorMessage)
				*errorMessage = std::string("close: ") + std::strerror(errno);
			::unlink(temporary.c_str());
			return false;
		}
		if (::rename(temporary.c_str(), path.c_str()) != 0)
		{
			if (errorMessage)
				*errorMessage = std::string("rename: ") + std::strerror(errno);
			::unlink(temporary.c_str());
			return false;
		}
		return true;
	}

	// MARK: - FILETIME

	static constexpr int64_t kSecondsFrom1601To1970 = 11644473600LL;
	static constexpr int64_t kTicksPerSecond = 10000000LL;

	FileTimeResult ticksFromUnixSeconds(int64_t seconds, int64_t nanoseconds, uint64_t* ticks)
	{
		int64_t shifted = 0;
		if (__builtin_add_overflow(seconds, kSecondsFrom1601To1970, &shifted))
			return FileTimeResult::outOfRange;
		if (shifted < 0)
			return FileTimeResult::beforeEpoch;
		int64_t whole = 0;
		if (__builtin_mul_overflow(shifted, kTicksPerSecond, &whole))
			return FileTimeResult::outOfRange;
		int64_t remainder = 0;
		if (__builtin_add_overflow(whole, nanoseconds / 100, &remainder) || remainder < 0)
			return FileTimeResult::outOfRange;
		if (ticks)
			*ticks = static_cast<uint64_t>(remainder);
		return FileTimeResult::ok;
	}

	FileTimeResult unixTimeFromTicks(uint64_t ticks, int64_t* seconds, int64_t* nanoseconds)
	{
		// FILETIME is unsigned, but a second count is signed: a value with the high bit set names no
		// date this side of the year 30 828 and is refused rather than wrapped negative.
		if (ticks > static_cast<uint64_t>(INT64_MAX))
			return FileTimeResult::outOfRange;
		// Every tick count up to INT64_MAX names an instant at or after 1601-01-01 UTC: the count is
		// already measured from it, so there is no lower bound to check here.
		const int64_t value = static_cast<int64_t>(ticks);
		const int64_t secondCount = value / kTicksPerSecond;
		if (seconds)
			*seconds = secondCount - kSecondsFrom1601To1970;
		if (nanoseconds)
			*nanoseconds = (value % kTicksPerSecond) * 100;
		return FileTimeResult::ok;
	}
}
