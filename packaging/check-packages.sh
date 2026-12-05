#!/usr/bin/env bash
# Check a built .deb and .rpm: install layout, version, dependencies, glibc
# floor, desktop files, maintainer scripts and the removal hook.
# Usage: packaging/check-packages.sh DEB RPM   (GLIBC_MAX, default 2.35)
set -uo pipefail
cd "$(dirname "$0")/.."

DEB=${1:-}
RPM=${2:-}
GLIBC_MAX=${GLIBC_MAX:-2.35}
fails=0
fail() { echo "FAIL: $*"; fails=$((fails + 1)); }
ok() { echo "ok: $*"; }

if [ ! -f "$DEB" ] || [ ! -f "$RPM" ]; then
    echo "usage: $0 DEB RPM" >&2
    exit 2
fi

LAYOUT="/usr/bin/asciiglow
/usr/share/applications/asciiglow-settings.desktop
/etc/xdg/autostart/asciiglow-daemon.desktop
/usr/share/icons/hicolor/256x256/apps/asciiglow.png
/usr/share/doc/asciiglow/README.md
/usr/share/doc/asciiglow/guide/linux.md
/usr/share/doc/asciiglow/guide/videos.md
/usr/share/doc/asciiglow/LICENSE
/usr/share/doc/asciiglow/CREDITS.md
/usr/share/doc/asciiglow/DejaVu-LICENSE
/usr/lib/asciiglow/remove-hook.sh"

has_all() { # label, listing (one path per line)
    local label=$1 listing=$2 p
    for p in $LAYOUT; do
        if printf '%s\n' "$listing" | grep -qx -- "$p"; then
            :
        else
            fail "$label is missing $p"
        fi
    done
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# .deb listing: "./usr/bin/asciiglow" -> "/usr/bin/asciiglow"
deb_list=$(dpkg-deb -c "$DEB" | awk '{print $NF}' | sed 's|^\./|/|; s|/$||')
has_all "deb" "$deb_list"
[ "$fails" -eq 0 ] && ok "deb layout"

# .rpm listing
if command -v rpm >/dev/null; then
    rpm_list=$(rpm -qlp "$RPM" 2>/dev/null)
elif command -v zstd >/dev/null && command -v cpio >/dev/null && command -v python3 >/dev/null; then
    # No rpm tool: find the zstd payload after the headers and list its cpio.
    # (7z cannot read a zstd rpm payload.)
    off=$(python3 -I -c 'import sys; d = open(sys.argv[1], "rb").read(); print(d.find(b"\x28\xb5\x2f\xfd"))' "$RPM")
    if [ "${off:--1}" -ge 0 ]; then
        rpm_list=$(tail -c +"$((off + 1))" "$RPM" | zstd -dc 2>/dev/null | cpio -t --quiet 2>/dev/null | sed 's|^\./||; s|^|/|; s|^//|/|')
    else
        rpm_list=""
    fi
else
    rpm_list=""
    echo "skip: neither rpm nor zstd+cpio+python3 found, rpm checks skipped"
fi
if [ -n "$rpm_list" ]; then
    before=$fails
    has_all "rpm" "$rpm_list"
    [ "$fails" -eq "$before" ] && ok "rpm layout"
fi

# deb metadata
ver=$(dpkg-deb -f "$DEB" Version)
want=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
case "$ver" in
    "$want"|"$want"-*) ok "deb version $ver" ;;
    *) fail "deb Version is '$ver', expected $want" ;;
esac
deps=$(dpkg-deb -f "$DEB" Depends)
case "$deps" in
    *ffmpeg*) ok "deb Depends has ffmpeg" ;;
    *) fail "deb Depends lacks ffmpeg: $deps" ;;
esac

# rpm requires ffmpeg (needs rpm)
if command -v rpm >/dev/null; then
    if rpm -qp --requires "$RPM" | grep -q ffmpeg; then ok "rpm requires ffmpeg"; else fail "rpm does not require ffmpeg"; fi
fi

