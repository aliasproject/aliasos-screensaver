PREFIX ?= /usr/local
BIN := aliasos-screensaver

.PHONY: all build check test clippy benchmark install clean

all: build

build:
	cargo build --release

check: test clippy

test:
	cargo test

clippy:
	cargo clippy --all-targets -- -D warnings

benchmark:
	cargo bench --bench bench

install: build
	install -Dm755 target/release/$(BIN) $(DESTDIR)$(PREFIX)/bin/$(BIN)

clean:
	cargo clean
