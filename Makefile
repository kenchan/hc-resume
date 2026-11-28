.PHONY: test reference-test integration check release
PYTHON ?= python3
CARGO ?= cargo
HC_RESUME_BIN ?= $(CURDIR)/target/debug/hc-resume

test:
	$(CARGO) test --locked

reference-test:
	$(PYTHON) -m unittest discover -s tests/reference -v

integration:
	$(CARGO) build --locked
	HC_RESUME_BIN="$(HC_RESUME_BIN)" $(PYTHON) tests/integration/integration_test.py
	HC_RESUME_BIN="$(HC_RESUME_BIN)" $(PYTHON) tests/integration/claude_hook_integration_test.py
	HC_RESUME_BIN="$(HC_RESUME_BIN)" $(PYTHON) tests/integration/prompt_hook_integration_test.py

check: test reference-test
	HC_RESUME_BIN="$(HC_RESUME_BIN)" $(PYTHON) tests/regression_test.py
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings

release:
	$(PYTHON) scripts/build-release.py --cargo "$(CARGO)"
