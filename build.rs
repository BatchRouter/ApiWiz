fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/apiwiz.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon("assets/apiwiz.ico")
        .set("CompanyName", "BatchRouter")
        .set("ProductName", "ApiWiz")
        .set("FileDescription", "ApiWiz")
        .compile()
        .expect("compile ApiWiz Windows resources");
}
