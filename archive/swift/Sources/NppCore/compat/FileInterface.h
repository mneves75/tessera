/* Minimal FileInterface.h for NppCore: Utf8_16.cpp's file writer, on POSIX.
 *
 * Utf8_16.h holds a std::unique_ptr<Win32_IO_File> and Utf8_16.cpp calls five members of it:
 * the (wchar_t*) constructor, isOpened(), write(), close() and getLastErrorCode(). Windows
 * creates the file through CreateFileW with GENERIC_READ|GENERIC_WRITE and FILE_SHARE_READ|WRITE,
 * which for a writer means "create or truncate, then overwrite from the start"; fopen "wb" does the
 * same, so the byte stream Utf8_16 writes is identical.
 *
 * Tessera does not save through this class: NppCore's façade produces the bytes Notepad++ would
 * write and EditorKit replaces the file atomically (05-encodings.md, ENC-SAVE-1). The class is
 * implemented because the vendored Utf8_16.cpp must link, and because a direct write needs it.
 *
 * Paths: wchar_t is UTF-32 on macOS, so the constructor converts to UTF-8 before fopen.
 */

#pragma once

#include "windows.h"

#include <cerrno>
#include <cstdio>
#include <string>

class Win32_IO_File final
{
public:
	explicit Win32_IO_File(const wchar_t *fname)
	{
		const std::string path = utf8FromWide(fname);
		_hFile = std::fopen(path.c_str(), "wb");
		_dwErrorCode = _hFile ? NO_ERROR : static_cast<DWORD>(errno);
	}

	Win32_IO_File() = delete;
	Win32_IO_File(const Win32_IO_File&) = delete;
	Win32_IO_File& operator=(const Win32_IO_File&) = delete;

	~Win32_IO_File()
	{
		close();
	}

	bool isOpened() const
	{
		return _hFile != nullptr;
	}

	void close()
	{
		if (_hFile)
		{
			if (std::fclose(_hFile) != 0)
				_dwErrorCode = static_cast<DWORD>(errno);
			_hFile = nullptr;
		}
	}

	bool write(const void *wbuf, size_t buf_size)
	{
		if (!_hFile)
			return false;
		const size_t written = std::fwrite(wbuf, 1, buf_size, _hFile);
		if (written != buf_size)
		{
			_dwErrorCode = static_cast<DWORD>(errno);
			return false;
		}
		return true;
	}

	DWORD getLastErrorCode() const
	{
		return _dwErrorCode;
	}

private:
	/* Windows' wchar_t is UTF-16; macOS' is UTF-32, so surrogate pairs are recombined here. */
	static std::string utf8FromWide(const wchar_t *wide)
	{
		std::string out;
		for (const wchar_t *cursor = wide; *cursor; ++cursor)
		{
			std::uint32_t code = static_cast<std::uint32_t>(*cursor);
			if (code >= 0xD800 && code < 0xDC00 && cursor[1] >= 0xDC00 && cursor[1] < 0xE000)
			{
				code = 0x10000 + ((code - 0xD800) << 10) + (static_cast<std::uint32_t>(cursor[1]) - 0xDC00);
				++cursor;
			}
			if (code < 0x80)
			{
				out.push_back(static_cast<char>(code));
			}
			else if (code < 0x800)
			{
				out.push_back(static_cast<char>(0xC0 | (code >> 6)));
				out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
			}
			else if (code < 0x10000)
			{
				out.push_back(static_cast<char>(0xE0 | (code >> 12)));
				out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
				out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
			}
			else
			{
				out.push_back(static_cast<char>(0xF0 | (code >> 18)));
				out.push_back(static_cast<char>(0x80 | ((code >> 12) & 0x3F)));
				out.push_back(static_cast<char>(0x80 | ((code >> 6) & 0x3F)));
				out.push_back(static_cast<char>(0x80 | (code & 0x3F)));
			}
		}
		return out;
	}

	std::FILE *_hFile{nullptr};
	DWORD _dwErrorCode{NO_ERROR};
};
