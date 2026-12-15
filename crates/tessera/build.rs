use std::{env, path::Path};

fn main() {
    let source = "src/plugins/audit.c";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .file(source)
        .compile("tessera_plugin_audit");

    println!("cargo:rustc-check-cfg=cfg(tessera_front_document_intents)");
    println!("cargo:rerun-if-env-changed=TESSERA_FRONT_INTENTS_OBJECT");
    println!("cargo:rerun-if-env-changed=TESSERA_FRONT_INTENTS_SWIFT_LIB");
    if let Some(object) = env::var_os("TESSERA_FRONT_INTENTS_OBJECT") {
        let swift_lib = env::var_os("TESSERA_FRONT_INTENTS_SWIFT_LIB")
            .expect("the App Intents object must have a Swift library search path");
        let object = Path::new(&object);
        let swift_lib = Path::new(&swift_lib);
        assert!(
            object.is_file(),
            "missing App Intents object at {}",
            object.display()
        );
        assert!(
            swift_lib.is_dir(),
            "missing Swift libraries at {}",
            swift_lib.display()
        );
        println!("cargo:rerun-if-changed={}", object.display());
        println!("cargo:rustc-cfg=tessera_front_document_intents");
        println!("cargo:rustc-link-arg-bin=tessera={}", object.display());
        println!("cargo:rustc-link-arg-bin=tessera=-Wl,-weak_framework,AppIntents");
        println!("cargo:rustc-link-search=native={}", swift_lib.display());
        println!("cargo:rustc-link-lib=dylib=swiftCore");
        println!("cargo:rustc-link-lib=dylib=objc");
    }
}
