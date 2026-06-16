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
	RUSTFLAGS="-Zlocation-detail=none" cargo +nightly build \
        -Z build-std=std,panic_unwind \
        -Z build-std-features="optimize_for_size" \
        --target x86_64-unknown-linux-gnu --release

clean:
	@$(CARGO) clean

package: release-small
	zip -j -o target/anacron-rs.zip target/x86_64-unknown-linux-gnu/release/anacron-rs

test:
	@$(CARGO) test

test-requirements:
	mkdir -p tests/spool

test-original: test-requirements
	cd tests && ./tests.sh "$(shell which anacron)"

test-anacron-rs:
	cd tests && ./tests.sh "../target/release/anacron-rs"

check-all: check check-fmt clippy test
