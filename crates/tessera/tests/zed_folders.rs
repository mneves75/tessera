//! Zed's folders resolve only under the data folder Tessera sets first: in a process that never
//! set one, asking for any of them panics instead of answering with the user's own Zed folders
//! (`~/Library/Application Support/Zed`, `~/.config/zed`, `~/Library/Logs/Zed`; ADR 0011,
//! vendor/zed/paths). This file is its own process, so nothing here sets the folder.

fn refused(name: &str, folder: fn() -> &'static std::path::PathBuf) {
    let answer = std::panic::catch_unwind(folder);
    assert!(answer.is_err(), "{name} answered {:?}", answer.ok());
}

#[test]
fn no_zed_folder_without_tesseras_data_folder() {
    refused("data_dir", paths::data_dir);
    refused("config_dir", paths::config_dir);
    refused("logs_dir", paths::logs_dir);
    refused("state_dir", paths::state_dir);
    refused("temp_dir", paths::temp_dir);
}
