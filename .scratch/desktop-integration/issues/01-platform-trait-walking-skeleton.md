# 01: Platform trait, fake, and host loop for open / reveal / copy (Linux first)

**What to build:** The walking skeleton of `../spec.md`: the platform trait in `locate64-gui`, a fake implementation for tests, and the GUI host loop mapping search-window commands to exactly one trait call each and feeding results back as events. Implement `open`, `reveal` (`org.freedesktop.FileManager1.ShowItems`, falling back to opening the parent) and `copy_paths` on Linux. Opening more than a threshold of Hits asks for confirmation; failures return Fluent-coded error events (stories 1–6, 9–10). This sets the test pattern: model commands → host loop with fake platform → recorded calls and events.

**Blocked by:** None; external prerequisite: `.scratch/search-window/issues/11` (Action bar commands) and `16` (Slint host)

**Status:** ready-for-agent

- [ ] Open, open folder and copy commands each produce one fake-platform call with the remapped paths
- [ ] Copy uses the remapped path when present, else the Published path, one per line
- [ ] Opening more than the threshold emits a confirmation first
- [ ] A failing call yields an error event with a Fluent id
- [ ] Linux CI smoke test: clipboard round trip where available
