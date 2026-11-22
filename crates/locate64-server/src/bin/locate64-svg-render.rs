//! The SVG renderer as a program of its own, taking the arguments of
//! `locate64_server::svg_render` directly. The shipped binaries carry the
//! same renderer as a hidden mode; this one exists for the Server's tests
//! and for an explicit `svg_renderer_path`.
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::ExitCode::from(locate64_server::svg_render::run(&args) as u8)
}
