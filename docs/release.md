# Release and CI/CD Guide

`gbx-runtime-gb` is the custom `gbx` agent runtime forked from open-source
[xai-org/grok-build](https://github.com/xai-org/grok-build).

## Versioning

Release tags follow upstream's open-source base version with an optional fork
iteration suffix:

- Base release aligned with upstream open-source version: `v1.0.45` (version `1.0.45`)
- Fork iterations on that upstream base: `v1.0.45-1`, `v1.0.45-2`, ... (versions `1.0.45-1`, `1.0.45-2`, ...)
- When upstream `xai-org/grok-build` publishes a newer open-source version (for
  example `1.0.46`) and it is merged into this repository, the base version in
  `crates/codegen/xai-grok-version/Cargo.toml` advances accordingly and new tags
  become `v1.0.46`, `v1.0.46-1`, ...

The release workflow validates that the tag matches
`^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9]+)?$` and that its `MAJOR.MINOR.PATCH` base
matches `crates/codegen/xai-grok-version/Cargo.toml`.

During compilation, CI injects `GROK_VERSION=<version>` (without the leading
`v`), so `Cargo.toml` and `Cargo.lock` do not need version edits for `-1`, `-2`
fork releases and remain clean when merging future upstream updates.

## Workflows

### CI (`.github/workflows/ci.yml`)

Runs on pull requests and pushes to `main`:

- Validates `crates/codegen/xai-grok-version/Cargo.toml` / `xai-grok-pager-bin/Cargo.toml` version consistency
- Lints `scripts/build-runtime.sh` (`bash -n` and `shellcheck`)
- Checks formatting (`cargo fmt --all -- --check`)
- Runs `cargo test` and `cargo clippy -D warnings` on `xai-grok-version`
- Runs `cargo check --locked -p xai-grok-pager-bin` (also warming the Cargo
  dependency cache on `main` for release tags)

### Release (`.github/workflows/release.yml`)

Triggered by pushing a `v*` tag (or manually via `workflow_dispatch` for a
dry-run build on a branch):

1. **Validate & pre-flight** (`prepare` + `verify`): validates the tag against
   upstream's base version, lints `scripts/build-runtime.sh` and
   `scripts/upload-darwin-release.sh` (`bash -n` and `shellcheck`), checks
   formatting, and tests `xai-grok-version` with `GROK_VERSION` stamped.
2. **Native builds** (split into two independent jobs via `scripts/build-runtime.sh`):
   - **`build-linux` (blocking)**: builds required Linux targets (120 min timeout):
     - `linux-amd64` (`x86_64-unknown-linux-gnu`) on `ubuntu-latest`
     - `linux-arm64` (`aarch64-unknown-linux-gnu`, portable `target-cpu=generic`) on `ubuntu-24.04-arm`
   - **`build-darwin` (optional best-effort)**: builds macOS targets in parallel
     on `macos-latest` (`continue-on-error: true`, 90 min timeout):
     - `darwin-arm64` (`aarch64-apple-darwin`)
     - `darwin-amd64` (`x86_64-apple-darwin`)
   Each binary is checked with `file` and `gzip -t`, and native host builds are
   smoke-tested with `--version` to verify the stamped version and commit SHA.
3. **Publish** (`release`, tag pushes only): depends on `prepare`, `verify`,
   `build-linux`, and `build-darwin`, and runs whenever `prepare`, `verify`,
   and `build-linux` succeed (so macOS hosted-runner acquisition or build
   failures never block publishing Linux assets). Strictly verifies the required
   Linux archives and any optional macOS archives that succeeded, generates
   `SHA256SUMS` and `manifest.json`, includes `LICENSE` and
   `THIRD-PARTY-NOTICES`, notes any skipped macOS platforms in the release body
   with the local upload command, and creates (or updates on re-run) the GitHub
   Release.

## Cutting a Release

Optional: add custom release notes at `docs/releases/v1.0.45-1.md` (they are
automatically prepended to the generated GitHub Release body).

```bash
git tag v1.0.45
git push origin v1.0.45
```

Subsequent fork releases on the same upstream base:

```bash
git tag v1.0.45-1
git push origin v1.0.45-1
```

To run a dry-run build on `main` without publishing a GitHub Release, trigger
**Release** manually from the GitHub Actions tab (`workflow_dispatch`).

## Published Assets

Every GitHub Release attaches assets compatible with `gbx` (`internal/grokbundle`):

- `gbx-runtime-darwin-arm64.gz`, `.gz.sha256`, `.version`
- `gbx-runtime-darwin-amd64.gz`, `.gz.sha256`, `.version`
- `gbx-runtime-linux-amd64.gz`, `.gz.sha256`, `.version`
- `gbx-runtime-linux-arm64.gz`, `.gz.sha256`, `.version`
- `SHA256SUMS`
- `manifest.json`
- `LICENSE`
- `THIRD-PARTY-NOTICES`

## Local Build

```bash
RUNTIME_VERSION=1.0.45-1 OUTPUT=dist/gbx-runtime-darwin-arm64 bash scripts/build-runtime.sh
```

## Supplementing macOS Assets Locally

If `build-darwin` fails or times out in GitHub Actions, build and attach the
missing macOS binaries to the existing GitHub Release from a local macOS
machine:

```bash
# Build and upload both darwin-arm64 and darwin-amd64 (default)
scripts/upload-darwin-release.sh v1.0.45-1

# Or upload specific target(s) only
scripts/upload-darwin-release.sh v1.0.45-1 darwin-arm64
```

`scripts/upload-darwin-release.sh` builds each target via
`scripts/build-runtime.sh`, verifies the Mach-O architecture, gzip integrity,
version stamp, and SHA-256 digest, merges the new entries into the release's
existing `manifest.json` and `SHA256SUMS` (preserving Linux assets), and
uploads all updated assets with `gh release upload --clobber`.

## Syncing Upstream `xai-org/grok-build`

```bash
git fetch upstream
git merge upstream/main
```

Because CI/CD and build scripts live in new paths (`.github/workflows/`,
`scripts/`, `docs/`), upstream syncs avoid conflicts in build/release files.
