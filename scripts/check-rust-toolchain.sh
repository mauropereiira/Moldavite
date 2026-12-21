#!/usr/bin/env bash
# Fails a build that could compile curve25519-dalek's AVX-512 backend, which
# RUSTSEC-2026-0620 covers for dalek 4.1.3 (see src-tauri/.cargo/audit.toml).
# dalek only selects that backend on a nightly compiler or when the
# curve25519_dalek_backend cfg asks for it. So this checks that:
# - Cargo uses the rustc found here, which is a stable release: no RUSTC or
#   wrapper override in the environment or in any Cargo config file;
# - no rustflags anywhere name that cfg, and no target-specific rustflags or
#   config-file rustflags are set at all, since those are not reviewed;
# - Cargo.lock satisfies Cargo.toml, so Cargo builds what it pins, and it
#   pins the dalek version the audit exception was written for.
# It cannot see `--config` arguments or `cargo +toolchain` in a later step;
# the workflows that run it use neither.
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"

fail() {
  echo "::error::$1 (RUSTSEC-2026-0620)"
  exit 1
}

for name in RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC \
  CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER; do
  if [[ -n "${!name:-}" ]]; then
    fail "$name overrides the compiler Cargo uses; unset it"
  fi
done

while IFS='=' read -r name value; do
  if [[ "$name" == CARGO_TARGET_*_RUSTFLAGS && -n "$value" ]]; then
    fail "$name sets target-specific rustflags; unset it"
  fi
done < <(env)

for flags in "${RUSTFLAGS:-}" "${CARGO_ENCODED_RUSTFLAGS:-}" "${CARGO_BUILD_RUSTFLAGS:-}"; do
  if [[ "$flags" == *curve25519_dalek_backend* ]]; then
    fail "RUSTFLAGS select a curve25519-dalek backend; leave the default"
  fi
done

configs=("${CARGO_HOME:-$HOME/.cargo}/config" "${CARGO_HOME:-$HOME/.cargo}/config.toml")
dir=$PWD
while :; do
  configs+=("$dir/.cargo/config" "$dir/.cargo/config.toml")
  [[ "$dir" == / ]] && break
  dir=$(dirname "$dir")
done
for config in "${configs[@]}"; do
  if [[ -f "$config" ]] &&
    grep -Eq '(^|[.[:space:]])(rustflags|rustc|rustc-wrapper|rustc-workspace-wrapper)[[:space:]]*=|curve25519_dalek_backend' "$config"; then
    fail "$config sets rustc, a wrapper or rustflags; Cargo must use plain stable rustc"
  fi
done

release=$(rustc -vV | sed -n 's/^release: //p')
case "$release" in
  *nightly* | *dev* | *beta*)
    fail "rustc $release is not a stable release; Wi-Fi transfer needs stable Rust"
    ;;
esac

if ! cargo metadata --locked --format-version 1 >/dev/null; then
  fail "Cargo.lock does not match Cargo.toml; Cargo would build other versions than it pins"
fi

dalek=$(awk '/^name = "curve25519-dalek"$/ { getline; gsub(/version = |"/, ""); print }' Cargo.lock)
if [[ "$dalek" != "4.1.3" ]]; then
  fail "curve25519-dalek is $dalek; review the exception in src-tauri/.cargo/audit.toml"
fi
echo "rustc $release (stable, no overrides), Cargo.lock up to date, curve25519-dalek $dalek, no backend cfg"
