//! Embeds the built web app, when there is one.
//!
//! The bundle is the directory named by `LOCATE64_WEB_DIST` (absolute, or
//! relative to the workspace root) or, when that is unset, `web/dist` in the
//! workspace. A directory counts only if it holds an `index.html`; without
//! one the Server builds as "API only" (`WebApp::embedded()` is `None`).
//!
//! Rebuild triggers: a change to the variable, to this file, or to anything in
//! the bundle directory (cargo scans it). While no bundle exists only the
//! `web/` directory is watched, so ordinary builds stay incremental; after
//! creating `web/dist` for the first time, `touch` this file or change the
//! variable if cargo does not notice.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LOCATE64_WEB_DIST");
    let workspace = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let dist = match std::env::var_os("LOCATE64_WEB_DIST").filter(|v| !v.is_empty()) {
        Some(v) => workspace.join(v),
        None => workspace.join("web/dist"),
    };
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    if dist.join("index.html").is_file() {
        println!("cargo:rerun-if-changed={}", dist.display());
        let mut files = Vec::new();
        collect(&dist, &dist, &mut files);
        files.sort();
        for (name, path) in files {
            writeln!(
                code,
                "    ({name:?}, include_bytes!({:?})),",
                path.to_str().unwrap()
            )
            .unwrap();
        }
    } else {
        let web = workspace.join("web");
        if web.is_dir() {
            println!("cargo:rerun-if-changed={}", web.display());
        }
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("web_bundle.rs");
    // leave the file alone when unchanged, so nothing downstream is rebuilt
    if std::fs::read_to_string(&out).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(out, code).unwrap();
    }
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file_name = path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap_or_else(|| panic!("web bundle file name is not UTF-8: {}", path.display()));
        // build tool leftovers such as .vite/
        if file_name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect(root, &path, out);
        } else {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            out.push((name.replace('\\', "/"), path.canonicalize().unwrap()));
        }
    }
}
