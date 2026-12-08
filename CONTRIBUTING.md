# Contributing

Use rustup on Linux or macOS; it installs the toolchain, rustfmt and Clippy pinned in
`rust-toolchain.toml`, which CI and releases also use and Dependabot updates. `rust-version`
in `Cargo.toml` is the minimum for building from source. Start with `make check`; no
account, agent CLI or live hc is needed. Unix sockets and local process signals must be
available to the test process.

For a behavior change, add a test that distinguishes correct recovery from a
failure: wrong session selection, nested ownership, normal exit, shutdown,
terminal reuse, or duplicate launch. Avoid tests that merely repeat the code.
Use synthetic session IDs and temporary directories, never personal transcripts.

Harness contributions should include process/argv fixtures, hook JSON fixtures,
transcript validation tests, and exact resume argv assertions. Run the relevant
integration tests against a private hc. The included Claude fixture covers native
and npm process trees; it does not require a real Claude account.

See [adding harnesses](docs/adding-harnesses.md) for the extension contract and
[testing](docs/testing.md) for CI and manual reboot validation. A real agent test
is separate evidence; do not label fixture tests as real-agent support.

Before sending a change:

```sh
make check
HC_BIN=/path/to/hc make integration
```

Describe the user-visible behavior, the regression covered, and tests actually
run. Do not include records, installer backups, credentials, or agent histories.