# rpm header: ffmpeg dependency and the scriptlets, readable without rpm
# (the header is not compressed)
grep -qa '/usr/bin/ffmpeg' "$RPM" && ok "rpm header names /usr/bin/ffmpeg" || fail "rpm header lacks /usr/bin/ffmpeg"
grep -qa 'asciiglow/remove-hook.sh remove' "$RPM" && ok "rpm pre-uninstall scriptlet calls the hook" || fail "rpm lacks the pre-uninstall scriptlet"
grep -qa 'ASCII Glow is installed' "$RPM" && ok "rpm post-install scriptlet present" || fail "rpm lacks the post-install scriptlet"

# extract the deb and check content
mkdir -p "$work/deb"
dpkg-deb -x "$DEB" "$work/deb"
dpkg-deb -e "$DEB" "$work/deb-ctl"

bin="$work/deb/usr/bin/asciiglow"
if [ -x "$bin" ]; then
    top=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)
    if [ -z "$top" ]; then
        fail "no GLIBC_ symbols found in the binary"
    elif [ "$(printf '%s\n%s\n' "$top" "$GLIBC_MAX" | sort -V | tail -n 1)" = "$GLIBC_MAX" ]; then
        ok "highest GLIBC_$top <= $GLIBC_MAX"
    else
        fail "highest GLIBC_$top is above $GLIBC_MAX"
    fi
else
    fail "binary is not executable in the deb"
fi

grep -qx 'Exec=asciiglow --daemon' "$work/deb/etc/xdg/autostart/asciiglow-daemon.desktop" \
    && ok "daemon Exec line" || fail "daemon desktop file lacks Exec=asciiglow --daemon"
grep -qx 'TryExec=asciiglow' "$work/deb/etc/xdg/autostart/asciiglow-daemon.desktop" \
    && ok "daemon TryExec line" || fail "daemon desktop file lacks TryExec=asciiglow (a removed package would leave a dead autostart entry)"
grep -qx 'Exec=asciiglow --settings' "$work/deb/usr/share/applications/asciiglow-settings.desktop" \
    && ok "settings Exec line" || fail "settings desktop file lacks Exec=asciiglow --settings"

# maintainer scripts
for s in "$work"/deb-ctl/postinst "$work"/deb-ctl/prerm "$work/deb/usr/lib/asciiglow/remove-hook.sh" \
    packaging/linux/postinst packaging/linux/prerm packaging/linux/remove-hook.sh; do
    if [ -f "$s" ]; then
        bash -n "$s" && ok "bash -n ${s#"$work"/}" || fail "bash -n failed for $s"
    else
        fail "missing script $s"
    fi
done

# hook behaviour in a fake root
hook=packaging/linux/remove-hook.sh
root="$work/fake"
mkdir -p "$root/home/alice/.local/share/asciiglow" \
    "$root/home/bob/.local/share/asciiglow" "$root/home/bob/.local/bin" \
    "$root/home/carol/.local/share/asciiglow" \
    "$root/home/dave/.local/share/asciiglow"
marker=.local/share/asciiglow/screen-off-setup-done
touch "$root/home/alice/.local/share/asciiglow/screen_off_time.orig" \
    "$root/home/alice/$marker" \
    "$root/home/bob/.local/share/asciiglow/gnome-idle-delay.orig" \
    "$root/home/bob/$marker" \
    "$root/home/bob/.local/bin/asciiglow" \
    "$root/home/dave/$marker"
cat > "$work/passwd" <<PASSWD
root:x:0:0:root:/root:/bin/bash
alice:x:1000:1000::/home/alice:/bin/bash
bob:x:1001:1001::/home/bob:/bin/bash
carol:x:1002:1002::/home/carol:/bin/bash
dave:x:1003:1003::/home/dave:/bin/bash
nobody:x:65534:65534::/home/nobody:/usr/sbin/nologin
PASSWD
before=$(find "$root" | sort | xargs -d '\n' stat -c '%n %s %Y')

