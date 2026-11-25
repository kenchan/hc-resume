# Releasing

The first public version is 0.1.0. Internal development version labels are not
public release history.

1. Set Cargo.toml and the hc-resume entry in Cargo.lock to the release version.
   Update CHANGELOG.md and docs/release-notes.md.
2. Run `make check` and the isolated `HC_BIN=/path/to/hc make integration`.
   For the first release, confirm the latest fixes survive a real Codex reboot
   and that a clean user can install/uninstall using the documented procedure.
3. Commit the intended source/docs/workflow files and push the branch. Confirm
   hosted CI succeeds. Optionally dispatch **Release** on that branch: it builds
   both architectures and saves artifacts without creating a GitHub Release.
4. Push the matching tag (`v0.1.0` for this release). The Release workflow checks
   the tag against Cargo.toml, runs the existing checks on native x86_64 and ARM64
   runners, builds both binaries, smoke-tests packaged archives, and publishes
   an alpha GitHub Release with SHA256SUMS. It requires no personal access token.

Builds use Rust 1.100.0, Cargo.lock and Ubuntu 22.04 runners. Published binaries
are GNU/glibc builds intended for Ubuntu 22.04 or newer compatible distributions;
for older libc or other Linux distributions, build from source. This does not
claim bit-for-bit reproducible builds. BUILD.json records the source commit and
build host libc. Each archive includes only an explicit list of binary/docs/license
files, never recovery records, hooks, credentials or development artifacts.

Local archive smoke test (run on the corresponding architecture):

```sh
make release
python3 scripts/package-release.py --target aarch64-unknown-linux-gnu --tag v0.1.0
```

Local archives reflect the local machine's libc; they are not substitutes for
the official runner-built assets. Old Python wheels in ignored `dist/` are not
release inputs. The workflow uploads only `dist/release/` from a clean checkout.

The initial release is alpha: actual Claude validation and more Linux variants
can follow without expanding the first release's test matrix. macOS, crates.io
publication, package-manager integration and signing/attestations are not part
of this initial workflow.

Release builds remap compiler paths to generic `/build/` paths. Packaging rejects
binaries containing the current builder's home or checkout path. It collects
the locked Linux dependency license/notice texts and the Rust standard-library
copyright document. New/unreviewed crate license expressions fail packaging
until their terms and accompanying texts have been reviewed.
