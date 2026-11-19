//! Tools › MD5 / SHA-1 / SHA-256 / SHA-512 (docs/spec/09-macros-run-tools.md, HASH-1): digests as
//! Notepad++ v8.9.9 computes and prints them, lowercase hex (`MISC/md5/md5.h:330`,
//! `NppCommands.cpp:3720-3721`).

use std::io::{self, Read};

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

enum Hasher {
    Md5(Md5),
    Sha1(Sha1),
    Sha256(Sha256),
    Sha512(Sha512),
}

impl Hasher {
    fn new(algorithm: Algorithm) -> Self {
        match algorithm {
            Algorithm::Md5 => Hasher::Md5(Md5::new()),
            Algorithm::Sha1 => Hasher::Sha1(Sha1::new()),
            Algorithm::Sha256 => Hasher::Sha256(Sha256::new()),
            Algorithm::Sha512 => Hasher::Sha512(Sha512::new()),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Hasher::Md5(h) => h.update(bytes),
            Hasher::Sha1(h) => h.update(bytes),
            Hasher::Sha256(h) => h.update(bytes),
            Hasher::Sha512(h) => h.update(bytes),
        }
    }

    fn hex(self) -> String {
        let bytes = match self {
            Hasher::Md5(h) => h.finalize().to_vec(),
            Hasher::Sha1(h) => h.finalize().to_vec(),
            Hasher::Sha256(h) => h.finalize().to_vec(),
            Hasher::Sha512(h) => h.finalize().to_vec(),
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// The digest of `bytes`, lowercase hex.
pub fn digest(algorithm: Algorithm, bytes: &[u8]) -> String {
    let mut hasher = Hasher::new(algorithm);
    hasher.update(bytes);
    hasher.hex()
}

/// "Generate from selection into clipboard" (`NppCommands.cpp:3598-3620` for MD5, `3677-3730`
/// for SHA): only with exactly one selection that is not empty. The digest covers the
/// selection's bytes as Scintilla holds them (UTF-8 for a Unicode document, else its code page),
/// up to the first NUL,
/// since Notepad++ hands `SCI_GETSELTEXT`'s buffer to `strlen`. `None` means nothing is copied.
pub fn selection_digest(algorithm: Algorithm, selections: &[&[u8]]) -> Option<String> {
    let [selection] = selections else {
        return None;
    };
    if selection.is_empty() {
        return None;
    }
    let end = selection
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(selection.len());
    Some(digest(algorithm, &selection[..end]))
}

/// "Generate…" with "each line" on (`HashFromTextDlg::generateHashPerLine`, `md5Dlgs.cpp:422-510`):
/// `std::getline` splits the dialog's text on LF, a CR ending a line is dropped, and each line's
/// UTF-8 bytes give one digest and a CR LF. An empty line, or one that was only CR, gives a bare
/// CR LF rather than the digest of nothing (436-451). Empty text gives an empty result.
pub fn per_line_digests(algorithm: Algorithm, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut result = String::new();
    for line in body.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            result.push_str(&digest(algorithm, line.as_bytes()));
        }
        result.push_str("\r\n");
    }
    result
}

/// "Generate..." with "each line" off (`HashFromTextDlg::generateHash`, `md5Dlgs.cpp:359-420`): the
/// digest of the dialog's text as UTF-8 up to its first NUL (`strlen`, 377-400). The text comes
/// from a Windows multi-line edit control, whose lines end in CR LF, so each break counts as CR LF
/// here too. Empty text gives an empty result (416-419).
pub fn text_digest(algorithm: Algorithm, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let text = text.split('\0').next().unwrap_or_default();
    let mut bytes = Vec::with_capacity(text.len());
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            bytes.extend_from_slice(b"\r\n");
        }
        bytes.extend_from_slice(line.strip_suffix('\r').unwrap_or(line).as_bytes());
    }
    digest(algorithm, &bytes)
}

