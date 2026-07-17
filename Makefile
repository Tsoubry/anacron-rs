# Makefile for Rust project

CARGO = cargo

.PHONY: all fmt check check-fmt clippy clippy-fix build debug release release-small clean test check-all

all: release

fmt:
	@$(CARGO) +nightly fmt

check:
	@$(CARGO) check

check-fmt:
	@$(CARGO) +nightly fmt -- --check

clippy:
	@$(CARGO) clippy --all-targets -- -D warnings

clippy-fix:
	@$(CARGO) clippy --fix --allow-dirty

build:
	@$(CARGO) build

debug:
	@$(CARGO) build --profile debug-opt

release:
	@$(CARGO) build --release

release-small:
	# This requires nightly, and also `rustup component add rust-src --toolchain nightly`
	RUSTFLAGS="-Zlocation-detail=none" $(CARGO) +nightly build \
        -Z build-std=std,panic_unwind \
        -Z build-std-features="optimize_for_size" \
        --target x86_64-unknown-linux-gnu --release

musl:
	@$(CARGO) build --release --target x86_64-unknown-linux-musl

clean:
	@$(CARGO) clean

test:
	@$(CARGO) test

check-all: check check-fmt clippy test
