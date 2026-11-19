// Stand-in for Scintilla's CharClassify.h: the wrapper names CharClassify only in the
// CreateRegexSearch signature (BoostRegExSearch.cxx:233). See Document.h.
#pragma once

namespace Scintilla::Internal {
class CharClassify;
}
