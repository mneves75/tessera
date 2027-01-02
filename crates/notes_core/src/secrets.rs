/// The kind of a likely secret. A finding never carries the secret itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// `sk-…` and `sk-ant-…` model API keys.
    ApiKey,
    /// `AKIA…` and `ASIA…` access key ids.
    AwsAccessKey,
    /// `ghp_…`, `gho_…`, `ghu_…`, `ghs_…`, `ghr_…` and `github_pat_…`.
    GitHubToken,
    /// A PEM `-----BEGIN … PRIVATE KEY-----` header.
    PrivateKey,
    /// Three base64url segments, the first two JSON (`eyJ…`).
    Jwt,
    /// `password: <value>`, `senha = <value>` and the like, with a single-word value.
    Credential,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecretFinding {
    pub kind: SecretKind,
    /// 1-based.
    pub line: usize,
}

const CREDENTIAL_WORDS: [&str; 8] = [
    "password", "passwd", "senha", "secret", "token", "api_key", "apikey", "api-key",
];
const GITHUB_PREFIXES: [&str; 5] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"];
/// A credential value shorter than this reads as prose or a placeholder.
const MIN_CREDENTIAL_VALUE: usize = 6;

fn kind_bit(kind: SecretKind) -> u8 {
    match kind {
        SecretKind::ApiKey => 1 << 0,
        SecretKind::AwsAccessKey => 1 << 1,
        SecretKind::GitHubToken => 1 << 2,
        SecretKind::PrivateKey => 1 << 3,
        SecretKind::Jwt => 1 << 4,
        SecretKind::Credential => 1 << 5,
    }
}

/// The likely secrets in `text`, at most one finding of each kind per line.
pub fn scan_secrets(text: &str) -> Vec<SecretFinding> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut seen = 0u8;
        let mut record = |kind: SecretKind| {
            let bit = kind_bit(kind);
            if seen & bit == 0 {
                seen |= bit;
                found.push(SecretFinding {
                    kind,
                    line: index + 1,
                });
            }
        };
        for word in
            line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        {
            if let Some(kind) = token_kind(word.trim_matches('.')) {
                record(kind);
            }
        }
        if line.contains("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            record(SecretKind::PrivateKey);
        }
        if has_credential(line) {
            record(SecretKind::Credential);
        }
    }
    found
}

fn token_kind(word: &str) -> Option<SecretKind> {
    let key_chars = |rest: &str, min: usize| {
        rest.len() >= min
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    if let Some(rest) = word
        .strip_prefix("sk-ant-")
        .or_else(|| word.strip_prefix("sk-"))
        && key_chars(rest, 20)
        && rest.contains(|c: char| c.is_ascii_digit())
        && rest.contains(|c: char| c.is_ascii_alphabetic())
    {
        return Some(SecretKind::ApiKey);
    }
    if word.len() == 20
        && (word.starts_with("AKIA") || word.starts_with("ASIA"))
        && word[4..]
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Some(SecretKind::AwsAccessKey);
    }
    let github = GITHUB_PREFIXES.iter().any(|prefix| {
        word.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() >= 36 && rest.chars().all(|c| c.is_ascii_alphanumeric()))
    }) || word
        .strip_prefix("github_pat_")
        .is_some_and(|rest| key_chars(rest, 22));
    if github {
        return Some(SecretKind::GitHubToken);
    }
    if word.starts_with("eyJ") {
        let mut parts = word.split('.');
        if let (Some(p0), Some(p1), Some(p2), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && p1.starts_with("eyJ")
            && key_chars(p0, 10)
            && key_chars(p1, 10)
            && key_chars(p2, 10)
        {
            return Some(SecretKind::Jwt);
        }
    }
    None
}

/// A credential word, then `:` or `=`, then the rest of the line as one word of at least
/// [`MIN_CREDENTIAL_VALUE`] characters. "a senha do wi-fi está no papel" has no separator, and
/// "senha: está no papel" has a value with spaces: neither is flagged.
fn has_credential(line: &str) -> bool {
    if !line.as_bytes().iter().any(|&b| b == b':' || b == b'=') {
        return false;
    }
    let lower = line.to_lowercase();
    CREDENTIAL_WORDS.iter().any(|word| {
        lower.match_indices(word).any(|(at, _)| {
            let starts_word = lower[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            starts_word && credential_value(&lower[at + word.len()..])
        })
    })
}

fn credential_value(after_word: &str) -> bool {
    // `|` is a Markdown table's cell delimiter: Apple Notes turns a table cell into
    // "| password: value |", and the closing pipe must not read as part of the value.
    let decoration = |c: char| c.is_whitespace() || matches!(c, '*' | '`' | '"' | '\'' | '|');
    let Some(rest) = after_word
        .trim_start_matches(decoration)
        .strip_prefix([':', '='])
    else {
        return false;
    };
    let value = rest.trim_matches(decoration).trim_end_matches([',', ';']);
    value.chars().count() >= MIN_CREDENTIAL_VALUE && !value.contains(char::is_whitespace)
}
