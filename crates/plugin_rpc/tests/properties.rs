//! Property-based tests for `plugin_rpc` covering historical bug classes in
//! `docs/formal/bug-ledger.csv` (manifest validation, path/symlink escape checks,
//! tree hashing/reading determinism, private copy approval, and JSON-RPC framing).
//!
//! Uses a deterministic seeded PRNG (`SplitMix64`) so `cargo test --locked` passes
//! without modifying `Cargo.lock` (which does not include `proptest` for `plugin_rpc`).
//! Every guarded target function measures above `cccc` cognitive complexity 5.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use futures::executor::block_on;
use plugin_rpc::folder::{
    Enabled, FolderError, RESERVED, TreeEntry, approve, read_plugin, read_tree, tree_hash,
};
use plugin_rpc::{
    Config, Error, Exit, HOLD_MAX, HostCall, ITEM_NAME_MAX, PROTOCOL, Plugin, SANDBOX_EXEC,
    SYSTEM_ROOTS,
};
use serde_json::json;

/// Deterministic 64-bit SplitMix64 generator for reproducible property cases.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        assert!(upper > 0, "upper bound must be positive");
        (self.next_u64() % (upper as u64)) as usize
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.gen_range(items.len())]
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.gen_range(max_len + 1);
        (0..len).map(|_| (self.next_u64() & 0xFF) as u8).collect()
    }

    fn ident(&mut self, min_len: usize, max_len: usize) -> String {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_-";
        let len = min_len + self.gen_range(max_len - min_len + 1);
        (0..len).map(|_| *self.choose(ALPHABET) as char).collect()
    }
}

#[derive(Clone)]
struct GenEntry {
    rel_path: Vec<String>,
    bytes: Vec<u8>,
    executable: bool,
}

fn gen_tree_entries(rng: &mut Rng, max_files: usize) -> Vec<GenEntry> {
    let count = 1 + rng.gen_range(max_files);
    let mut used_paths: BTreeSet<String> = BTreeSet::new();
    let mut used_dirs: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for _ in 0..count {
        let depth = 1 + rng.gen_range(3);
        let mut segs = Vec::with_capacity(depth);
        for d in 0..depth {
            let mut seg = rng.ident(1, 8);
            if d == 0 && (seg == "plugin.toml" || seg == "run") {
                seg.push_str("_x");
            }
            segs.push(seg);
        }
        // Prevent a file path colliding with an existing directory prefix or vice versa.
        let mut prefix = String::new();
        let mut conflict = false;
        for (i, s) in segs.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(s);
            if i + 1 < segs.len() {
                if used_paths.contains(&prefix) {
                    conflict = true;
                    break;
                }
                used_dirs.insert(prefix.clone());
            } else if used_paths.contains(&prefix) || used_dirs.contains(&prefix) {
                conflict = true;
                break;
            }
        }
        if conflict {
            continue;
        }
        used_paths.insert(prefix);
        out.push(GenEntry {
            rel_path: segs,
            bytes: rng.bytes(256),
            executable: rng.gen_bool(),
        });
    }
    if out.is_empty() {
        out.push(GenEntry {
            rel_path: vec!["data.bin".to_owned()],
            bytes: rng.bytes(32),
            executable: rng.gen_bool(),
        });
    }
    out
}

fn materialize_tree(root: &Path, entries: &[GenEntry]) {
    for entry in entries {
        let mut p = root.to_path_buf();
        for (i, seg) in entry.rel_path.iter().enumerate() {
            p.push(seg);
            if i + 1 < entry.rel_path.len() {
                fs::create_dir_all(&p).expect("create subdir");
            }
        }
        fs::write(&p, &entry.bytes).expect("write file");
        let mode = if entry.executable { 0o755 } else { 0o644 };
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).expect("set permissions");
    }
}

