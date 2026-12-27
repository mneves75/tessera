use std::path::Path;

use crate::meta::PathList;

const PINS: &str = "pins.json";

impl PathList {
    /// The pinned notes, which search lists first.
    pub fn pins(root: &Path) -> PathList {
        PathList::load(root, PINS)
    }
}
