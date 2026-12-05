#!/bin/sh
# Builds everything for release: the web client, then the `locate64` binary
# that embeds it, then the desktop app. Arguments are passed to both cargo
# builds.
set -eu
here=$(dirname "$0")

"$here/build-web.sh"
"$here/build-server.sh" "$@"
"$here/build-gui.sh" "$@"
