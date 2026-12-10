// Writes one fixed .res file; shared with the tests.
mod build_res;

fn main() {
    slint_build::compile("ui/main.slint").unwrap();
    embed_windows_icon();
}

/// The `.exe` carries the app icon (Explorer, the taskbar, Alt-Tab). Only for
/// the MSVC Windows target; every other build is unaffected.
fn embed_windows_icon() {
    let ico = "../../packaging/icons/locate64.ico";
    println!("cargo:rerun-if-changed={ico}");
    println!("cargo:rerun-if-changed=build_res.rs");
    let target = |key: &str| std::env::var(format!("CARGO_CFG_TARGET_{key}")).unwrap_or_default();
    if target("OS") != "windows" || target("ENV") != "msvc" {
        return;
    }
    let res = build_res::icon_resource(&std::fs::read(ico).expect("packaging/icons/locate64.ico"));
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("locate64-icon.res");
    std::fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
