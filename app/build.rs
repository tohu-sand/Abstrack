fn main() {
    // The icon of the program file and of its window, which looks for resource 1.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.rc");
        println!("cargo:rerun-if-changed=icons/icon.ico");
        embed_resource::compile("icons/icon.rc", embed_resource::NONE).manifest_optional().expect("the icon is embedded");
    }
}
