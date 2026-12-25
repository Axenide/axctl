#!/usr/bin/env bash
set -euo pipefail

if [[ -f /etc/os-release ]]; then
	. /etc/os-release
	if [[ "${ID:-}" == "nixos" || "${NAME:-}" == "NixOS" ]]; then
		if command -v nix >/dev/null 2>&1; then
			echo "NixOS detected; installing via nix profile."
			nix profile add github:Axenide/axctl
			echo "Brightness permissions on NixOS: add 'video' and 'i2c' to users.users.<name>.extraGroups and set hardware.i2c.enable = true, then log out and back in."
			exit 0
		fi
		echo "NixOS detected but nix command is unavailable."
		exit 1
	fi
fi

if [[ -f /etc/NIXOS ]]; then
	if command -v nix >/dev/null 2>&1; then
		echo "NixOS detected; installing via nix profile."
		nix profile add github:Axenide/axctl
		echo "Brightness permissions on NixOS: add 'video' and 'i2c' to users.users.<name>.extraGroups and set hardware.i2c.enable = true, then log out and back in."
		exit 0
	fi
	echo "NixOS detected but nix command is unavailable."
	exit 1
fi

os="$(uname -s)"
arch="$(uname -m)"

if [[ "$os" != "Linux" ]]; then
	echo "Unsupported OS: $os"
	exit 1
fi

target_user() {
	if [[ $EUID -eq 0 ]]; then
		printf '%s' "${SUDO_USER:-}"
	else
		printf '%s' "${USER:-}"
	fi
}

privilege_prefix() {
	if [[ $EUID -eq 0 ]]; then
		return 0
	fi
	if command -v sudo >/dev/null 2>&1; then
		printf 'sudo'
		return 0
	fi
	return 1
}

ensure_group() {
	local group="$1" reason="$2"
	local target
	target="$(target_user)"
	if [[ -z "$target" || "$target" == "root" ]]; then
		return 0
	fi
	if id -nG "$target" 2>/dev/null | tr ' ' '\n' | grep -qwx "$group"; then
		return 0
	fi
	local sudo=""
	if ! sudo="$(privilege_prefix)"; then
		echo "Warning: cannot add $target to the '$group' group (sudo unavailable)."
		echo "$reason — see the README."
		return 0
	fi
	if ! getent group "$group" >/dev/null 2>&1; then
		$sudo groupadd --system "$group"
	fi
	if $sudo usermod -aG "$group" "$target" 2>/dev/null; then
		echo "Added $target to the '$group' group ($reason)."
		echo "Log out and back in for the change to take effect."
	else
		echo "Warning: could not add $target to the '$group' group."
		echo "$reason — see the README."
	fi
	return 0
}

apply_current_device_groups() {
	local sudo=""
	if ! sudo="$(privilege_prefix)"; then
		return 0
	fi
	if getent group i2c >/dev/null 2>&1 && compgen -G "/dev/i2c-*" >/dev/null; then
		$sudo chgrp i2c /dev/i2c-* 2>/dev/null || true
	fi
	if getent group video >/dev/null 2>&1 && compgen -G "/sys/class/backlight/*/brightness" >/dev/null; then
		$sudo chgrp video /sys/class/backlight/*/brightness 2>/dev/null || true
	fi
	return 0
}

ensure_group input "needed for modifier-alone binds"
ensure_group video "needed to set internal-panel brightness via sysfs"
ensure_group i2c "needed for external-monitor brightness over DDC/CI (/dev/i2c-*)"
apply_current_device_groups

case "$arch" in
x86_64)
	asset="axctl_linux_amd64"
	;;
i386 | i686)
	asset="axctl_linux_386"
	;;
aarch64)
	asset="axctl_linux_arm64"
	;;
armv7l | armv7 | armv6l)
	asset="axctl_linux_armv7"
	;;
*)
	echo "Unsupported architecture: $arch"
	exit 1
	;;
esac

release_api="https://api.github.com/repos/Axenide/axctl/releases/latest"
latest_tag="$(curl -fsL "$release_api" | grep -E '"tag_name"\s*:' | head -n1 | sed -E 's/.*"tag_name"\s*:\s*"([^"]+)".*/\1/')"
if [[ -z "$latest_tag" ]]; then
	echo "Unable to determine latest release tag."
	exit 1
fi

normalize_version() {
	echo "$1" | sed -E 's/^v//' | grep -Eo '[0-9]+(\.[0-9]+)*' | head -n1 || true
}

latest_version="$(normalize_version "$latest_tag")"
if [[ -z "$latest_version" ]]; then
	echo "Unable to parse latest version from tag: $latest_tag"
	exit 1
fi

if command -v axctl >/dev/null 2>&1; then
	current_raw="$(axctl --version 2>/dev/null || true)"
	current_version="$(normalize_version "$current_raw")"
	if [[ -n "$current_version" ]]; then
		if [[ "$(printf '%s\n%s\n' "$current_version" "$latest_version" | sort -V | head -n1)" == "$latest_version" ]]; then
			echo "already up to date ($current_version)"
			exit 0
		fi
	fi
fi

url="https://github.com/Axenide/axctl/releases/download/${latest_tag}/${asset}"
tmp="$(mktemp)"

cleanup() {
	rm -f "$tmp"
}
trap cleanup EXIT

echo "Downloading $asset (${latest_tag})..."
curl -fL "$url" -o "$tmp"

if [[ $EUID -ne 0 ]]; then
	if command -v sudo >/dev/null 2>&1; then
		sudo install -m 755 "$tmp" /usr/local/bin/axctl
	else
		echo "sudo is required to install to /usr/local/bin."
		exit 1
	fi
else
	install -m 755 "$tmp" /usr/local/bin/axctl
fi
echo "Installed /usr/local/bin/axctl"
