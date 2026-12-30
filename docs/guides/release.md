# Releasing

How a desktop release is cut (FATE-65, spec 07b §11). Playtest pre-releases
(FATE-116, [Playtest](playtest.md)) stay as they are: a manual run of
**Playtest builds** from the Actions tab. A release is a tag.

## Steps

1. Set the version in `Cargo.toml` (`[workspace.package] version`), in its
   own PR. Every binary prints it with `--print-version`.
2. Write the release notes in `docs/releases/v<version>.md` (see
   [Releases](../releases/index.md)), in the same PR or before the tag.
3. Once that is merged, tag the merge commit and push the tag:

    ```sh
    git tag v0.2.0 origin/main && git push origin v0.2.0
    ```

4. **Release** (`.github/workflows/release.yml`) checks that the tag matches
   the workspace version, builds and checks the three packages and makes a
   **draft** release with them and `SHA256SUMS`. The notes are the page
   from step 2, then GitHub's list of the pull requests merged since the
   last `v*` release.
5. Download each package on a clean machine or VM, check it launches to the
   title menu, and record that in the release PR. Then publish the draft.

```mermaid
flowchart LR
  tag["git push origin v0.2.0"] --> ver["version: tag = Cargo.toml"]
  ver --> mac["package (macos)<br/>universal .app, ad-hoc signed, .dmg"]
  ver --> win["package (windows)<br/>x86_64 .zip"]
  ver --> lin["package (linux)<br/>x86_64 AppImage"]
  mac --> draft["draft release<br/>+ SHA256SUMS + notes"]
  win --> draft
  lin --> draft
  draft --> check["launch each on a clean machine"] --> pub["publish"]
```

## When the packages are built

**Release** also checks the packaging without making a release. It makes the
playtest package from the same build, so **Playtest builds** has no
pull-request run of its own: GitHub's macOS runners are scarce, and building
the macOS app in both workflows left jobs that no runner ever picked up. The
release packages are the run's artefacts.

| Trigger | Packages |
| --- | --- |
| A `v*` tag, or **Release** run by hand | all three |
| A push to `main` that changes the packaging files | all three |
| A pull request that changes the packaging files | all three |
| Any other pull request with the `package-macos` label | macOS |
| Any other push or pull request | none |

The packaging files are `release.yml`, `playtest.yml`,
`scripts/package-desktop.sh`, `scripts/build-pak.sh` and `crates/pak/`. None
of these checks is required to merge.

## The packages

| OS | File | Inside | How to start |
| --- | --- | --- | --- |
| macOS 11+ (Apple silicon and Intel) | `fate-<v>-macos.dmg` | `Fate.app` (universal: `lipo` of arm64 and x86_64), a link to Applications, `README.txt`, `CREDITS.md` | Drag Fate to Applications. The first time, right-click it and choose Open. |
| Windows x86_64 | `fate-<v>-windows-x86_64.zip` | `fate-client-native.exe`, `Play Fate.bat`, [`fate.pak`](../specs/asset-pack.md), `README.txt`, `CREDITS.md` | Unzip and double-click **Play Fate.bat**. If SmartScreen warns, choose More info, then Run anyway. |
| Linux x86_64 | `fate-<v>-linux-x86_64.AppImage`, with `README.txt` and `CREDITS.md` beside it | the binary and `fate.pak` (both also inside) | `chmod +x` it and run it. It needs Vulkan drivers and libudev. |

`scripts/package-desktop.sh` builds all of them. With `RELEASE_VERSION` set
it makes these release packages, and without it the playtest ones. Every
launcher starts the client with `--playtest` (the title menu, and saves in
the per-user data folder). Extra arguments pass through to the client. So the
server address or join flag from the netcode lane will work from a terminal
(`Fate.app/Contents/MacOS/Fate --flag`, `Play Fate.bat --flag`,
`./fate-….AppImage --flag`) without repackaging. The workflow fails if any
package is over spec 07b's 300 MB.

## Signing

| OS | What we do | Free? | What full signing would need |
| --- | --- | --- | --- |
| macOS | Ad-hoc signature (`codesign --sign -`), checked with `codesign --verify --deep --strict` | Yes | **Notarisation needs the Apple Developer Program** (paid, yearly) and a Developer ID certificate. Without it Gatekeeper asks once (right-click, Open). Spec 07b puts notarisation in Phase 6. |
| Windows | Unsigned | — | **An Authenticode code-signing certificate** (paid, from a certificate authority or a cloud signing service). Without one SmartScreen warns until the file builds a reputation. |
| Linux | Unsigned AppImage, with `SHA256SUMS` on the release | Yes | Nothing is needed. An AppImage can carry a GPG signature (free), which we have not added. |

`SHA256SUMS` covers every file on the release, so a download can be checked
with `shasum -a 256 -c SHA256SUMS` (macOS) or `sha256sum -c SHA256SUMS`.

!!! warning "Differences from Plane (FATE-65)"
    - **No `cargo xtask dist` yet.** The packaging stays in
      `scripts/package-desktop.sh`, which the playtest builds already use, so
      both kinds of build come from one script. An xtask crate can wrap it
      later if it needs logic that shell handles badly.
    - **The release is a draft** until someone checks the three packages
      launch, which is the item's manual acceptance step. Plane says CI
      publishes them.
    - **The app icon is the logo on a square canvas** for the AppImage. A
      proper app icon (macOS `.icns`, the Windows exe icon) is a 2D-art item.
