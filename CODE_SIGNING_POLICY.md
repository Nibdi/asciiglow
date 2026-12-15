# Code signing policy

Windows releases are code-signed from version 0.5.2, with a Certum Open Source
Code Signing certificate. Earlier releases are not signed.

## What is signed

The Windows release on the
[Releases](https://github.com/Nibdi/asciiglow/releases) page:

- `asciiglow-setup.exe` (from version 0.6.0), the program inside it and its
  uninstaller.
- In `asciiglow-windows.zip`: the screensaver `asciiglow.scr` and the scripts
  `install.ps1` and `uninstall.ps1`.

The program is built from this repository by GitHub Actions on GitHub-hosted
runners (`.github/workflows/windows-release.yml`). The maintainer then downloads
that build to a virtual machine used only for signing and runs
`packaging/sign-windows.ps1`. The script checks that the files are the ones
GitHub built, signs the program, packs it into `asciiglow-setup.exe` with
[Inno Setup](https://jrsoftware.org/isinfo.php) and `packaging/asciiglow-setup.iss`,
and signs setup and its uninstaller. The program has to be signed before it is
packed, which is why setup is not packed on GitHub. No program code is compiled
on a personal machine.

The private key stays with Certum; using it takes a login code from the
maintainer's phone.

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

On Windows, setup can also download ffmpeg from its Windows builds on GitHub
(github.com/GyanD/codexffmpeg), only if you leave that box ticked. `install.cmd`
in the zip uses winget for that, only if you answer yes when it asks.
