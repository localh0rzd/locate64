# 01: Platform trait, fake, and host loop for open / reveal / copy (Linux first)

**What to build:** The walking skeleton of `../spec.md`: the platform trait in `locate64-gui`, a fake implementation for tests, and the GUI host loop mapping search-window commands to exactly one trait call each and feeding results back as events. Implement `open`, `reveal` (`org.freedesktop.FileManager1.ShowItems`, falling back to opening the parent) and `copy_paths` on Linux. Opening more than a threshold of Hits asks for confirmation; failures return Fluent-coded error events (stories 1–6, 9–10). This sets the test pattern: model commands → host loop with fake platform → recorded calls and events.

**Blocked by:** None; external prerequisite: `.scratch/search-window/issues/11` (Action bar commands) and `16` (Slint host)

**Status:** done

- [x] Open, open folder and copy commands each produce one fake-platform call with the remapped paths
- [x] Copy uses the remapped path when present, else the Published path, one per line
- [x] Opening more than the threshold emits a confirmation first
- [x] A failing call yields an error event with a Fluent id
- [x] Linux CI smoke test: clipboard round trip where available

## Comments

- Done for Linux in `crates/locate64-gui`: `desktop.rs` has the `DesktopPlatform` trait (`open`, `reveal`, `copy_paths`), `ActionHost` (model command → one platform call → `HostEvent`s) and `OPEN_CONFIRM_THRESHOLD` (10; above it `ConfirmOpen { count }`, then `confirm_open()` / `cancel_open()`). `desktop/linux.rs`: `open` spawns `xdg-open` per path and waits up to 2 s to map its exit code (past that it is treated as launched and reaped on a detached thread); `reveal` calls `FileManager1.ShowItems` once over zbus and falls back to opening each distinct parent once; `copy_paths` uses arboard (X11 and Wayland data-control). Open and reveal try every path and report the first error. Error ids: `action-error-not-found`, `-permission-denied`, `-no-handler`, `-failed`, `-copy-failed`. Non-Linux builds get an `Unsupported` stub (ticket 02).
- `main.rs` runs file commands on one long-lived worker thread (FIFO over `mpsc`), results back via `invoke_from_event_loop`. There is no confirmation dialog yet: the GUI declines more than 10 opens with `action-open-many-declined` (arg `count`). The dialog belongs to search-window/16 pass 3. Errors show in the notice line, cleared by the next successful action or a Query edit.
- CI runs the workspace tests under `xvfb-run` with `LOCATE64_REQUIRE_CLIPBOARD=1`, so the clipboard round trip must pass there; it was verified locally on Wayland only, not under xvfb. The real `open` / `reveal` calls were not exercised by hand (the GUI sends no selection events until search-window/16 pass 3).
