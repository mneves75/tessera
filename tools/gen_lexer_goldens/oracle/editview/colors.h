/* Notepad++ v8.9.9's named colours, extracted for Tessera (ADR 0009).
 *
 * ScintillaComponent/colors.h:19-59 copied as written. RGB and COLORREF come from compat/windows.h,
 * with Win32's layout (blue in the high byte), so every value is the one Notepad++ sends.
 */

#pragma once

#include "windows.h"  // compat: RGB, COLORREF

// colors.h:19-59

const COLORREF red			            = RGB(0xFF,    0,    0);
const COLORREF darkRed                  = RGB(0x80,    0,    0);
const COLORREF offWhite		            = RGB(0xFF, 0xFB, 0xF0);
const COLORREF darkGreen	            = RGB(0,    0x80,    0);
const COLORREF liteGreen	            = RGB(0,    0xFF,    0);
const COLORREF blueGreen	            = RGB(0,    0x80, 0x80);
const COLORREF liteRed					= RGB(0xFF, 0xAA, 0xAA);
const COLORREF liteBlueGreen			= RGB(0xAA, 0xFF, 0xC8);

const COLORREF liteBlue		            = RGB(0xA6, 0xCA, 0xF0);
const COLORREF veryLiteBlue             = RGB(0xC4, 0xF9, 0xFD);
const COLORREF extremeLiteBlue          = RGB(0xF2, 0xF4, 0xFF);

const COLORREF darkBlue  	            = RGB(0,       0, 0x80);
const COLORREF blue      	            = RGB(0,       0, 0xFF);
const COLORREF black     	            = RGB(0,       0,    0);
const COLORREF white     	            = RGB(0xFF, 0xFF, 0xFF);
const COLORREF darkGrey      	        = RGB(64,     64,   64);
const COLORREF grey      	            = RGB(128,   128,  128);
const COLORREF liteGrey  	            = RGB(192,   192,  192);
const COLORREF veryLiteGrey  	        = RGB(224,   224,  224);
const COLORREF brown     	            = RGB(128,    64,    0);
const COLORREF darkYellow				= RGB(0xFF, 0xC0,    0);
const COLORREF yellow    	            = RGB(0xFF, 0xFF,    0);
const COLORREF lightYellow				= RGB(0xFF, 0xFF, 0xD5);
const COLORREF cyan      	            = RGB(0,    0xFF, 0xFF);
const COLORREF orange		            = RGB(0xFF, 0x80, 0x00);
const COLORREF purple		            = RGB(0x80, 0x00, 0xFF);
const COLORREF deepPurple	            = RGB(0x87, 0x13, 0x97);

const COLORREF extremeLitePurple        = RGB(0xF8, 0xE8, 0xFF);
const COLORREF veryLitePurple           = RGB(0xE7, 0xD8, 0xE9);
const COLORREF liteBerge				= RGB(0xFE, 0xFC, 0xF5);
const COLORREF berge					= RGB(0xFD, 0xF8, 0xE3);


// Change History default colours. Modified uses existing orange colour
const COLORREF midGreen                 = RGB(0,    0xA0,    0); // saved
const COLORREF darkCyan                 = RGB(0x40, 0xA0, 0xBF); // revert origin
const COLORREF yellowGreen              = RGB(0xA0, 0xC0,    0); // revert modified
