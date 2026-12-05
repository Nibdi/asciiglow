# Code signing policy

**Status:** releases are not code-signed yet. This policy describes how
signing works once a certificate is in place: the release workflow already
signs the Windows release when signing is set up.

## What is signed

The Windows release (`asciiglow-windows.zip` on the
[Releases](https://github.com/Nibdi/asciiglow/releases) page): the screensaver
`asciiglow.scr` and the scripts `install.ps1` and `uninstall.ps1`. They are
built from this repository by GitHub Actions on GitHub-hosted runners
(`.github/workflows/windows-release.yml`) and sent to the signing service from there.
Nothing built on a personal machine is signed.

## Team roles

- Committers and reviewers: [Nibdi](https://github.com/Nibdi)
- Approvers: [Nibdi](https://github.com/Nibdi)

Changes from people outside the team (pull requests) are reviewed by a team
member before they are merged. Every signing request for a release is approved
by hand by an approver.

## Privacy policy

This program will not transfer any information to other networked systems
unless specifically requested by the user or the person installing or
operating it.

The only network use is the "Check for updates" button in Settings: when you
click it, the program asks GitHub for the latest release of ASCII Glow.
On Windows the installer can also install ffmpeg with winget, only if you
answer yes when it asks.
