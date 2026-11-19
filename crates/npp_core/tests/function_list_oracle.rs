//! FL-ORACLE-1: Notepad++'s own Function List unit tests (`PowerEditor/Test/FunctionList` at
//! v8.9.9) run against Tessera's parser. Each language folder holds `unitTest` and
//! `unitTest.expected.result`; Notepad++ opens the file with `-export=functionList -l<folder>`
//! (or `-udl=<name>` for a `udl-<name>` folder, `unitTest.ps1:21-29`), and `serialize`
//! (`functionListPanel.cpp:174-243`) writes the parse as JSON. `localUnitestLauncher.ps1:4-6`
//! installs `installer/functionList` plus `installer/filesForTesting` over it first.
//!
//! The oracle is read from the clone that `TESSERA_NPP_ORACLE` names; without it the test is
//! skipped, so a build does not need the clone.

use std::fs;
use std::path::{Path, PathBuf};

use npp_core::function_list::{
    Budget, Found, LANG_NAMES, SHIPPED, parse, parse_override_map, parse_rules,
};

/// `L_EXTERNAL`: `getLangIDFromStr` compares names below it (`Parameters.cpp:5765-5775`).
const L_EXTERNAL: usize = 94;
const L_USER: usize = 15;

fn oracle() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("TESSERA_NPP_ORACLE")?);
    Some(root.join("PowerEditor"))
}

/// A JSON string as nlohmann's `dump` writes it (`serializer::dump_escaped`): `"`, `\`, and
/// control characters escaped, `\u00xx` in lowercase, everything else as UTF-8. serde_json
/// escapes the same set the same way.
fn json_string(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes")
}

