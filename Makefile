# Makefile for Rust project

CARGO = cargo

.PHONY: all fmt check check-fmt clippy clippy-fix build release clean test check-all

all: release

fmt:
	@$(CARGO) +nightly fmt

check:
	@$(CARGO) check

check-fmt:
	@$(CARGO) +nightly fmt -- --check

clippy:
	@$(CARGO) clippy

clippy-fix:
	@$(CARGO) clippy --fix --allow-dirty

build:
	@$(CARGO) build

release:
	@$(CARGO) build --release

clean:
	@$(CARGO) clean

test:
	@$(CARGO) test

test-requirements:
	mkdir -p tests/spool

test-original: test-requirements
	cd tests && ./tests.sh "$(shell which anacron)"

test-anacron-rs:
	cd tests && ./tests.sh "../target/release/anacron-rs"

check-all: check check-fmt clippy test
