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
	
# TODO: integration tests

check-all: check check-fmt clippy test