out=$(HOOK_TEST_PASSWD="$work/passwd" HOOK_TEST_ROOT="$root" sh "$hook" upgrade 2>&1); rc=$?
after=$(find "$root" | sort | xargs -d '\n' stat -c '%n %s %Y')
[ "$rc" -eq 0 ] && ok "hook upgrade exits 0" || fail "hook upgrade exited $rc"
[ "$before" = "$after" ] && ok "hook upgrade touches nothing" || fail "hook upgrade changed files"
printf '%s\n' "$out" | grep -qi 'restore' && fail "hook upgrade did restore work: $out" || ok "hook upgrade restores nothing"
printf '%s\n' "$out" | grep -qi 'forget' && fail "hook upgrade forgot setup: $out" || ok "hook upgrade forgets no setup"
[ -e "$root/home/alice/$marker" ] && [ -e "$root/home/bob/$marker" ] && [ -e "$root/home/dave/$marker" ] \
    && ok "hook upgrade keeps the setup markers" || fail "hook upgrade removed a setup marker"

out=$(HOOK_TEST_PASSWD="$work/passwd" HOOK_TEST_ROOT="$root" sh "$hook" remove 2>&1); rc=$?
[ "$rc" -eq 0 ] && ok "hook remove exits 0" || fail "hook remove exited $rc"
printf '%s\n' "$out" | grep -qx 'would restore: alice' && ok "hook restores alice" || fail "hook did not restore alice: $out"
printf '%s\n' "$out" | grep -qx 'would forget setup: alice' && ok "hook forgets alice's setup" || fail "hook did not forget alice's setup: $out"
printf '%s\n' "$out" | grep -qx 'would forget setup: dave' && ok "hook forgets dave's setup (marker only)" || fail "hook did not forget dave's setup: $out"
printf '%s\n' "$out" | grep -qx 'would restore: dave' && fail "hook restored dave (no .orig)" || ok "hook does not restore dave"
[ ! -e "$root/home/alice/$marker" ] && [ ! -e "$root/home/dave/$marker" ] \
    && ok "hook remove deleted the setup markers" || fail "hook remove left a setup marker"
[ -e "$root/home/bob/$marker" ] && ok "hook remove keeps bob's marker" || fail "hook remove deleted bob's marker (has ~/.local/bin/asciiglow)"
printf '%s\n' "$out" | grep -q 'bob' && fail "hook did not skip bob (has ~/.local/bin/asciiglow)" || ok "hook skips bob"
printf '%s\n' "$out" | grep -q 'carol' && fail "hook handled carol (no .orig)" || ok "hook skips carol"
printf '%s\n' "$out" | grep -qxF 'If your screen-off time was not put back, run: asciiglow --restore-screen-off' \
    && ok "hook prints fallback line" || fail "hook lacks the fallback line"

# postinst must return 0 under sh -e even when its helper tools fail
stub="$work/stub"; mkdir -p "$stub"
for t in update-desktop-database gtk-update-icon-cache; do
    printf '#!/bin/sh\nexit 1\n' > "$stub/$t"; chmod +x "$stub/$t"
done
PATH="$stub:$PATH" sh -e packaging/linux/postinst configure >/dev/null 2>&1 \
    && ok "postinst returns 0 when update-desktop-database fails" || fail "postinst fails when helper tools fail"

# post-install lines
out=$(sh packaging/linux/postinst configure 2>&1); rc=$?
[ "$rc" -eq 0 ] && ok "postinst exits 0" || fail "postinst exited $rc"
printf '%s\n' "$out" | grep -qxF 'ASCII Glow is installed. Log out and back in to start it (or run: asciiglow --daemon &).' \
    && ok "postinst line 1" || fail "postinst line 1 missing"
printf '%s\n' "$out" | grep -qxF 'If you installed ASCII Glow with install.sh before, run its uninstall.sh first so the package version is used.' \
    && ok "postinst line 2" || fail "postinst line 2 missing"

if [ "$fails" -eq 0 ]; then
    echo "All checks passed."
else
    echo "$fails check(s) failed."
    exit 1
fi