/// Guards `folder::read_plugin` (cccc cog=9): validates folder-name bounds (1..=63 UTF-8 bytes),
/// protocol version, traversal (`..`, absolute paths, symlinks), and executable bit across
/// arbitrary manifests.
#[test]
fn read_plugin_enforces_name_bounds_manifest_and_traversal() {
    let mut rng = Rng::new(0x504C_5547_0001);
    let tmp = tempfile::tempdir().expect("tempdir");

    for case in 0..256 {
        let case_dir = tmp.path().join(format!("c{case}"));
        fs::create_dir_all(&case_dir).expect("case dir");

        let folder_kind = rng.gen_range(5);
        let folder_name = match folder_kind {
            0 => rng.ident(1, 12),
            1 => "\u{00e9}".repeat(32), // 64 bytes > ITEM_NAME_MAX (63)
            2 => "a".repeat(ITEM_NAME_MAX),
            3 => "a".repeat(ITEM_NAME_MAX + 1),
            _ => (*rng.choose(RESERVED)).to_owned(),
        };

        let plugin_dir = case_dir.join(&folder_name);
        fs::create_dir_all(&plugin_dir).expect("plugin dir");

        let proto = match rng.gen_range(3) {
            0 | 1 => PROTOCOL.to_owned(),
            _ => format!("tessera-plugin/{}", rng.gen_range(5) + 2),
        };

        let exe_mode = rng.gen_range(7);
        let exe_rel = match exe_mode {
            0 => "run".to_owned(),
            1 => "bin/sub/run".to_owned(),
            2 => "../outside".to_owned(),
            3 => "/bin/sh".to_owned(),
            4 => String::new(),
            5 => "sym_run".to_owned(),
            _ => "no_exec".to_owned(),
        };

        if matches!(exe_mode, 0 | 1 | 6) {
            let target = plugin_dir.join(&exe_rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("exe parent");
            }
            fs::write(&target, "#!/bin/sh\n").expect("write exe");
            let mode = if exe_mode == 6 { 0o644 } else { 0o755 };
            fs::set_permissions(&target, fs::Permissions::from_mode(mode)).expect("chmod exe");
        } else if exe_mode == 2 {
            let outside = case_dir.join("outside");
            fs::write(&outside, "#!/bin/sh\n").expect("write outside");
            fs::set_permissions(&outside, fs::Permissions::from_mode(0o755))
                .expect("chmod outside");
        } else if exe_mode == 5 {
            let real_exe = plugin_dir.join("real_run");
            fs::write(&real_exe, "#!/bin/sh\n").expect("write real");
            fs::set_permissions(&real_exe, fs::Permissions::from_mode(0o755)).expect("chmod real");
            symlink(&real_exe, plugin_dir.join("sym_run")).expect("symlink exe");
        }

        let unknown_field = rng.gen_bool();
        let desc = rng.ident(0, 16);
        let mut toml =
            format!("protocol = {proto:?}\nexecutable = {exe_rel:?}\ndescription = {desc:?}\n");
        if unknown_field {
            toml.push_str("unexpected = true\n");
        }
        fs::write(plugin_dir.join("plugin.toml"), &toml).expect("write manifest");

        let res = read_plugin(&plugin_dir);
        let name_ok = !folder_name.is_empty() && folder_name.len() <= ITEM_NAME_MAX;
        let proto_ok = proto == PROTOCOL;
        let exe_ok = matches!(exe_mode, 0 | 1);
        let should_succeed = name_ok && proto_ok && exe_ok && !unknown_field;

        assert_eq!(
            res.is_ok(),
            should_succeed,
            "case {case}: folder={folder_name:?} proto={proto:?} exe_mode={exe_mode} unknown={unknown_field} res={res:?}"
        );
        if let Ok(installed) = res {
            assert_eq!(installed.folder, folder_name);
            assert_eq!(installed.description, desc);
            assert!(installed.executable.starts_with(&plugin_dir));
        }
    }
}

