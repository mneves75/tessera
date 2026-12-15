#ifndef BOOSTREGEXSEARCH_H
#define BOOSTREGEXSEARCH_H

#define SCFIND_REGEXP_DOTMATCHESNL			   0x10000000
#define SCFIND_REGEXP_EMPTYMATCH_MASK          0xE0000000
#define SCFIND_REGEXP_EMPTYMATCH_NONE          0x00000000
#define SCFIND_REGEXP_EMPTYMATCH_NOTAFTERMATCH 0x20000000
#define SCFIND_REGEXP_EMPTYMATCH_ALL           0x40000000
#define SCFIND_REGEXP_EMPTYMATCH_ALLOWATSTART  0x80000000
#define SCFIND_REGEXP_SKIPCRLFASONE			   0x08000000

#ifdef SCI_OWNREGEX
#include <cstddef>
#include <string>
// Tessera: per thread, as BoostRegExSearch.cxx defines it.
extern thread_local std::string g_exceptionMessage;
extern thread_local bool g_limitSubstitutionBytes;
extern thread_local size_t g_maxSubstitutionBytes;
extern thread_local bool g_substitutionLimitHit;
#endif

#endif