/// "Generate from files..." (`HashFromFilesDlg::run_dlgProc`, `md5Dlgs.cpp:122-208`): for each
/// chosen file in order, its full path on one list and `<digest>  <file name>` on the other, each
/// line ending in CR LF. `files` pairs a path with its digest, `None` when it could not be read:
/// an unreadable file is skipped for MD5 (`digestFile` returns null, 138-151) but ends the whole
/// run for the SHA digests (`return FALSE`, 156-158), which then show nothing, as when nothing
/// was read (203-206).
pub fn files_listing(
    algorithm: Algorithm,
    files: &[(&str, Option<String>)],
) -> Option<(String, String)> {
    let mut paths = String::new();
    let mut results = String::new();
    for (path, digest) in files {
        let Some(digest) = digest else {
            if algorithm == Algorithm::Md5 {
                continue;
            }
            return None;
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        paths.push_str(path);
        paths.push_str("\r\n");
        results.push_str(digest);
        results.push_str("  ");
        results.push_str(name);
        results.push_str("\r\n");
    }
    (!paths.is_empty()).then_some((paths, results))
}

/// "Generate from files": the digest of everything `reader` yields, read in 64 KiB chunks so a
/// large file is never held whole (Notepad++ reads MD5 files 1 KiB at a time,
/// `MISC/md5/md5.h:344-367`, and SHA files whole, `md5Dlgs.cpp:173`).
pub fn reader_digest(algorithm: Algorithm, mut reader: impl Read) -> io::Result<String> {
    let mut hasher = Hasher::new(algorithm);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(hasher.hex()),
            Ok(n) => hasher.update(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whole text: breaks hash as CR LF and the text stops at a NUL; empty gives nothing.
    #[test]
    fn text_digest_hashes_crlf_text_up_to_a_nul() {
        assert_eq!(
            text_digest(Algorithm::Md5, "abc"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            text_digest(Algorithm::Sha1, "a\nb"),
            digest(Algorithm::Sha1, b"a\r\nb")
        );
        assert_eq!(
            text_digest(Algorithm::Sha256, "ab\0cd"),
            digest(Algorithm::Sha256, b"ab")
        );
        assert_eq!(text_digest(Algorithm::Sha512, ""), "");
    }

    /// Paths on one list, `<digest>  <name>` on the other; an unreadable file is skipped for
    /// MD5 and ends a SHA run.
    #[test]
    fn files_listing_follows_hash_from_files_dlg() {
        let files = [
            ("/tmp/a.txt", Some("d1".to_string())),
            ("/tmp/gone", None),
            ("/x/b", Some("d2".to_string())),
        ];
        assert_eq!(
            files_listing(Algorithm::Md5, &files),
            Some((
                "/tmp/a.txt\r\n/x/b\r\n".to_string(),
                "d1  a.txt\r\nd2  b\r\n".to_string()
            ))
        );
        assert_eq!(files_listing(Algorithm::Sha256, &files), None);
        assert_eq!(files_listing(Algorithm::Md5, &[("/tmp/gone", None)]), None);
    }

    /// RFC 1321 appendix A.5 (MD5), FIPS 180-2 appendices A-C and B (SHA-1, SHA-256, SHA-512).
    #[test]
    fn digests_match_vectors() {
        let cases: [(Algorithm, &[u8], &str); 9] = [
            (Algorithm::Md5, b"", "d41d8cd98f00b204e9800998ecf8427e"),
            (Algorithm::Md5, b"abc", "900150983cd24fb0d6963f7d28e17f72"),
            (
                Algorithm::Md5,
                b"message digest",
                "f96b697d7cb7938d525a2f31aaf161d0",
            ),
            (
                Algorithm::Sha1,
                b"abc",
                "a9993e364706816aba3e25717850c26c9cd0d89d",
            ),
            (
                Algorithm::Sha1,
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
            ),
            (
                Algorithm::Sha256,
                b"",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                Algorithm::Sha256,
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                Algorithm::Sha512,
                b"",
                "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
                 47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e",
            ),
            (
                Algorithm::Sha512,
                b"abc",
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                 2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
        ];
        for (algorithm, input, expected) in cases {
            assert_eq!(
                digest(algorithm, input),
                expected,
                "{algorithm:?} {input:?}"
            );
        }
    }

    #[test]
    fn selection_hash_uses_document_bytes_and_stops_at_nul() {
        // "é" in a Windows-1252 document is the single byte E9, not UTF-8's C3 A9.
        assert_eq!(
            selection_digest(Algorithm::Md5, &[&[0xE9]]),
            Some(digest(Algorithm::Md5, &[0xE9]))
        );
        assert_ne!(
            selection_digest(Algorithm::Md5, &[&[0xE9]]),
            Some(digest(Algorithm::Md5, "é".as_bytes()))
        );
        // strlen stops at the first NUL.
        assert_eq!(
            selection_digest(Algorithm::Sha256, &[b"abc\0def"]),
            Some(digest(Algorithm::Sha256, b"abc"))
        );
        // A selection that starts with NUL is not empty: it copies the digest of nothing.
        assert_eq!(
            selection_digest(Algorithm::Sha1, &[b"\0abc"]),
            Some(digest(Algorithm::Sha1, b""))
        );
        // Empty, none, or several selections: nothing is copied.
        assert_eq!(selection_digest(Algorithm::Sha512, &[b""]), None);
        assert_eq!(selection_digest(Algorithm::Sha512, &[]), None);
        assert_eq!(selection_digest(Algorithm::Md5, &[b"a", b"b"]), None);
    }

    /// `md5Dlgs.cpp:436-451` by hand: getline yields "a", "", "b" for "a\n\nb", and the empty
    /// line is a blank CR LF row. A trailing LF adds no line; a CR-only line is blank too.
    #[test]
    fn per_line_hash_leaves_empty_lines_blank() {
        let md5 = |s: &str| digest(Algorithm::Md5, s.as_bytes());
        let expected = format!("{}\r\n\r\n{}\r\n", md5("a"), md5("b"));
        assert_eq!(per_line_digests(Algorithm::Md5, "a\n\nb"), expected);
        assert_eq!(per_line_digests(Algorithm::Md5, "a\r\n\r\nb\n"), expected);
        assert_eq!(per_line_digests(Algorithm::Md5, "\n"), "\r\n");
        assert_eq!(per_line_digests(Algorithm::Md5, ""), "");
        assert_eq!(
            per_line_digests(Algorithm::Sha1, "é"),
            format!("{}\r\n", digest(Algorithm::Sha1, "é".as_bytes()))
        );
    }

    /// A reader that hands out at most 7 bytes per call, a million `a`s in all.
    struct Trickle(usize);

    impl Read for Trickle {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let n = self.0.min(7).min(buffer.len());
            buffer[..n].fill(b'a');
            self.0 -= n;
            Ok(n)
        }
    }

    /// FIPS 180-2 and RFC 1321's test suite: one million `a`s.
    #[test]
    fn file_hash_streams() {
        let cases = [
            (Algorithm::Md5, "7707d6ae4e027c70eea2a935c2296f21"),
            (Algorithm::Sha1, "34aa973cd4c4daa4f61eeb2bdbad27316534016f"),
            (
                Algorithm::Sha256,
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
            ),
            (
                Algorithm::Sha512,
                "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973eb\
                 de0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b",
            ),
        ];
        for (algorithm, expected) in cases {
            assert_eq!(
                reader_digest(algorithm, Trickle(1_000_000)).expect("reads"),
                expected
            );
        }
        // A read error is returned, not hashed over.
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("disk"))
            }
        }
        assert!(reader_digest(Algorithm::Md5, Broken).is_err());
    }
}
