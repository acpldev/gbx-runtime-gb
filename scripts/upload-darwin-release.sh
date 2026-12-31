#!/usr/bin/env bash
# Build macOS gbx-runtime binaries locally and upload them to an existing
# GitHub Release, updating manifest.json and SHA256SUMS in place.
#
# Usage:
#   scripts/upload-darwin-release.sh <tag> [darwin-arm64|darwin-amd64 ...]
#
# Examples:
#   scripts/upload-darwin-release.sh v1.0.45
#   scripts/upload-darwin-release.sh v1.0.45 darwin-arm64
#   scripts/upload-darwin-release.sh v1.0.45 darwin-arm64 darwin-amd64
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/upload-darwin-release.sh <tag> [darwin-arm64|darwin-amd64 ...]

Builds the requested macOS runtime target(s) on macOS using scripts/build-runtime.sh,
merges them into the release's existing manifest.json and SHA256SUMS, and uploads
all updated assets to the GitHub Release for <tag>.

Defaults to building both darwin-arm64 and darwin-amd64 when no platforms are given.
EOF
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 1
fi

case "$1" in
  -h|--help)
    usage
    exit 0
    ;;
esac

tag="$1"
shift

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: scripts/upload-darwin-release.sh must be run on macOS (Darwin); detected $(uname -s)" >&2
  exit 1
fi

if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9]+)?$ ]]; then
  echo "error: tag must match vMAJOR.MINOR.PATCH or vMAJOR.MINOR.PATCH-N (got: $tag)" >&2
  exit 1
fi
runtime_version="${tag#v}"

platforms=()
if [[ $# -eq 0 ]]; then
  platforms=(darwin-arm64 darwin-amd64)
else
  for arg in "$@"; do
    case "$arg" in
      darwin-arm64|darwin-amd64)
        duplicate=false
        if [[ ${#platforms[@]} -gt 0 ]]; then
          for existing in "${platforms[@]}"; do
            if [[ "$existing" == "$arg" ]]; then
              duplicate=true
              break
            fi
          done
        fi
        if [[ "$duplicate" == "false" ]]; then
          platforms+=("$arg")
        fi
        ;;
      *)
        echo "error: unsupported platform '$arg' (expected darwin-arm64 or darwin-amd64)" >&2
        exit 1
        ;;
    esac
  done
fi

for cmd in gh jq gzip file; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required command not found: $cmd" >&2
    exit 1
  fi
done

hash_tool=""
if command -v sha256sum >/dev/null 2>&1; then
  hash_tool="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  hash_tool="shasum"
else
  echo "error: sha256sum or shasum is required" >&2
  exit 1
fi

sha256_file() {
  if [[ "$hash_tool" == "sha256sum" ]]; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

root="$(cd "$(dirname "$0")/.." && pwd)"
build_script="$root/scripts/build-runtime.sh"
if [[ ! -f "$build_script" ]]; then
  echo "error: build script not found: $build_script" >&2
  exit 1
fi

cd "$root" || exit 1

echo "==> Checking GitHub Release $tag"
if ! gh release view "$tag" >/dev/null; then
  echo "error: GitHub Release '$tag' does not exist or is not accessible via gh" >&2
  exit 1
fi

tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/gbx-darwin-release.XXXXXX")"
cleanup() {
  if [[ -n "${tmpdir:-}" ]]; then
    rm -rf "$tmpdir"
  fi
}
trap cleanup EXIT

dist_dir="$tmpdir/dist"
release_dir="$tmpdir/release"
mkdir -p "$dist_dir" "$release_dir"

download_release_metadata() {
  rm -f "$release_dir/manifest.json" "$release_dir/SHA256SUMS"
  gh release download "$tag" \
    --pattern "manifest.json" \
    --pattern "SHA256SUMS" \
    --dir "$release_dir" \
    --clobber

  if [[ ! -s "$release_dir/manifest.json" ]]; then
    echo "error: release '$tag' is missing manifest.json" >&2
    exit 1
  fi
  if [[ ! -s "$release_dir/SHA256SUMS" ]]; then
    echo "error: release '$tag' is missing SHA256SUMS" >&2
    exit 1
  fi

  jq -e '
    type == "object"
    and (.tag | type == "string")
    and (.version | type == "string")
    and (.assets | type == "object")
  ' "$release_dir/manifest.json" >/dev/null

  local manifest_tag manifest_version
  manifest_tag="$(jq -r '.tag' "$release_dir/manifest.json")"
  manifest_version="$(jq -r '.version' "$release_dir/manifest.json")"
  if [[ "$manifest_tag" != "$tag" || "$manifest_version" != "$runtime_version" ]]; then
    echo "error: release manifest.json metadata mismatch (tag=$manifest_tag version=$manifest_version, expected tag=$tag version=$runtime_version)" >&2
    exit 1
  fi
}

# Verify release metadata is present and matches before spending time building.
echo "==> Verifying existing release metadata for $tag"
download_release_metadata

release_commit="$(jq -r '.commit // empty' "$release_dir/manifest.json")"
local_head="$(git rev-parse HEAD 2>/dev/null || true)"
if [[ -n "$release_commit" && -n "$local_head" && "$local_head" != "$release_commit" ]]; then
  echo "warning: local HEAD ($local_head) differs from release manifest commit ($release_commit)" >&2
fi

upload_files=()
for plat in "${platforms[@]}"; do
  case "$plat" in
    darwin-arm64) target="aarch64-apple-darwin" ;;
    darwin-amd64) target="x86_64-apple-darwin" ;;
    *)
      echo "error: unsupported platform '$plat'" >&2
      exit 1
      ;;
  esac

  asset="gbx-runtime-$plat"
  out="$dist_dir/$asset"

  echo "==> Building $asset ($target) for $tag ($runtime_version)"
  RUNTIME_VERSION="$runtime_version" TARGET="$target" OUTPUT="$out" \
    bash "$build_script"

  if [[ ! -s "$out.gz" || ! -s "$out.gz.sha256" || ! -s "$out.version" ]]; then
    echo "error: expected build outputs missing for $asset" >&2
    exit 1
  fi

  file_info="$(file "$out")"
  echo "$file_info"
  case "$target" in
    aarch64-apple-darwin)
      grep -Eq 'Mach-O.*arm64' <<< "$file_info"
      ;;
    x86_64-apple-darwin)
      grep -Eq 'Mach-O.*x86_64' <<< "$file_info"
      ;;
  esac

  gzip -t "$out.gz"

  got_ver="$(tr -d '[:space:]' < "$out.version")"
  if [[ "$got_ver" != "$runtime_version" ]]; then
    echo "error: version mismatch for $asset: got '$got_ver', want '$runtime_version'" >&2
    exit 1
  fi

  want_sha="$(tr -d '[:space:]' < "$out.gz.sha256")"
  got_sha="$(sha256_file "$out.gz")"
  if [[ "$got_sha" != "$want_sha" ]]; then
    echo "error: checksum mismatch for $asset.gz: got '$got_sha', want '$want_sha'" >&2
    exit 1
  fi

  upload_files+=("$out.gz" "$out.gz.sha256" "$out.version")