/// Guards `folder::tree_hash` -> `tree_digest` / `walk` (cccc cog=14) and `tree_entries`
/// (cccc cog=6): determinism, byte/permission/name sensitivity, and unconditional symlink refusal.
#[test]
fn tree_hash_is_deterministic_sensitive_and_refuses_symlinks() {
    let mut rng = Rng::new(0x504C_5547_0002);
    let tmp = tempfile::tempdir().expect("tempdir");

    for case in 0..128 {
        let dir = tmp.path().join(format!("tree_{case}"));
        fs::create_dir_all(&dir).expect("tree dir");
        let entries = gen_tree_entries(&mut rng, 8);
        materialize_tree(&dir, &entries);

        let h1 = tree_hash(&dir).expect("hash 1");
        let h2 = tree_hash(&dir).expect("hash 2");
        assert_eq!(h1, h2, "case {case}: hash must be deterministic");
        assert_eq!(h1.len(), 64);
        assert!(h1.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

        // Flip executable bit of the first entry -> hash must change.
        let mut first_path = dir.clone();
        for seg in &entries[0].rel_path {
            first_path.push(seg);
        }
        let flipped_mode = if entries[0].executable { 0o644 } else { 0o755 };
        fs::set_permissions(&first_path, fs::Permissions::from_mode(flipped_mode))
            .expect("flip mode");
        let h_perm = tree_hash(&dir).expect("hash after perm flip");
        assert_ne!(
            h1, h_perm,
            "case {case}: executable bit flip must change hash"
        );

        // Restore mode and mutate one byte -> hash must change.
        let orig_mode = if entries[0].executable { 0o755 } else { 0o644 };
        fs::set_permissions(&first_path, fs::Permissions::from_mode(orig_mode))
            .expect("restore mode");
        let mut mutated = entries[0].bytes.clone();
        if mutated.is_empty() {
            mutated.push(0xAA);
        } else {
            mutated[0] ^= 0x55;
        }
        fs::write(&first_path, &mut mutated).expect("mutate bytes");
        let h_bytes = tree_hash(&dir).expect("hash after byte mutation");
        assert_ne!(h1, h_bytes, "case {case}: byte mutation must change hash");

        // Adding a symlink anywhere must be refused with FolderError::Link.
        let outside = tmp.path().join(format!("outside_{case}"));
        fs::write(&outside, b"x").expect("write outside");
        let link_parent = if entries[0].rel_path.len() > 1 {
            first_path.parent().expect("parent").to_path_buf()
        } else {
            dir.clone()
        };
        symlink(&outside, link_parent.join("evil_link")).expect("create symlink");
        let link_err = tree_hash(&dir);
        assert!(
            matches!(link_err, Err(FolderError::Link(_))),
            "case {case}: expected Link error, got {link_err:?}"
        );
    }
}

/// Guards `folder::read_tree` -> `read_tree_into` (cccc cog=8) and `names_at` (cccc cog=11):
/// parent folders precede their children, bytes and executable bits match disk, and symlinks are refused.
#[test]
fn read_tree_orders_folders_before_children_and_refuses_symlinks() {
    let mut rng = Rng::new(0x504C_5547_0003);
    let tmp = tempfile::tempdir().expect("tempdir");

    for case in 0..128 {
        let dir = tmp.path().join(format!("rt_{case}"));
        fs::create_dir_all(&dir).expect("rt dir");
        let entries = gen_tree_entries(&mut rng, 8);
        materialize_tree(&dir, &entries);

        let tree = read_tree(&dir).expect("read_tree");
        let mut seen_folders: BTreeSet<PathBuf> = BTreeSet::new();
        let mut seen_files: BTreeSet<PathBuf> = BTreeSet::new();

        for item in &tree {
            match item {
                TreeEntry::Folder(path) => {
                    if let Some(parent) = path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        assert!(
                            seen_folders.contains(parent),
                            "case {case}: folder {path:?} emitted before parent {parent:?}"
                        );
                    }
                    assert!(seen_folders.insert(path.clone()));
                }
                TreeEntry::File {
                    path,
                    bytes,
                    executable,
                } => {
                    if let Some(parent) = path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        assert!(
                            seen_folders.contains(parent),
                            "case {case}: file {path:?} emitted before parent {parent:?}"
                        );
                    }
                    let expected = entries
                        .iter()
                        .find(|e| e.rel_path.join("/") == path.to_string_lossy())
                        .expect("matching generated entry");
                    assert_eq!(bytes, &expected.bytes, "case {case}: bytes mismatch");
                    assert_eq!(
                        *executable, expected.executable,
                        "case {case}: exec mismatch"
                    );
                    assert!(seen_files.insert(path.clone()));
                }
            }
        }
        assert_eq!(seen_files.len(), entries.len());

        // Symlink anywhere in the tree causes FolderError::Link.
        let target = tmp.path().join(format!("rt_out_{case}"));
        fs::write(&target, b"link").expect("write target");
        symlink(&target, dir.join("sym_entry")).expect("create symlink");
        let err = read_tree(&dir);
        assert!(
            matches!(err, Err(FolderError::Link(_))),
            "case {case}: expected Link error, got {err:?}"
        );
    }
}

