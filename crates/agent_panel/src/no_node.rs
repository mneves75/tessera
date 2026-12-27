//! Neither app runs Node.js. Zed's projects and languages ask a [`ManagedResourceStore`] for npm;
//! the one here refuses every command and never downloads Node. Both apps' settings also set
//! `node.ignore_system_version`, because Zed runs a Node it finds once, for its version, before
//! it asks the store.

use gpui::{App, AppContext as _, Entity, Task};
use managed_resources::ManagedResourceStore;
use settings::{ResourceManagement, ResourcePermission, ResourcePermissionsContent};

pub fn store(cx: &mut App) -> Entity<ManagedResourceStore> {
    let refused = ResourcePermissionsContent {
        default: Some(ResourcePermission::Denied),
        // Unset would allow a download: only commands are refused by default.
        management: Some(ResourceManagement::Never),
        resources: None,
    };
    cx.new(|_| {
        ManagedResourceStore::new(refused.into(), |_, _| {
            Task::ready(ResourcePermission::Denied)
        })
    })
}
