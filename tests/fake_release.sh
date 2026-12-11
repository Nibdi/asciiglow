#!/bin/sh
# Serves a fake release 9.9.9 over HTTP so a debug build of asciiglow can be
# updated without GitHub. Usage: tests/fake_release.sh <dir> <port> [host]
#
# Put the files to offer in <dir>/download/ first, named like the real assets:
#   asciiglow-windows.zip
#   asciiglow_9.9.9-1_amd64.deb
#   asciiglow-9.9.9-1.x86_64.rpm
# The script writes a <name>.sha256 next to each one and <dir>/releases/latest,
# then runs python's web server in the foreground (Ctrl+C stops it).
set -eu

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
    echo "usage: $0 <dir> <port> [host]" >&2
    exit 2
fi
dir=$1
port=$2
host=${3:-127.0.0.1}
version=9.9.9
base="http://$host:$port"

mkdir -p "$dir/releases" "$dir/download"

assets=""
for file in "$dir"/download/*; do
    [ -f "$file" ] || continue
    name=$(basename "$file")
    case "$name" in *.sha256) continue ;; esac
    (cd "$dir/download" && sha256sum "$name" > "$name.sha256")
    for n in "$name" "$name.sha256"; do
        [ -n "$assets" ] && assets="$assets,"
        assets="$assets
    {\"name\": \"$n\", \"browser_download_url\": \"$base/download/$n\"}"
    done
done
if [ -z "$assets" ]; then
    echo "warning: $dir/download is empty, the release will have no files" >&2
fi

cat > "$dir/releases/latest" <<JSON
{
  "tag_name": "v$version",
  "html_url": "https://github.com/Nibdi/asciiglow/releases/tag/v$version",
  "assets": [$assets
  ]
}
JSON

echo "Fake release v$version in $dir. Use these with a debug build:"
echo "ASCIIGLOW_UPDATE_API=$base/releases/latest"
echo "ASCIIGLOW_UPDATE_PREFIX=$base/download/"
exec python3 -m http.server "$port" --bind "$host" --directory "$dir"
