# Slint for the desktop GUI, a separate Svelte web UI

The desktop GUI must be lightweight and feel native without Electron. We use Slint: native-ish styles, virtualized table/list views, binaries of ~5–10 MB. We accept that the web UI (Svelte) is a second, separate UI codebase. Both stay thin because all logic lives in the core.

## Considered Options

- **Tauri**: rejected even though it would share one UI with the web app. It renders through a webview (sluggish on WebKitGTK) and is too close to the "no Electron-style" constraint.
- **egui**: fast to build and handles huge lists, but looks like a tool rather than a native app.
- **iced**: table and virtual-list support still maturing.
- **gtk-rs / Qt bindings**: native only on one platform family.
