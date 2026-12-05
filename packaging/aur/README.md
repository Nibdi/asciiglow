# AUR package: asciiglow-bin

Repackages the release `.deb` for Arch. Files here:

- `PKGBUILD`, `asciiglow-bin.install`: the recipe and the install hooks
  (they mirror `packaging/linux/postinst` and `prerm`).
- `.SRCINFO`: written by hand in the `makepkg --printsrcinfo` format. Regenerate
  it with `makepkg --printsrcinfo > .SRCINFO` on an Arch machine before pushing.

## Checksum warning

The `sha256sums` in the PKGBUILD is the checksum of the LOCAL
`target/debian/asciiglow_0.5.0-1_amd64.deb`, because the v0.5.0 release did not
exist yet. CI builds a different `.deb` (different bytes), so the checksum will
NOT match the release asset. Before publishing, run `updpkgsums` in this folder
(it downloads the real release asset and rewrites `sha256sums`), then
regenerate `.SRCINFO`.

## namcap

Expected namcap warnings: implicit dependencies, and ffmpeg, wayland and vulkan-icd-loader "may not be needed". They are used at run time (ffmpeg is run as a program, wayland and vulkan are loaded dynamically), so they stay.

## Publish the first time

1. Make an account on https://aur.archlinux.org and add your SSH public key in
   the account settings.
2. Clone the empty package repo:
   `git clone ssh://aur@aur.archlinux.org/asciiglow-bin.git`
3. Copy `PKGBUILD`, `asciiglow-bin.install` and `.SRCINFO` into it.
4. Check it builds: `makepkg -si` (and `namcap PKGBUILD *.pkg.tar.zst`).
5. `git add PKGBUILD asciiglow-bin.install .SRCINFO`, commit
   (`git commit -m "Initial import, 0.5.0"`), then `git push`.

## Update for a new release

1. Publish the GitHub release first (the `.deb` must exist at the source URL).
2. In the AUR clone, set `pkgver` to the new version and `pkgrel=1`.
3. `updpkgsums`
4. `makepkg --printsrcinfo > .SRCINFO`
5. `makepkg -si` to test, then commit and push.

Keep this folder in step with the AUR copy.
