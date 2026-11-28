//! A scanner that flags text likely to hold a secret, so a note can be excluded from a run.

/// The kind of secret a finding looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SecretKind {
    AnthropicKey,
    OpenAiKey,
    AwsAccessKey,
    GithubToken,
    PrivateKey,
    Jwt,
    Password,
}

/// One likely secret, by kind and 1-based line. The secret itself is never copied out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SecretFinding {
    pub kind: SecretKind,
    pub line: usize,
}

/// Every line of `text` that looks like it holds a secret, at most one finding per kind and line.
pub fn scan_secrets(text: &str) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut kinds = scan_line(line);
        kinds.sort();
        kinds.dedup();
        findings.extend(kinds.into_iter().map(|kind| SecretFinding {
            kind,
            line: index + 1,
        }));
    }
    findings
}

fn key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn scan_line(line: &str) -> Vec<SecretKind> {
    let bytes = line.as_bytes();
    let mut kinds = Vec::new();
    for at in starts(line, "sk-") {
        let (kind, body) = if bytes[at..].starts_with(b"sk-ant-") {
            (SecretKind::AnthropicKey, at + 7)
        } else {
            (SecretKind::OpenAiKey, at + 3)
        };
        if run(bytes, body, key_char) >= 20 {
            kinds.push(kind);
        }
    }
    for at in starts(line, "AKIA") {
        let body = at + 4;
        let upper = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
        if run(bytes, body, upper) == 16 && !bytes.get(body + 16).is_some_and(|b| key_char(*b)) {
            kinds.push(SecretKind::AwsAccessKey);
        }
    }
    for at in starts(line, "ghp_") {
        if run(bytes, at + 4, |b| b.is_ascii_alphanumeric()) >= 30 {
            kinds.push(SecretKind::GithubToken);
        }
    }
    for at in starts(line, "github_pat_") {
        if run(bytes, at + 11, |b| b.is_ascii_alphanumeric() || b == b'_') >= 22 {
            kinds.push(SecretKind::GithubToken);
        }
    }
    if line
        .find("-----BEGIN ")
        .is_some_and(|at| line[at..].contains("PRIVATE KEY-----"))
    {
        kinds.push(SecretKind::PrivateKey);
    }
    if starts(line, "eyJ").any(|at| is_jwt(bytes, at)) {
        kinds.push(SecretKind::Jwt);
    }
    // ASCII lowering keeps byte offsets, so offsets into `lower` are offsets into `line`.
    let lower = line.to_ascii_lowercase();
    if ["password", "senha"]
        .iter()
        .any(|word| starts(&lower, word).any(|at| has_value(&lower.as_bytes()[at + word.len()..])))
    {
        kinds.push(SecretKind::Password);
    }
    kinds
}

/// Byte offsets where `needle` starts a word: not right after a letter, digit, `_` or `-`.
fn starts<'a>(haystack: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    haystack.match_indices(needle).filter_map(move |(at, _)| {
        let before = at.checked_sub(1).map(|before| haystack.as_bytes()[before]);
        (!before.is_some_and(key_char)).then_some(at)
    })
}

/// How many bytes from `from` satisfy `accept`.
fn run(bytes: &[u8], from: usize, accept: impl Fn(u8) -> bool) -> usize {
    bytes
        .get(from..)
        .map_or(0, |rest| rest.iter().take_while(|&&b| accept(b)).count())
}

/// Three base64url segments joined by dots, the first two JSON objects (`eyJ` is `{"`).
fn is_jwt(bytes: &[u8], at: usize) -> bool {
    let header = run(bytes, at, key_char);
    if header < 10 || bytes.get(at + header) != Some(&b'.') {
        return false;
    }
    let payload_at = at + header + 1;
    let payload = run(bytes, payload_at, key_char);
    payload >= 10
        && bytes[payload_at..].starts_with(b"eyJ")
        && bytes.get(payload_at + payload) == Some(&b'.')
        && run(bytes, payload_at + payload + 1, key_char) >= 10
}

/// After a `password`/`senha` keyword: optional quotes and spaces, `:` or `=`, then a value of at
/// least three characters.
fn has_value(rest: &[u8]) -> bool {
    let filler = |b: &u8| matches!(b, b' ' | b'\t' | b'"' | b'\'');
    let gap = rest.iter().take_while(|b| filler(b)).count();
    if !matches!(rest.get(gap), Some(b':' | b'=')) {
        return false;
    }
    let value = &rest[gap + 1..];
    let lead = value.iter().take_while(|b| filler(b)).count();
    value[lead..]
        .iter()
        .take_while(|b| !b.is_ascii_whitespace())
        .count()
        >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<SecretKind> {
        scan_secrets(text).into_iter().map(|f| f.kind).collect()
    }

    /// Synthetic keys are assembled from fragments, so no key-shaped literal sits in the source.
    fn synthetic(parts: &[&str]) -> String {
        parts.concat()
    }

    #[test]
    fn flags_synthetic_keys() {
        let header = synthetic(&["eyJhbGciOi", "JIUzI1NiJ9"]);
        let payload = synthetic(&["eyJzdWIiOi", "IxMjM0NTYifQ"]);
        let cases = [
            (
                synthetic(&["chave: sk-", "ant-api03-", "AAAAbbbbCCCCddddEEEEffff0000"]),
                SecretKind::AnthropicKey,
            ),
            (
                synthetic(&["OPENAI=sk-", "proj-0123456789abcdefABCDEF"]),
                SecretKind::OpenAiKey,
            ),
            (
                synthetic(&["aws AKIA", "ABCDEFGHIJKLMNOP aqui"]),
                SecretKind::AwsAccessKey,
            ),
            (
                synthetic(&["ghp_", "0123456789abcdefghijABCDEFGHIJ012345"]),
                SecretKind::GithubToken,
            ),
            (
                synthetic(&["github_pat_", "11ABCDEFG0123456789_abcdefghijklmnop"]),
                SecretKind::GithubToken,
            ),
            (
                synthetic(&["-----BEGIN RSA PRIVATE", " KEY-----"]),
                SecretKind::PrivateKey,
            ),
            (
                synthetic(&["-----BEGIN OPENSSH PRIVATE", " KEY-----"]),
                SecretKind::PrivateKey,
            ),
            (
                synthetic(&["Bearer ", &header, ".", &payload, ".dGVzdHNpZ25hdHVyZQ"]),
                SecretKind::Jwt,
            ),
            (synthetic(&["password", ": hunter22"]), SecretKind::Password),
            (
                synthetic(&["Senha", " = minhaSenha123"]),
                SecretKind::Password,
            ),
            (
                synthetic(&["\"password\"", ": \"abc123\""]),
                SecretKind::Password,
            ),
        ];
        for (text, kind) in cases {
            assert_eq!(kinds(&text), vec![kind], "{text}");
        }
    }

    #[test]
    fn reports_lines_not_secrets() {
        let text = synthetic(&["nada\noutra linha\nsenha", ": correto-cavalo"]);
        assert_eq!(
            scan_secrets(&text),
            vec![SecretFinding {
                kind: SecretKind::Password,
                line: 3
            }]
        );
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "Comprei um token de ônibus na estação.",
            "token de ônibus: R$ 4,40",
            "a task-sk-like word and desk-0123456789012345678901234",
            "sk- short",
            "AKIA too short",
            "BEGIN PUBLIC KEY",
            "esqueci a senha do wifi",
            "password reset link sent",
            "senha:",
            "eyJ não é um token",
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }
}
