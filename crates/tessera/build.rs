fn main() {
    let source = "src/plugins/audit.c";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .file(source)
        .compile("tessera_plugin_audit");
}
