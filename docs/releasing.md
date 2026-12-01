# Releasing

Releases are made with [tagpr](https://github.com/Songmu/tagpr). Nothing is
built, tagged or uploaded from a developer machine.

## Flow

1. Every push to `main` runs `.github/workflows/tagpr.yml`. tagpr opens or
   updates a release pull request that bumps the version in Cargo.toml (and
   Cargo.lock through `cargo update --workspace`) and adds an entry generated
   from the merged pull requests to CHANGELOG.md.
2. Approve the pending CI runs on the release pull request. It is created with
   `GITHUB_TOKEN`, so its `pull_request` workflows wait for approval from a
   user with write access. The required checks must pass before it can be
   merged.
3. Review the proposed version and the changelog entry, then merge. tagpr
   tags the merge commit and creates a draft GitHub Release with the generated
   notes. The same workflow then builds and tests all four targets from the
   tag (Linux and macOS, x86_64 and ARM64), attaches the archives and
   `SHA256SUMS` to the draft, and publishes it. Publishing requires all four
   archives, built from the commit the tag still points at.
   Versions below 1.0 are marked pre-release.

## Choosing the version

tagpr proposes a patch release by default. Add `tagpr:minor` or `tagpr:major`
to the release pull request, or label merged pull requests `minor` or `major`,
for a larger bump. A version edited directly in Cargo.toml on the release pull
request takes precedence over labels; commit the matching Cargo.lock with it
(`cargo update --workspace`), since tagpr does not rerun on the release branch
and the `--locked` checks fail otherwise.

The first release is v0.2.0: no tag exists yet, so tagpr starts from v0.0.0,
finds no `0.0.0` to rewrite in Cargo.toml and keeps its 0.2.0. Its changelog
entry covers every pull request since the first commit. Confirm the release
pull request proposes v0.2.0 before merging it.

## Recovery

If `build` or `publish` fails after tagging, the release stays a draft. Re-run
the failed jobs, or run the **tagpr** workflow manually with the tag (for
example `v0.2.0`): a manual run skips tagpr, builds that tag and publishes its
draft. A release that is already published is left as is. Never move a
published tag; release a fix under the next version instead.

## Repository settings

- **Settings > Actions > General > Workflow permissions**: keep the default
  read-only, and enable "Allow GitHub Actions to create and approve pull
  requests" so tagpr can open the release pull request.
- **Branch protection on `main`**: require the `actions-lock`, `unit`,
  `integration`, `unit-macos` and `integration-macos` checks.

The workflow uses only `GITHUB_TOKEN`, without a GitHub App or personal access
token. Its default permissions are empty. The tagpr job may write contents
and pull requests, and the publish job may write contents; both can therefore
change releases. tagpr creates the draft release, and publish uploads the
assets and publishes it. Every action, including transitive ones, is pinned to
a commit in `.github/workflows/actions.lock` (see
[CONTRIBUTING.md](../CONTRIBUTING.md#github-actions)). Runs are queued, never
cancelled, so a merge during a release waits for it.

## What the build does

Each build job checks out the tag, runs `make check`, builds with
`cargo build --release --locked` for its target on a runner of that OS and
architecture, and requires `hc-resume --version` to match the tag. The archive
`hc-resume-<tag>-<target>.tar.gz` contains the binary and LICENSE in one
directory, with a `.sha256` file beside it; the documentation stays on GitHub. Release builds are
not dry-run in the Tests workflow; `unit` and `unit-macos` cover the code on
Linux x86_64 and macOS ARM64.

Published binaries are GNU/glibc builds from Ubuntu 22.04 runners, intended for
Ubuntu 22.04 or newer compatible distributions; for older libc or other Linux
distributions, build from source. macOS binaries come from GitHub's
`macos-latest` (ARM64) and `macos-15-intel` (x86_64) runners with Rust's
default minimum macOS version (11.0 on ARM64, 10.12 on x86_64). The ARM64
binary carries the linker's ad-hoc signature, which Apple Silicon requires;
the x86_64 binary is unsigned. Neither is Developer ID signed or notarized: an
archive downloaded with a browser is quarantined, so remove that attribute
(`xattr -d com.apple.quarantine hc-resume`) after verifying its checksum, or
fetch it with `curl`. Builds are not claimed to be reproducible. crates.io publication,
package managers and signing/attestations are not part of this workflow.
