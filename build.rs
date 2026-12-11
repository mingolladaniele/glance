fn main() {
    println!("cargo:rerun-if-changed=resources/glance.rc");
    println!("cargo:rerun-if-changed=resources/glance.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("resources/glance.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compile Windows resources");
    }
}
