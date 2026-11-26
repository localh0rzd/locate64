# Local Updates report progress and take stop requests through files

A local Update can be started by the GUI, by `locate64 update` in a shell, or by the OS timer that Settings installs. The GUI must show and stop all of them, and closing the GUI must not stop one. So every local Update runs as a `locate64 update` process. The GUI starts its own the same way, never in-process. Each process publishes its **Update progress** as a small JSON file `<db>.progress` in the per-user runtime directory, overwritten in place at most once a second, and polls for a `<db>.stop` file next to it once a second. Any client reads the first and writes the second.

The runtime directory is `$XDG_RUNTIME_DIR/locate64` on Linux, which is RAM-backed, so the frequent overwrites never reach the SSD. macOS and Windows use the per-user temp directory, and the data directory is the fallback. The existing Update lock in the data directory stays the only truth for "an Update is running". A progress file whose lock is not held is debris from a crash: readers ignore it and delete it.

The file carries raw counts and the previous Index's Entry count. Clients compute the approximate percent and time left themselves, so the GUI, the CLI and a Server-fed web app all estimate the same way.

## Considered Options

- **Run Updates inside the GUI process**: rejected. Closing the window would have to stop or orphan the scan, and Updates started by the CLI or timer would stay invisible.
- **A local socket or D-Bus service**: rejected. It needs a different transport on each OS and a listener that outlives the GUI, all to pass a few bytes a second.
- **Signals for stop (SIGINT / `GenerateConsoleCtrlEvent`)**: rejected. They work differently on each platform and need the PID to still be the same process. A stop file is portable, and the lock makes it unambiguous.
- **Keep the progress file in the data directory**: only as a fallback, because of SSD wear from frequent overwrites.

## Consequences

GUI packages must ship the `locate64` binary next to `locate64-gui`. A stop takes up to about a second to be noticed. The Server does not use these files: its runner is in-process and publishes the same snapshot over SSE (`update_detail`), only to subscribers whose Rule set for that Database is unrestricted.
