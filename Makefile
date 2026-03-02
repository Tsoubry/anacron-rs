# Makefile for Rust project

CARGO = cargo

.PHONY: all fmt build release clean test

all: release

fmt:
	@cargo +nightly fmt

build:
	@$(CARGO) build

release:
	@$(CARGO) build --release

clean:
	@$(CARGO) clean

test:
	@$(CARGO) test
