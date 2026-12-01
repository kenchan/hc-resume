.PHONY: test integration check
CARGO ?= cargo

test:
	$(CARGO) test --locked

integration:
	$(CARGO) test --locked --test integration -- --ignored --test-threads=1

check: test
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings
