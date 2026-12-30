# Releases

Releases are GitHub releases of this repository: a tag `vX.Y.Z`, notes, and one archive per system. The `release` workflow ([.github/workflows/release.yml](../.github/workflows/release.yml)) builds and publishes them on GitHub's hosted runners. It is started by hand.

```bash
gh workflow run release --ref main                    # releases main's newest commit
gh workflow run release --ref main -f dry_run=true    # builds everything, writes the notes, publishes nothing
gh workflow run release --ref my-branch               # off main: always a dry run
```

## What a run does

1. **decide** names the release and writes its notes (`tools/release.sh`). The notes are shown in the run's summary.
2. **test** runs `cargo test --workspace` on Linux.
3. **build** compiles the app for Linux x86_64, macOS Apple Silicon, macOS Intel and Windows x64, and packages each.
4. **publish** creates the tag and the release with the archives and `SHA256SUMS`. It runs only on main, only when tests and all four builds passed, and not in a dry run.

## Versions

The release line is `MAJOR.MINOR` of `[workspace.package] version` in `Cargo.toml`. Each release is the next patch on that line: `v0.1.0`, `v0.1.1`, and so on. The workflow gives the build its version, so there are no version bump commits and the patch number in `Cargo.toml` stays `0`.

To start a new line, change the version in `Cargo.toml` to `0.2.0`. The next release is `v0.2.0`.

## Notes

The notes list the commits since the previous tag by their titles, so a commit's title is written as `kind: what changed`, with an optional area: `feat(cookies): add a cookie jar`.

| Title starts with | In the notes |
| --- | --- |
| `feat:` | under **New** |
| `fix:` | under **Fixed** |
| `docs:`, `ci:`, `chore:`, `refactor:`, `test:`, anything else | left out |

The prefix is cut and the first letter capitalised: `fix: crash on an empty body` becomes "Crash on an empty body". Use `feat:` and `fix:` only for what a person using the app notices, and word the title for them. Work on the code alone (unused imports, a renamed module, agent docs) goes under `chore:`, `refactor:` or `docs:`.

To see the notes before releasing:

```bash
tools/release.sh next-tag
tools/release.sh notes v0.1.0 HEAD /tmp/notes && cat /tmp/notes/body.md
```

## Files

| System | File | Inside |
| --- | --- | --- |
| Linux x86_64 | `rest-manager-linux-x86_64.tar.gz` | `rest-manager` |
| macOS Apple Silicon | `rest-manager-macos-arm64.zip` | `REST Manager.app` |
| macOS Intel | `rest-manager-macos-x64.zip` | `REST Manager.app` |
| Windows x64 | `rest-manager-windows-x64.zip` | `rest-manager.exe` |

Nothing is signed with a certificate. The macOS app is signed ad hoc and not notarized, so a downloaded copy needs `xattr -dr com.apple.quarantine "/Applications/REST Manager.app"` before its first start. Windows shows a SmartScreen warning.
