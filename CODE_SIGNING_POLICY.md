# Code signing policy

Windows releases are code-signed from version 0.5.2, with a Certum Open Source
Code Signing certificate. Earlier releases are not signed.

## What is signed

The Windows release (`asciiglow-windows.zip` on the
[Releases](https://github.com/Nibdi/asciiglow/releases) page): the screensaver
`asciiglow.scr` and the scripts `install.ps1` and `uninstall.ps1`.

They are built from this repository by GitHub Actions on GitHub-hosted runners
(`.github/workflows/windows-release.yml`). The maintainer then downloads that
build, signs it with `packaging/sign-windows.ps1` and uploads it to the release.
The private key stays with Certum; using it takes a login code from the
maintainer's phone. Nothing built on a personal machine is signed.

To check a file: right-click it, Properties, Digital Signatures. The signer
name starts with "Open Source Developer".

## Team roles

- Committers and reviewers: [Nibdi](https://github.com/Nibdi)
- Approvers: [Nibdi](https://github.com/Nibdi)

Changes from people outside the team (pull requests) are reviewed by a team
member before they are merged. Every release is signed by hand by an approver.

## Privacy policy

ASCII Glow sends no personal data and has no telemetry. It goes online only for
updates, and only to GitHub:

- When the settings window opens, or when you press "Check for updates", it asks
  GitHub for the latest release of ASCII Glow.
- When you press Update, it downloads that release from GitHub.

On Windows the installer can also install ffmpeg with winget, only if you
answer yes when it asks.