done

# Re-fetch release metadata right before merging to avoid overwriting concurrent updates.
echo "==> Downloading latest manifest.json and SHA256SUMS from $tag"
download_release_metadata

manifest_out="$dist_dir/manifest.json"
sums_work="$tmpdir/SHA256SUMS.work"
sums_out="$dist_dir/SHA256SUMS"
cp "$release_dir/manifest.json" "$manifest_out"
cp "$release_dir/SHA256SUMS" "$sums_work"

for plat in "${platforms[@]}"; do
  asset="gbx-runtime-$plat"
  gz="$dist_dir/$asset.gz"
  filename="$asset.gz"
  sha="$(tr -d '[:space:]' < "$dist_dir/$asset.gz.sha256")"
  size="$(wc -c < "$gz" | tr -d '[:space:]')"

  # shellcheck disable=SC2016
  jq \
    --arg plat "$plat" \
    --arg file "$filename" \
    --arg sha256 "$sha" \
    --argjson size "$size" \
    '.assets[$plat] = {file: $file, sha256: $sha256, size: $size}' \
    "$manifest_out" > "$manifest_out.tmp"
  mv "$manifest_out.tmp" "$manifest_out"

  awk -v f="$filename" 'NF >= 2 && $2 != f && $2 != ("*" f) { print }' "$sums_work" > "$sums_work.tmp"
  printf '%s  %s\n' "$sha" "$filename" >> "$sums_work.tmp"
  mv "$sums_work.tmp" "$sums_work"
done

LC_ALL=C sort -k2,2 "$sums_work" > "$sums_out"

echo "==> Validating updated manifest.json and SHA256SUMS"
jq -e '
  type == "object"
  and (.version | type == "string" and length > 0)
  and (.tag | type == "string" and length > 0)
  and (.upstream_version | type == "string" and length > 0)
  and (.upstream_source_rev | type == "string" and length > 0)
  and (.commit | type == "string" and length > 0)
  and (.repository | type == "string" and length > 0)
  and (.assets | type == "object" and length > 0)
' "$manifest_out" >/dev/null

for plat in "${platforms[@]}"; do
  # shellcheck disable=SC2016
  jq -e --arg plat "$plat" '
    (.assets[$plat].file | type == "string" and length > 0)
    and (.assets[$plat].sha256 | type == "string" and test("^[0-9a-f]{64}$"))
    and (.assets[$plat].size | type == "number" and . > 0)
  ' "$manifest_out" >/dev/null
done

if [[ ! -s "$sums_out" ]]; then
  echo "error: generated SHA256SUMS is empty" >&2
  exit 1
fi

upload_files+=("$manifest_out" "$sums_out")

echo "==> Uploading assets to GitHub Release $tag"
printf '  %s\n' "${upload_files[@]}"
gh release upload "$tag" "${upload_files[@]}" --clobber

echo "==> Updated SHA256SUMS:"
cat "$sums_out"
echo "==> Updated manifest.json:"
cat "$manifest_out"