/// Guards `folder::approve` -> `copy_tree` (cccc cog=9) and `Enabled::verify`: private copy
/// permissions are clamped to 0700/0600, approval hash matches copy, and tampering is detected.
#[test]
fn approve_copies_isolated_tree_with_strict_permissions_and_tamper_detection() {
    let mut rng = Rng::new(0x504C_5547_0004);
    let tmp = tempfile::tempdir().expect("tempdir");
    let tmp_real = fs::canonicalize(tmp.path()).expect("canon");

    for case in 0..64 {
        let base = tmp_real.join(format!("app_{case}"));
        let plugins_root = base.join("plugins");
        let store = base.join("store");
        let folder_name = rng.ident(2, 12);
        let plugin_dir = plugins_root.join(&folder_name);
        fs::create_dir_all(&plugin_dir).expect("plugin dir");

        let manifest = format!("protocol = \"{PROTOCOL}\"\nexecutable = \"run\"\n");
        fs::write(plugin_dir.join("plugin.toml"), manifest).expect("manifest");
        fs::write(plugin_dir.join("run"), "#!/bin/sh\nexit 0\n").expect("run");
        fs::set_permissions(plugin_dir.join("run"), fs::Permissions::from_mode(0o755))
            .expect("chmod run");

        let extras = gen_tree_entries(&mut rng, 5);
        materialize_tree(&plugin_dir, &extras);

        let roots: Vec<&Path> = SYSTEM_ROOTS.iter().map(Path::new).collect();
        let installed = read_plugin(&plugin_dir).expect("read_plugin");
        let approval = approve(&installed, &store, &roots).expect("approve");
        assert!(approval.interpreter.is_some());

        let copied_dir = store.join(&folder_name);
        assert_eq!(tree_hash(&copied_dir).expect("copy hash"), approval.tree);

        // Verify no group/other permission bits exist anywhere in the copied tree.
        for item in read_tree(&copied_dir).expect("read copied tree") {
            let p = match &item {
                TreeEntry::Folder(rel) | TreeEntry::File { path: rel, .. } => copied_dir.join(rel),
            };
            let mode = fs::symlink_metadata(&p).expect("meta").permissions().mode() & 0o777;
            assert_eq!(
                mode & 0o077,
                0,
                "case {case}: {p:?} leaked permissions {mode:o}"
            );
        }

        let mut enabled = Enabled::default();
        enabled.enable(&folder_name, approval);
        let verified = enabled.verify(&folder_name, &store).expect("verify intact");
        assert_eq!(verified.dir, copied_dir);

        // Tamper with the copied executable or auxiliary file -> verify must fail.
        let mut target_to_tamper = copied_dir.join(extras[0].rel_path.join("/"));
        if !target_to_tamper.exists() {
            target_to_tamper = copied_dir.join("run");
        }
        let mut data = fs::read(&target_to_tamper).expect("read target");
        data.push(b'!');
        fs::write(&target_to_tamper, data).expect("tamper write");
        assert!(
            enabled.verify(&folder_name, &store).is_err(),
            "case {case}: tampered copy must fail verification"
        );
    }
}

