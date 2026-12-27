.PHONY: build build-go install build-rust test-rust

build:
	cargo build -p axctl --release
	cp target/release/axctl axctl

build-go:
	go build -o axctl .

build-rust: build

test-rust:
	cargo test --workspace

install: build
	sudo install axctl /usr/local/bin/axctl
	@target=$${SUDO_USER:-$$(id -un)}; \
	if [ "$$target" != "root" ]; then \
		for group in video i2c; do \
			getent group $$group >/dev/null 2>&1 || sudo groupadd --system $$group; \
			if ! id -nG $$target | tr ' ' '\n' | grep -qx $$group; then \
				sudo usermod -aG $$group $$target && echo "Added $$target to the '$$group' group (brightness permissions)." || echo "Warning: could not add $$target to the '$$group' group."; \
			fi; \
		done; \
		sudo chgrp i2c /dev/i2c-* 2>/dev/null || true; \
		sudo chgrp video /sys/class/backlight/*/brightness 2>/dev/null || true; \
		echo "Log out and back in for brightness group permissions to take effect."; \
	fi
	rm -f axctl
