.PHONY: test integration check release
PYTHON ?= python3
CARGO ?= cargo

test:
	$(CARGO) test --locked

integration:
	$(CARGO) test --locked --test integration -- --ignored --test-threads=1

check: test
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings

release:
	$(PYTHON) scripts/build-release.py --cargo "$(CARGO)"
