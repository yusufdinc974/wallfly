//! Gives the Windows program its icon and details.
fn main() {
    println!("cargo:rerun-if-changed=assets/wallfly.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/wallfly.ico").set("FileDescription", "Wallfly").set("ProductName", "Wallfly");
        if let Err(e) = r.compile() {
            println!("cargo:warning=no icon in this build: {e}");
        }
    }
}
