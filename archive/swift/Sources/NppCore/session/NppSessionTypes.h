/* Notepad++ v8.9.9's session types, extracted for Tessera (ADR 0007).
 *
 * This is Parameters.h:86-171 copied as written. It is an extract, not a re-implementation: the
 * member names, order, defaults and constructors are upstream's, so the reader and writer bodies in
 * NppSession.cpp can be copied too. The one addition is FILETIME, which Windows' <windows.h> supplies
 * upstream: compat/windows.h deliberately carries only the names the vendored encoding files use, so
 * the two-DWORD layout is declared here instead, with the same fields and the same 100 ns unit
 * (100 ns intervals since 1601-01-01 UTC).
 */

#ifndef TESSERA_NPPCORE_SESSION_TYPES_H
#define TESSERA_NPPCORE_SESSION_TYPES_H

#include "windows.h"  // compat: DWORD, as <windows.h> supplies it upstream

#include <cstdint>
#include <string>
#include <unordered_set>
#include <vector>

// upstream Parameters.h:86: FILETIME arrives with <windows.h>; same layout and same unit here.
struct FILETIME
{
	DWORD dwLowDateTime = 0;
	DWORD dwHighDateTime = 0;
};

// Parameters.h:87-96
struct Position
{
	intptr_t _firstVisibleLine = 0;
	intptr_t _startPos = 0;
	intptr_t _endPos = 0;
	intptr_t _xOffset = 0;
	intptr_t _selMode = 0;
	intptr_t _scrollWidth = 1;
	intptr_t _offset = 0;
	intptr_t _wrapCount = 0;
};

// Parameters.h:99-120
struct MapPosition
{
private:
	static constexpr intptr_t _maxPeekLenInKB = 512; // 512 KB
public:
	intptr_t _firstVisibleDisplayLine = -1;

	intptr_t _firstVisibleDocLine = -1; // map
	intptr_t _lastVisibleDocLine = -1;  // map
	intptr_t _nbLine = -1;              // map
	intptr_t _higherPos = -1;           // map
	intptr_t _width = -1;
	intptr_t _height = -1;
	intptr_t _wrapIndentMode = -1;

	intptr_t _KByteInDoc = _maxPeekLenInKB;

	bool _isWrap = false;
	bool isValid() const { return (_firstVisibleDisplayLine != -1); }
	bool canScroll() const { return (_KByteInDoc < _maxPeekLenInKB); }
	static constexpr intptr_t getMaxPeekLenInKB() { return _maxPeekLenInKB; }
};

// Parameters.h:123-151
struct sessionFileInfo : public Position
{
	sessionFileInfo(const wchar_t* fn, const wchar_t* ln, int encoding, bool userReadOnly, bool isPinned, bool isUntitleTabRenamed, const Position& pos, const wchar_t* backupFilePath, FILETIME originalFileLastModifTimestamp, const MapPosition& mapPos) noexcept
		: Position(pos), _fileName(fn ? fn : L""), _langName(ln ? ln : L"")
		, _encoding(encoding), _isUserReadOnly(userReadOnly), _isPinned(isPinned)
		, _isUntitledTabRenamed(isUntitleTabRenamed), _backupFilePath(backupFilePath ? backupFilePath : L"")
		, _originalFileLastModifTimestamp(originalFileLastModifTimestamp), _mapPos(mapPos)
	{}

	explicit sessionFileInfo(const std::wstring& fn) noexcept : _fileName(fn) {}

	std::wstring _fileName;
	std::wstring _langName;
	std::vector<size_t> _marks;
	std::vector<size_t> _foldStates;
	int	_encoding = -1;
	bool _isUserReadOnly = false;
	bool _isMonitoring = false;
	int _individualTabColour = -1;
	bool _isRTL = false;
	bool _isPinned = false;
	bool _isUntitledTabRenamed = false;
	std::wstring _backupFilePath;
	FILETIME _originalFileLastModifTimestamp {};

	MapPosition _mapPos;
};

// Parameters.h:153-160
struct FileBrowserRootsInfo
{
	std::wstring _root;
	std::unordered_set<std::wstring> _expandedPaths;

	FileBrowserRootsInfo(const std::wstring& root) : _root(root) {}
};

// Parameters.h:162-174
struct Session
{
	size_t nbMainFiles() const { return _mainViewFiles.size(); }
	size_t nbSubFiles() const { return _subViewFiles.size(); }
	size_t _activeView = 0;
	size_t _activeMainIndex = 0;
	size_t _activeSubIndex = 0;
	bool _includeFileBrowser = false;
	std::wstring _fileBrowserSelectedItem;
	std::vector<sessionFileInfo> _mainViewFiles;
	std::vector<sessionFileInfo> _subViewFiles;
	std::vector<FileBrowserRootsInfo> _fileBrowserRoots;
};

#endif
