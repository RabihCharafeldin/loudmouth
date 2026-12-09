//! Embeds the app icon and version info in the Windows .exe.

fn main() {
    println!("cargo:rerun-if-changed=assets/loudmouth.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/loudmouth.ico");
        res.set("ProductName", "Loudmouth");
        res.set("FileDescription", "Loudmouth soundboard");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the icon: {e}");
        }
    }
}