/// `FunctionListPanel::serialize` (`functionListPanel.cpp:200-240`): `{"leaves":[…],
/// "nodes":[{"leaves":[…],"name":…}],"root":<file name>}`, keys in nlohmann's sorted order, each
/// key only when it has an entry, entries in the order the parse found them, and a function with
/// a class under the first node of that name.
fn serialize(found: &[Found], file_name: &str) -> String {
    let mut leaves: Vec<&str> = Vec::new();
    let mut nodes: Vec<(&str, Vec<&str>)> = Vec::new();
    for fi in found {
        if fi.class.is_empty() {
            leaves.push(&fi.name);
        } else if let Some((_, node)) = nodes.iter_mut().find(|(name, _)| *name == fi.class) {
            node.push(&fi.name);
        } else {
            nodes.push((&fi.class, vec![&fi.name]));
        }
    }
    let list = |items: &[&str]| {
        items
            .iter()
            .map(|item| json_string(item))
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut fields = Vec::new();
    if !leaves.is_empty() {
        fields.push(format!("\"leaves\":[{}]", list(&leaves)));
    }
    if !nodes.is_empty() {
        let nodes = nodes
            .iter()
            .map(|(name, items)| {
                format!(
                    "{{\"leaves\":[{}],\"name\":{}}}",
                    list(items),
                    json_string(name)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        fields.push(format!("\"nodes\":[{nodes}]"));
    }
    fields.push(format!("\"root\":{}", json_string(file_name)));
    format!("{{{}}}", fields.join(","))
}

/// `unitTest.ps1:37-42`: `Get-Content` drops line ends, and the literal text `\r\n` (an escaped
/// CR LF inside a JSON string) becomes `\n` on both sides.
fn normalized(text: &str) -> String {
    text.lines()
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\\r\\n", "\\n")
}

/// The installed `functionList` folder of the launcher: `filesForTesting` over the shipped files.
fn rule_xml(power_editor: &Path, file: &str) -> Option<String> {
    let testing = power_editor.join("installer/filesForTesting").join(file);
    if let Ok(xml) = fs::read_to_string(testing) {
        return Some(xml);
    }
    SHIPPED
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, xml)| (*xml).to_owned())
}

/// The text Notepad++ holds for a UTF-8 file: its BOM is not part of the document.
///
/// The expected results are produced on the CI's `windows-latest` checkout (`CI_build.yml:266-283`
/// at v8.9.9), where Git's `core.autocrlf=true` turns every LF of a text file without a CR into
/// CR LF. The line ends move match ends and zone edges, so the oracle holds only for that text:
/// with LF, bash's `setenv()` body brace ends one byte before the next comment zone, exactly at
/// the range's end, and `funcParse` drops it (fp:412-413) in Notepad++ as in Tessera.
fn document(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = String::from_utf8(bytes.to_vec()).expect("every unitTest is UTF-8");
    if text.contains('\r') {
        text
    } else {
        text.replace('\n', "\r\n")
    }
}

/// One unit test: `Ok(())` on a match, or what differed.
fn run_case(power_editor: &Path, dir: &Path, lang_arg: &str) -> Result<(), String> {
    let override_xml = rule_xml(power_editor, "overrideMap.xml").ok_or("no overrideMap.xml")?;
    let map = parse_override_map(&override_xml).ok_or("overrideMap.xml does not load")?;
    let rule_file = match lang_arg.strip_prefix("udl-") {
        Some(udl) => map.rule_file(L_USER, Some(udl)),
        None => {
            let lang = LANG_NAMES[..L_EXTERNAL]
                .iter()
                .position(|name| *name == lang_arg)
                .ok_or_else(|| format!("-l{lang_arg} names no language"))?;
            map.rule_file(lang, None)
        }
    }
    .ok_or("no parser for the language")?;
    let xml = rule_xml(power_editor, &rule_file).ok_or_else(|| format!("{rule_file} missing"))?;
    let rules = parse_rules(&xml).ok_or_else(|| format!("{rule_file} does not load"))?;
    let bytes = fs::read(dir.join("unitTest")).map_err(|e| e.to_string())?;
    let text = document(&bytes);
    let found = parse(&rules, &text, &Budget::default()).map_err(|e| format!("{e:?}"))?;
    let got = serialize(&found, "unitTest");
    let expected =
        fs::read_to_string(dir.join("unitTest.expected.result")).map_err(|e| e.to_string())?;
    if normalized(&got) == normalized(&expected) {
        Ok(())
    } else {
        Err(format!(
            "{rule_file}\n  expected {}\n  got      {}",
            normalized(&expected),
            normalized(&got)
        ))
    }
}

fn sorted_dirs(path: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// `unitTestLauncher.ps1`: every folder, then each of its sub-folders with the folder's language;
/// a folder without `unitTest` is skipped there too.
#[test]
fn notepad_plus_plus_function_list_unit_tests() {
    let Some(power_editor) = oracle() else {
        eprintln!(
            "skipped: set TESSERA_NPP_ORACLE to the Notepad++ v8.9.9 clone to run the oracle"
        );
        return;
    };
    let tests = power_editor.join("Test/FunctionList");
    let mut cases = Vec::new();
    for dir in sorted_dirs(&tests) {
        let lang = dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("a UTF-8 folder name")
            .to_owned();
        cases.push((lang.clone(), dir.clone(), lang.clone()));
        for sub in sorted_dirs(&dir) {
            let name = format!(
                "{lang}-{}",
                sub.file_name().and_then(|n| n.to_str()).unwrap_or("?")
            );
            cases.push((name, sub, lang.clone()));
        }
    }
    let cases: Vec<_> = cases
        .into_iter()
        .filter(|(_, dir, _)| dir.join("unitTest").is_file())
        .collect();
    assert!(cases.len() >= 40, "found only {} unit tests", cases.len());
    let mut failures = Vec::new();
    for (name, dir, lang) in &cases {
        if let Err(why) = run_case(&power_editor, dir, lang) {
            failures.push(format!("{name}: {why}"));
        }
    }
    eprintln!(
        "Function List oracle: {} of {} pass",
        cases.len() - failures.len(),
        cases.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn serialize_matches_notepad_plus_plus_shape() {
    let found = [
        Found {
            name: "a".into(),
            ..Found::default()
        },
        Found {
            name: "m\"1".into(),
            class: "C".into(),
            ..Found::default()
        },
        Found {
            name: "b\t".into(),
            ..Found::default()
        },
        Found {
            name: "m2".into(),
            class: "C".into(),
            ..Found::default()
        },
    ];
    assert_eq!(
        serialize(&found, "unitTest"),
        r#"{"leaves":["a","b\t"],"nodes":[{"leaves":["m\"1","m2"],"name":"C"}],"root":"unitTest"}"#
    );
    assert_eq!(serialize(&[], "unitTest"), r#"{"root":"unitTest"}"#);
}
