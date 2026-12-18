#!/bin/sh
# Opens the prototype fullscreen in its own Chromium window. Alt+F4 or
# Ctrl+W closes it. Edit index.html and press F5 to see changes.
dir=$(cd "$(dirname "$0")" && pwd)
exec chromium --user-data-dir="${XDG_CACHE_HOME:-$HOME/.cache}/jelly-prototype" \
  --app="file://$dir/index.html" --start-fullscreen --ignore-gpu-blocklist "$@"
