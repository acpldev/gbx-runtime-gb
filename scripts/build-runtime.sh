#!/usr/bin/env bash
# Build the gbx-runtime (grok) binary from this repository.
#
# Environment variables:
#   OUTPUT            Path of the produced binary (required). Also writes:
#                       OUTPUT.gz          (deterministic gzip release archive)
#                       OUTPUT.gz.sha256   (lowercase hex SHA-256 of OUTPUT.gz)
#                       OUTPUT.version     (stamped runtime version, e.g. 1.0.45 or 1.0.45-1)
#   RUNTIME_VERSION   Release version without leading 'v' (e.g. 1.0.45 or 1.0.45-1).
#                     Defaults to GROK_VERSION if set, otherwise reads
#                     crates/codegen/xai-grok-version/Cargo.toml.
#   TARGET            Optional Rust target triple (e.g. aarch64-apple-darwin,
#                     x86_64-apple-darwin, x86_64-unknown-linux-gnu,
#                     aarch64-unknown-linux-gnu).
#   CARGO_PROFILE     Cargo profile to build (default: release).
#   STRIP_SYMBOLS     Strip non-dynamic symbol tables via Cargo (default: true).
#   NOTICES_DIR       Optional directory to copy LICENSE and THIRD-PARTY-NOTICES into.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
: "${OUTPUT:?OUTPUT is required}"

version_manifest="$root/crates/codegen/xai-grok-version/Cargo.toml"
upstream_version="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$version_manifest" | head -1)"
[[ -n "$upstream_version" ]] || {
  echo "cannot read upstream version from $version_manifest" >&2
  exit 1
}

version="${RUNTIME_VERSION:-${GROK_VERSION:-$upstream_version}}"
version="${version#v}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "invalid runtime version (expected semver like 1.0.45 or 1.0.45-1): $version" >&2
  exit 1
fi
export GROK_VERSION="$version"

# The repository's bin/protoc wrapper needs DotSlash; xai-proto-build falls back to $PROTOC.
if [[ -z "${PROTOC:-}" ]] && ! command -v dotslash >/dev/null 2>&1; then
  PROTOC="$(command -v protoc || true)"
  [[ -n "$PROTOC" ]] || {
    echo "protoc (or dotslash) is required" >&2
    exit 1
  }
  export PROTOC
fi

# Prefer the rustup-managed toolchain pinned by rust-toolchain.toml even if a
# system/Homebrew cargo appears earlier in PATH.
cargo_cmd=(cargo)
if command -v rustup >/dev/null 2>&1; then
  if [[ -x "${CARGO_HOME:-$HOME/.cargo}/bin/cargo" ]]; then
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
  else
    toolchain="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$root/rust-toolchain.toml" | head -1)"
    if [[ -n "$toolchain" ]]; then
      cargo_cmd=(rustup run "$toolchain" cargo)
    fi
  fi
fi

# Upstream .cargo/config.toml sets -C target-cpu=neoverse-v2 for
# aarch64-unknown-linux-gnu. Override to generic so release binaries work
# across all ARM64 Linux hosts (Graviton, Ampere, Raspberry Pi, Apple Silicon VMs).
if [[ "${TARGET:-}" == "aarch64-unknown-linux-gnu" ]] || [[ -z "${TARGET:-}" && "$(uname -s)/$(uname -m)" == "Linux/aarch64" ]]; then
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS:--C target-cpu=generic -C force-unwind-tables=yes}"
fi

# Upstream [profile.release] enables incremental compilation, which slows
# one-shot release builds and bloats target/.
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"

profile="${CARGO_PROFILE:-release}"
args=(build --locked -p xai-grok-pager-bin)
if [[ "$profile" == "release" ]]; then
  args+=(--release)
else
  args+=(--profile "$profile")
fi
if [[ "${STRIP_SYMBOLS:-true}" == "true" ]]; then
  args+=(--config "profile.${profile}.strip=\"symbols\"")
fi

target_dir="$root/target/$profile"
if [[ -n "${TARGET:-}" ]]; then
  args+=(--target "$TARGET")
  if command -v rustup >/dev/null 2>&1; then
    (cd "$root" && rustup target add "$TARGET")
  fi
  target_dir="$root/target/$TARGET/$profile"
fi

(cd "$root" && "${cargo_cmd[@]}" "${args[@]}")

binary="$target_dir/xai-grok-pager"
[[ -f "$binary.exe" ]] && binary="$binary.exe"
[[ -f "$binary" ]] || {
  echo "expected built binary not found: $binary" >&2
  exit 1
}

mkdir -p "$(dirname "$OUTPUT")"
cp "$binary" "$OUTPUT"
chmod 0755 "$OUTPUT"

printf '%s\n' "$version" > "$OUTPUT.version"
gzip -9 -n -c "$OUTPUT" > "$OUTPUT.gz"
if command -v sha256sum >/dev/null 2>&1; then
  sha256sum "$OUTPUT.gz" | cut -d' ' -f1 > "$OUTPUT.gz.sha256"
else
  shasum -a 256 "$OUTPUT.gz" | cut -d' ' -f1 > "$OUTPUT.gz.sha256"
fi

if [[ -n "${NOTICES_DIR:-}" ]]; then
  mkdir -p "$NOTICES_DIR"
  cp "$root/LICENSE" "$NOTICES_DIR/LICENSE"
  cp "$root/THIRD-PARTY-NOTICES" "$NOTICES_DIR/THIRD-PARTY-NOTICES"
fi

revision="$(git -C "$root" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
echo "built gbx-runtime $version ($revision) -> $OUTPUT.gz sha256 $(cat "$OUTPUT.gz.sha256")"
