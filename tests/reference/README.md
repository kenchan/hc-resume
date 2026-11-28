# Frozen Python reference

These are the pre-Rust runtime, installer, harness adapters and their tests.
They are retained as an executable migration specification, not shipped runtime.
Run from repository root:

    python3 -m unittest discover -s tests/reference -v

`test_spec.py` shares recovery cases with Rust. Its monitor cases document the
retired monitor; see the intentional differences in `docs/testing.md`. The original installer tests now
point at this directory. The original packaging metadata is retained for history;
the production package is defined by the root Cargo.toml.
