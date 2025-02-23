# Makefile for Rust project

CARGO = cargo

.PHONY: all fmt build release clean

all: release

fmt:
	@cargo +nightly fmt

build:
	@$(CARGO) build

release:
	@$(CARGO) build --release

clean:
	@$(CARGO) clean
