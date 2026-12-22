//! The store both apps give Zed never installs Node and never runs npm, whatever asks.

use std::path::Path;

use managed_resources::{
    ExecutionBillRoot, InstallNpmPackages, ManagedResourceStore, ResourceAccessError,
    ResourceExecutionBill, ResourcePermission,
};
use node_runtime::Npm;

#[gpui::test]
async fn npm_is_refused_and_node_is_never_installed(cx: &mut gpui::TestAppContext) {
    let data = tempfile::tempdir().expect("data dir");
    paths::set_custom_data_dir(data.path().to_str().expect("utf-8 data dir"));
    cx.executor().allow_parking();
    let store = cx.update(|cx| {
        let mut settings = settings::SettingsStore::test(cx);
        // As in both apps' settings.
        settings.update_user_settings(cx, |content| {
            content.node.get_or_insert_default().ignore_system_version = Some(true);
        });
        cx.set_global(settings);
        agent_panel::no_node::store(cx)
    });

    let install = InstallNpmPackages {
        directory: data.path().join("packages"),
        packages: vec![("prettier".into(), "3.0.0".into())],
    };
    let bill = ResourceExecutionBill {
        root: ExecutionBillRoot::LanguageServer {
            name: "test".into(),
        },
        reasoning: Vec::new(),
        source: None,
    };
    let refused = ManagedResourceStore::execute::<Npm, _>(
        &store,
        "node".into(),
        install,
        bill,
        &mut cx.to_async(),
    )
    .await;
    // Not `Obtain`, which is a download that was tried and failed.
    assert!(
        matches!(refused, Err(ResourceAccessError::Denied)),
        "{:?}",
        refused.err()
    );
    assert_eq!(entries(data.path()), Vec::<String>::new());

    store.read_with(cx, |store, _| {
        assert_eq!(
            store.permissions().into_content().default,
            Some(ResourcePermission::Denied)
        );
    });
}

fn entries(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).expect("the folder");
    entries
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into()
        })
        .collect()
}
