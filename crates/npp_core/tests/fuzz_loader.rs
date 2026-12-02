//! Hardening K5, harness 1, ported from the Swift build's `tools/fuzz/loader.mm` (tag v0.5.0; ticket 10 of
//! docs/specs/m1-encodings/plan.md): hostile bytes into Notepad++'s loader, once per code page the
//! app can default to, with detection on and off, and once forced into each code page (Encoding >
//! Character sets); then uchardet alone. The archived harness ran under libFuzzer with a seed
//! corpus of the encoding fixtures; this one derives every input from a seed and the tracked E2
//! fixtures in memory, so no corpus is kept. A refusal is an answer; a panic or a wrong lossless
//! flag is a finding.
//!
//! `TESSERA_FUZZ_SEEDS=<n>` runs more seeds than the default, `TESSERA_FUZZ_FIRST_SEED=<n>` starts
//! elsewhere (the failing seed is printed):
//! `TESSERA_FUZZ_SEEDS=5000 rustup run 1.98.1 cargo test --release -p npp_core --test fuzz_loader`.

use npp_core::codepage::{BLOCK_SIZE, CodePage};
use npp_core::doc::{Encoding, LoadOptions, Loaded, encode, load};

const DEFAULT_SEEDS: u64 = 16;

fn seeds() -> std::ops::Range<u64> {
    let read = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .map(|value| value.parse().unwrap_or_else(|_| panic!("{name}={value}")))
            .unwrap_or(default)
    };
    let first = read("TESSERA_FUZZ_FIRST_SEED", 0);
    first..first + read("TESSERA_FUZZ_SEEDS", DEFAULT_SEEDS)
}

/// xorshift64*, never zero.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[0]
    }
}

fn fixtures() -> Vec<Vec<u8>> {
    let folder = format!("{}/tests/fixtures/e2", env!("CARGO_MANIFEST_DIR"));
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap_or_else(|error| panic!("{folder}: {error}"))
        .map(|entry| entry.expect("an entry").path())
        .collect();
    names.sort();
    names
        .iter()
        .map(|path| std::fs::read(path).expect("a fixture"))
        .collect()
}

/// One hostile input: a mutated fixture (the archived seed corpus), raw bytes, or bytes shaped to
/// reach the loader's edges: a BOM, UTF-16-looking units, a multi-byte sequence cut at the end of
/// the detection block.
fn input(rng: &mut Rng, corpus: &[Vec<u8>]) -> Vec<u8> {
    let boms: [&[u8]; 3] = [&[0xEF, 0xBB, 0xBF], &[0xFF, 0xFE], &[0xFE, 0xFF]];
    let len = rng.below(600);
    match rng.below(5) {
        0 => {
            let mut bytes = corpus[rng.below(corpus.len())].clone();
            for _ in 0..=rng.below(8) {
                let at = rng.below(bytes.len() + 1);
                match rng.below(3) {
                    0 if at < bytes.len() => bytes[at] = rng.byte(),
                    1 if at < bytes.len() => {
                        bytes.remove(at);
                    }
                    _ => bytes.insert(at, rng.byte()),
                }
            }
            bytes
        }
        1 => (0..len).map(|_| rng.byte()).collect(),
        2 => {
            let mut bytes = boms[rng.below(3)].to_vec();
            bytes.extend((0..len).map(|_| rng.byte()));
            bytes
        }
        3 => (0..len / 2)
            .flat_map(|_| {
                let low = if rng.below(8) == 0 {
                    b'\n'
                } else {
                    b'a' + rng.byte() % 26
                };
                let high = if rng.below(16) == 0 { rng.byte() } else { 0 };
                [low, high]
            })
            .collect(),
        _ => {
            // ASCII up to the block boundary, then a lead byte or sequence the block cuts.
            let mut bytes = vec![b'a'; BLOCK_SIZE - rng.below(4)];
            bytes.extend((0..1 + rng.below(6)).map(|_| 0x80 | rng.byte()));
            bytes.extend((0..rng.below(64)).map(|_| rng.byte()));
            bytes
        }
    }
}

fn check(bytes: &[u8], options: &LoadOptions, seed: u64) -> bool {
    let Ok(Loaded {
        text,
        format,
        lossless,
    }) = load(bytes, options)
    else {
        return false;
    };
    let exact = encode(&text, &format).is_ok_and(|written| written == bytes);
    assert_eq!(
        lossless,
        exact,
        "seed {seed}: lossless flag wrong for {format:?}, {options:?}, {:02x?}",
        &bytes[..bytes.len().min(32)]
    );
    true
}

#[test]
fn loader_survives_hostile_bytes() {
    let corpus = fixtures();
    assert_eq!(corpus.len(), 16, "the E2 fixtures");
    let pages: Vec<CodePage> = CodePage::all().collect();
    let (mut runs, mut loads) = (0usize, 0usize);
    for seed in seeds() {
        let mut rng = Rng::new(seed);
        let bytes = input(&mut rng, &corpus);
        for &default_code_page in &pages {
            for autodetect in [true, false] {
                let options = LoadOptions {
                    encoding: Encoding::Undecided,
                    autodetect,
                    default_code_page,
                };
                runs += 1;
                loads += usize::from(check(&bytes, &options, seed));
            }
            // Character sets: the file read again in that code page, uchardet off.
            let forced = LoadOptions {
                encoding: Encoding::CodePage(default_code_page),
                autodetect: false,
                default_code_page: pages[0],
            };
            runs += 1;
            loads += usize::from(check(&bytes, &forced, seed));
        }
        let _ = uchardet::detect(&bytes);
    }
    eprintln!(
        "fuzz_loader: {} seeds, {runs} loads, {loads} decoded",
        seeds().count()
    );
    assert!(loads > 0);
}
