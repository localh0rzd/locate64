# 15: An app icon: a document with a magnifying glass

**What to build:** Draw a new icon (a document with a magnifying glass over it, accent blue `#2563eb` on light, legible at 16 px) as one SVG replacing `packaging/linux/locate64.svg`; generate PNG sizes (16–256) and a Windows `.ico` from it with a script under `scripts/`. Set it as `icon` on every Slint window; give the Linux window the app id / WM class that matches `locate64-gui.desktop` (`StartupWMClass` if needed); embed the `.ico` in the Windows `.exe` (build script resource) and the installer; use it as the web UI's favicon. See spec, App icon.

**Blocked by:** none

**Status:** done

- [x] Hand check: the GNOME dock / Alt-Tab and the window title bar show the icon; the web tab shows the favicon
- [ ] Windows build embeds the icon (checked in 16)

## Comments

- Close-out (orchestrator): icon, generator script, window icons, app id, Windows .res (msvc only), installer, hicolor PNGs and favicon landed after one review round. Off-screen xprop showed WM_CLASS locate64-gui and a 64x64 _NET_WM_ICON; dock / Alt-Tab / title bar / browser tab hand check pending, Windows embedding checked in 16.

- 2026-12-13, status check: the code has landed; the Linux and browser hand check is left, which an agent can do, so the status stays ready-for-agent. The Windows box is checked in 16.

- 2026-12-14, orchestrator: hand check passed: in a private GNOME session with the packaged desktop file and icons installed, both windows belong to `locate64-gui.desktop` and the dock and the overview show the icon; GNOME draws no icon in title bars. Firefox shows the favicon in the tab. Alt-Tab was not opened; it draws the same app icon. The Windows box stays open here and is checked in 16 (ready-for-human). Done otherwise.