/// Guards `client::Plugin` (`read_stdout` cccc cog=12, `handle` cog=8, `queue` cog=7,
/// `write_stdin` cog=7) and `spawn` (`finish` cog=7, `has_exited` cog=6, `reap` cog=6, `kill` cog=6):
/// arbitrary malformed/whitespace/JSON-RPC host-call lines never panic the host or corrupt
/// subsequent request/response framing under Seatbelt.
#[test]
fn client_json_rpc_framing_survives_arbitrary_lines_and_host_calls() {
    let mut rng = Rng::new(0x504C_5547_0005);
    let timeout = Duration::from_secs(15);

    for case in 0..16 {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = fs::canonicalize(tmp.path()).expect("canon").join("home");
        let dir = home.join("plugins").join("fuzz");
        let config_dir = home.join("plugins").join("Config");
        fs::create_dir_all(&dir).expect("dir");
        fs::create_dir_all(&config_dir).expect("config_dir");

        // Build a shell script emitting a random mix of malformed lines, blank lines,
        // unknown methods, bad-param calls, valid host calls, and then answering an echo request.
        let mut emitted_lines = Vec::new();
        let mut expected_valid_calls = 0usize;
        let noise_count = 3 + rng.gen_range(6);
        for n in 0..noise_count {
            match rng.gen_range(6) {
                0 => emitted_lines.push("   \t  ".to_owned()),
                1 => emitted_lines.push("{not valid json!!!".to_owned()),
                2 => emitted_lines.push(
                    json!({"jsonrpc": "2.0", "id": 999_999 + n, "result": "unsolicited"})
                        .to_string(),
                ),
                3 => emitted_lines.push(
                    json!({"jsonrpc": "2.0", "id": format!("u{n}"), "method": "unknownMethod", "params": {}})
                        .to_string(),
                ),
                4 => emitted_lines.push(
                    json!({"jsonrpc": "2.0", "id": format!("b{n}"), "method": "setSelection", "params": {"start": "bad"}})
                        .to_string(),
                ),
                _ => {
                    expected_valid_calls += 1;
                    emitted_lines.push(
                        json!({"jsonrpc": "2.0", "id": format!("v{n}"), "method": "getCurrentPath"})
                            .to_string(),
                    );
                }
            }
        }

        let mut script = String::from("#!/bin/sh\n");
        for line in &emitted_lines {
            let escaped = line.replace('\'', "'\\''");
            script.push_str(&format!("printf '%s\\n' '{escaped}'\n"));
        }
        // Drain any replies sent to our host calls and answer the final `messageProc` request.
        script.push_str(
            "while read -r req; do\n\
             case \"$req\" in\n\
               *'\"method\":\"messageProc\"'*) id=${req#*\\\"id\\\":}; id=${id%%,*}; id=${id%%\\}*}; printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":\"ok-%d\"}\\n' \"$id\"; break ;;\n\
             esac\n\
             done\n\
             while read -r rest; do :; done\n",
        );
        // Replace %d placeholder with case number.
        let script = script.replace("%d", &case.to_string());

        let executable = dir.join("run");
        fs::write(&executable, script).expect("write script");
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).expect("chmod script");

        let config = Config {
            executable,
            dir,
            config_dir,
            home,
            path: None,
            sandbox: PathBuf::from(SANDBOX_EXEC),
            hold_max: HOLD_MAX,
        };

        let (call_tx, calls) = mpsc::channel();
        let (exit_tx, exits) = mpsc::channel();
        let plugin = Plugin::start(
            &config,
            move |id, call, responder| {
                call_tx.send((id.clone(), call)).ok();
                responder.respond(id, Ok(json!("/tmp/doc.txt")));
            },
            move |exit| {
                exit_tx.send(exit).ok();
            },
        )
        .expect("start plugin");

        let reply = block_on(plugin.message(json!({"case": case}), timeout))
            .expect("host message succeeds despite preceding noise");
        assert_eq!(reply, json!(format!("ok-{case}")));

        let mut received = 0usize;
        while let Ok((_, call)) = calls.try_recv() {
            assert_eq!(call, HostCall::GetCurrentPath);
            received += 1;
        }
        assert_eq!(received, expected_valid_calls);

        plugin.shutdown(timeout);
        let exit = exits.recv_timeout(timeout).expect("plugin exits");
        assert!(
            matches!(exit, Exit::Ended(_) | Exit::Killed(_)),
            "case {case}: unexpected exit {exit:?}"
        );
        let _ = Error::Closed; // keep Error imported and exercised cleanly
    }
}
