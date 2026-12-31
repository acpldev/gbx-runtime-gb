# gbx-runtime-gb

> [!IMPORTANT]
> **Unofficial Open-Source Fork for `gbx`**
>
> `gbx-runtime-gb` is an independent open-source fork of
> [`xai-org/grok-build`](https://github.com/xai-org/grok-build) customized as
> the terminal and ACP coding agent runtime for
> [`gbx`](https://github.com/acpldev/gbx). It is **not** affiliated with,
> endorsed by, or an official distribution of X.AI LLC (xAI).
>
> Every release is compiled from this repository's public Rust source (tracking
> the open-source upstream commit recorded in [`SOURCE_REV`](SOURCE_REV)) —
> never from closed-source upstream binaries.

[Versioning](#versioning) ·
[Disabled & restricted features](#disabled--restricted-upstream-grok-build-features-xai--grok-api-isolation) ·
[Key customizations](#key-customizations) ·
[Using with gbx](#using-with-gbx) ·
[Building from source](#building-from-source) ·
[Release & CI](#release--ci) ·
[Repository layout](#repository-layout) ·
[Development](#development) ·
[License](#license)

---

## Versioning

Release tags follow upstream open-source `xai-org/grok-build`'s base version
with an optional fork iteration suffix (`<upstream>` or `<upstream>-<fork>`):

- **Upstream-aligned open-source baseline**: `v1.0.45` (runtime version
  `1.0.45`) — clean build of the open-source `xai-org/grok-build` baseline with
  reproducible CI/CD packaging and release manifests.
- **Custom `gbx` fork iterations**: `v1.0.45-1`, `v1.0.45-2`, … (runtime
  versions `1.0.45-1`, `1.0.45-2`, …) — adds the full `Distribution::GBX`
  isolation, xAI/Grok official API restrictions, `GBX_` environment/home
  separation, and `gbx` control-plane/ACP/MCP integrations documented below.
- When upstream `xai-org/grok-build` publishes a newer open-source release, the
  base version in `crates/codegen/xai-grok-version/Cargo.toml` advances
  accordingly (`v1.0.46`, `v1.0.46-1`, …).

CI and [`scripts/build-runtime.sh`](scripts/build-runtime.sh) stamp the full
version at compile time via `GROK_VERSION` (without the leading `v`), keeping
`Cargo.toml` and `Cargo.lock` clean for future upstream merges. See
[`docs/release.md`](docs/release.md) for tag validation, release assets, and
CI/CD details.

## Disabled & Restricted Upstream Grok Build Features (xAI / Grok API Isolation)

Starting in **`v1.0.45-1`**, `gbx-runtime-gb` compiles with
`Distribution::current() == Distribution::GBX`
([`crates/codegen/xai-grok-config/src/distribution.rs`](crates/codegen/xai-grok-config/src/distribution.rs))
so the runtime never phones home to xAI / Grok proprietary cloud services,
never exposes xAI account/billing prompts, and never collides with an official
`grok` installation on the same machine:

| # | Area | Restricted Modules, Commands & UI | Blocked Official Endpoints / Services | Replacement / `gbx` Behavior |
|---|---|---|---|---|
| 1 | **Feedback & ratings** | [`xai-grok-feedback`](crates/codegen/xai-grok-feedback), pager & shell `/feedback` ([`BuiltinGate::Feedback`](crates/codegen/xai-grok-shell/src/session/slash_commands.rs), [`FeedbackManager`](crates/codegen/xai-grok-shell/src/session/feedback_manager.rs)), inline feedback popups, Command Palette `Send Feedback` | `cli-chat-proxy.grok.com/v1/feedback*` | Disabled under `Distribution::GBX` (`Capability::Telemetry` withheld); `/feedback` is never advertised or intercepted and never writes local `feedback.jsonl`. |
| 2 | **xAI Billing, Usage & SuperGrok CTAs** | `x.ai/billing`, `grok.com/supergrok` upgrade banners, `/usage manage` | `x.ai/billing`, `grok.com/supergrok` | Replaced by local `gbx` loopback `GET /gbx/v1/usage` (active provider plan, live quotas/credits, authoritative proxy token totals, and proxy log path). |
| 3 | **Self-updater & online changelog** | [`xai-grok-update/src/auto_update.rs`](crates/codegen/xai-grok-update/src/auto_update.rs), [`xai-grok-shell-base/src/util/changelog.rs`](crates/codegen/xai-grok-shell-base/src/util/changelog.rs), `/release-notes`, welcome screen `Changelog` | `storage.googleapis.com/grok-build-public-artifacts/cli`, `x.ai/cli/changelogs` | Self-updater & online changelog disabled (`Capability::RemoteFetch` withheld); `update` reports that updates are managed solely by `gbx`, preventing closed-source upstream binaries from overwriting the runtime. |
| 4 | **Remote cloud config, policies, announcements & promos** | [`xai-grok-cloud-config`](crates/codegen/xai-grok-cloud-config), [`xai-grok-announcements`](crates/codegen/xai-grok-announcements), `/announcements` | `cli-chat-proxy.grok.com/v1/settings`, `/deployment/config`, `x.ai/promo` | Withheld via `Distribution::GBX` (`Capability::RemoteFetch`); runtime reads only local config and `gbx`-injected overlays. |
| 5 | **Built-in xAI telemetry, error reporting & Mixpanel** | [`xai-grok-telemetry`](crates/codegen/xai-grok-telemetry), [`xai-mixpanel`](crates/codegen/xai-mixpanel), Sentry / crash reporting, trace uploads | `cli-chat-proxy.grok.com/v1/traces`, `api.mixpanel.com` | Withheld via `Capability::Telemetry` & `Capability::ErrorReporting`; built-in xAI telemetry stays off (user-configured external OTLP remains opt-in). |
| 6 | **xAI official account login, logout & managed connectors** | [`xai-grok-login`](crates/codegen/xai-grok-login), `/login`, `/logout`, managed connector wait screens | `auth.x.ai`, `accounts.x.ai`, `api.x.ai/v1/api-key`, `grok.com/connectors`, xAI Keychain probes | Withheld via `Capability::AccountLogin`; runtime authenticates exclusively with the per-session ephemeral `GBX_XAI_API_KEY` issued by `gbx`. |
| 7 | **Cloud session sync, sharing, remote workspaces & remote skills** | [`xai-grok-shell/src/remote/`](crates/codegen/xai-grok-shell/src/remote) (`conversations_client.rs`, `workspaces_client.rs`, `skills_client.rs`, `sync.rs`, `pull.rs`), `/share`, Command Palette `Share Session`, Remote Control | `cli-chat-proxy.grok.com`, `code.grok.com`, `grok.com/build/*`, `/rest/skills` | Withheld via `Capability::RemoteControl` & `Distribution::GBX`; sessions stay local under `~/.gbx/sessions` (or `GBX_GROK_HOME`) with zero cloud upload. |
| 8 | **xAI-proprietary media, voice & online docs** | `/imagine`, `/imagine-video`, `/voice`, `/docs`, Command Palette `How-to Guides` | `api.x.ai/v1/images`, `/videos`, `/stt`, `docs.x.ai` | Removed from TUI builtins & Command Palette (`Capability::Voice`, `Distribution::GBX`); stripped trigger keys are unreserved so user skills with those names are not blocked. |
| 9 | **Host config, MDM, branding & environment isolation** | [`xai-grok-env`](crates/codegen/xai-grok-env/src/registry.rs), [`xai-dirs`](crates/codegen/xai-dirs/src/lib.rs), [`xai-grok-config/src/paths.rs`](crates/codegen/xai-grok-config/src/paths.rs), [`macos_managed.rs`](crates/codegen/xai-grok-config/src/macos_managed.rs), [`notifications/`](crates/codegen/xai-grok-pager/src/notifications), [`welcome/`](crates/codegen/xai-grok-pager/src/views/welcome) | Unprefixed `GROK_*` / `XAI_*` env vars, `/etc/grok`, macOS `ai.x.grok` MDM | Reads only `GBX_GROK_*` / `GBX_XAI_*`, disables `/etc/grok` & `ai.x.grok` MDM, defaults runtime home to `~/.gbx/runtime` (`GBX_GROK_HOME`), and replaces welcome branding, terminal titles (`gbx` / `<title> - gbx`), and desktop notifications (`OSC 99` / `OSC 777`) with `gbx` / `GBX`. |

## Key customizations

All customizations below ship starting with **`v1.0.45-1`** (the `v1.0.45` tag
is the clean upstream-aligned open-source baseline):

### `Distribution::GBX` & xAI service removal

- Compiles with `Distribution::current() == Distribution::GBX`
  ([`crates/codegen/xai-grok-config/src/distribution.rs`](crates/codegen/xai-grok-config/src/distribution.rs)),
  withholding `Telemetry`, `ErrorReporting`, `RemoteFetch`, `AccountLogin`,
  `RemoteControl`, and `Voice` (see the
  [full restriction matrix above](#disabled--restricted-upstream-grok-build-features-xai--grok-api-isolation)).
- Removes all 10 xAI-proprietary slash commands (`/feedback`, `/login`,
  `/logout`, `/share`, `/voice`, `/imagine`, `/imagine-video`,
  `/announcements`, `/release-notes`, `/docs`) from both pager and shell,
  unreserving their names for user skills.
- Disables built-in auto-updates so closed-source upstream binaries never
  overwrite the pinned open-source runtime (`update` reports that updates are
  managed by `gbx`).

### Isolated `GBX_` environment & runtime home

- Every runtime `GROK_*` and `XAI_*` variable is isolated under `GBX_GROK_*` /
  `GBX_XAI_*` ([`crates/codegen/xai-grok-env/src/registry.rs`](crates/codegen/xai-grok-env/src/registry.rs)),
  never falling back to unprefixed `GROK_*` or `XAI_*` variables.
- Default runtime home is `~/.gbx/runtime`
  ([`crates/codegen/xai-dirs/src/lib.rs`](crates/codegen/xai-dirs/src/lib.rs)),
  overridable via `GBX_GROK_HOME` (which `gbx` sets to `~/.gbx/grok` with
  `sessions` symlinked to `~/.gbx/sessions`), and system `/etc/grok` config is
  disabled — ensuring zero collision with an official `grok` installation on
  the same machine.

### Loopback control plane (`/usage`, `/session-info`, `/provider`)

[`crates/codegen/xai-grok-shell/src/gbx_control.rs`](crates/codegen/xai-grok-shell/src/gbx_control.rs)
talks to the parent `gbx` process over loopback `GBX_CONTROL_BASE_URL`
(authenticated with the per-session ephemeral `GBX_XAI_API_KEY`):

- **`/usage`** (`GET /gbx/v1/usage[?refresh=1]`): renders provider plan and
  live quotas/credits (including Qoder Team/Plan & Add-on credits, OpenRouter,
  NewAPI/OneAPI, custom quota URLs, and manual `usage:` budgets), status-bar
  credit/quota pills, authoritative proxy session token totals, and the proxy
  log path.
- **`/session-info`**: augments session metadata with active `gbx` `Provider`,
  `Plan`, and `GBX Proxy Log` fields.
- **`/provider <provider> [model] [effort] [--save]`** (alias `/p`;
  `GET /gbx/v1/providers`, `POST /gbx/v1/provider/switch`): interactive 3-stage
  chained picker (**Pick provider** → **Pick model** → **Pick reasoning
  effort**) for live in-session provider switching without restarting, with
  optional `--save` persistence.

### Model usage multipliers

- Surfaces optional provider-advertised credit multipliers (`rate_multiplier` /
  `rate_unit`, formatted as e.g. `0.3×`, `2×`, `8×`, `0× (free)`) in `/model`
  and `/provider` when provided (such as Qoder or Kiro), and omits them cleanly
  for models without multipliers.

### Native ACP 4 modes, `provider` ConfigOption & `x.ai/gbx/*` extensions

- Advertises all 4 standard ACP `SessionMode`s (`default`, `auto`, `plan`,
  `bypassPermissions`) and a native `provider` `SessionConfigOption` on
  `session/new` and `session/load`, allowing IDE hosts (GoLand, Zed, etc.) to
  switch permission modes and `gbx` providers natively without restarting the
  worker.
- Implements ACP extension methods for zero-restart live control and unified
  usage from `gbx acp` and `gbx serve`:
  - `_x.ai/gbx/reload_provider_models` — refreshes the model catalog, updates
    active session model/effort, and clears stale `unavailable_model` latches
    in-place after a provider switch.
  - `_x.ai/gbx/reload_mcp` — reloads disk and built-in MCP servers in-place for
    resident sessions.
  - `_x.ai/gbx/usage` — returns live `UsageResponse` JSON from
    `GBX_CONTROL_BASE_URL`.
- Hardened for long-lived persistent ACP worker pools (`gbx serve` / `gbx acp`):
  maintains per-session mode/permission isolation across multi-session reuse,
  clears cached catalog prefetch state across provider switches, and handles
  unknown session IDs without blocking.

### Built-in Streamable HTTP MCP auto-loader

- Reads `GBX_BUILTIN_MCP_URL`, `GBX_BUILTIN_MCP_NAME` (default
  `gbx-computer-use`), and `GBX_NO_COMPUTER_USE`
  ([`crates/codegen/xai-grok-config/src/mcp_servers/builtin_mcp.rs`](crates/codegen/xai-grok-config/src/mcp_servers/builtin_mcp.rs)):
  automatically registers the parent `gbx` loopback Streamable HTTP MCP server
  (`Authorization: Bearer <GBX_XAI_API_KEY>`, loopback `.no_proxy()`, no
  redirects), deduplicates/overrides any legacy `gbx-computer-use` stdio entry,
  exempts it from untrusted-project filtering, and suppresses `gbx-computer-use`
  when `GBX_NO_COMPUTER_USE` is truthy.

### Unified exit handoff (`GBX_EXIT_META_FILE` / `GBX_RESUME_CMD`)

- When `GBX_EXIT_META_FILE` is set by `gbx`, writes structured exit metadata
  JSON (`session_id`, `minimal`, `title`, `last_prompt`, `last_response`,
  `model`, `model_name`) on quit and suppresses duplicate stderr resume lines so
  `gbx` prints one unified exit footer with wrapped model display names (even
  after `/model` switches).
- Reads `GBX_RESUME_CMD` (defaulting to `gbx`) for exit and relaunch resume
  commands.

## Using with `gbx`

Release builds of [`gbx`](https://github.com/acpldev/gbx) on macOS and Linux
pin a specific `gbx-runtime-gb` release tag, commit, and archive SHA-256,
downloading and verifying `gbx-runtime-<os>-<arch>.gz` into
`~/.gbx/grok/<tag>-<commit>/` automatically on first launch.

To test a locally compiled runtime with `gbx`, override the binary path via
`GBX_GROK_BIN`:

```sh
GBX_GROK_BIN=/path/to/xai-grok-pager gbx
```

## Building from source

Requirements:

- **Rust** — toolchain pinned by [`rust-toolchain.toml`](rust-toolchain.toml)
  (`1.94.0`); `rustup` installs it automatically on first build.
- **`protoc`** — proto codegen resolves [`bin/protoc`](bin/protoc) via
  [DotSlash](https://dotslash-cli.com) or falls back to `$PROTOC` / `protoc` on
  `PATH`.
- macOS and Linux are supported build hosts; Windows builds are best-effort.

Build a release archive matching CI using
[`scripts/build-runtime.sh`](scripts/build-runtime.sh):

```sh
RUNTIME_VERSION=1.0.45-1 OUTPUT=dist/gbx-runtime-darwin-arm64 bash scripts/build-runtime.sh
```

Or build the binary directly with Cargo (artifact:
`target/debug/xai-grok-pager` or `target/release/xai-grok-pager`):

```sh
PROTOC="$(command -v protoc)" GROK_VERSION=1.0.45-1 cargo build --locked -p xai-grok-pager-bin
PROTOC="$(command -v protoc)" GROK_VERSION=1.0.45-1 cargo build --locked -p xai-grok-pager-bin --release
```

## Release & CI

See [`docs/release.md`](docs/release.md) for the full release workflow, tag
validation rules, CI checks, published assets (`manifest.json`, `SHA256SUMS`,
`LICENSE`, `THIRD-PARTY-NOTICES`), and upstream sync instructions.

Release builds split into:

- **`build-linux` (blocking)**: `linux-amd64` (`ubuntu-latest`) and
  `linux-arm64` (`ubuntu-24.04-arm`).
- **`build-darwin` (optional best-effort)**: `darwin-arm64` and `darwin-amd64`
  in parallel on `macos-latest`. If macOS hosted runner capacity causes either
  target to fail or time out, Linux assets still publish and macOS binaries can
  be built and uploaded locally from macOS via
  [`scripts/upload-darwin-release.sh`](scripts/upload-darwin-release.sh):

```sh
scripts/upload-darwin-release.sh v1.0.45-1
```

## Repository layout

| Path | Contents |
|------|----------|
| `crates/codegen/xai-grok-pager-bin` | Composition-root package; builds the `xai-grok-pager` binary |
| `crates/codegen/xai-grok-pager` | TUI: scrollback, prompt, modals, `/provider`, `/usage`, `/session-info`, exit metadata |
| `crates/codegen/xai-grok-shell` | Agent runtime, ACP/stdio/headless entry points, native 4-mode/`provider` ACP & `x.ai/gbx/*` ext methods, and `gbx_control.rs` |
| `crates/codegen/xai-grok-config` | Configuration layers, paths, `Distribution::GBX` policy, and `GBX_BUILTIN_MCP_URL` auto-loader |
| `crates/codegen/xai-grok-env` | Isolated `GBX_GROK_*` / `GBX_XAI_*` / `GBX_BUILTIN_MCP_*` environment variable registry |
| `crates/codegen/xai-dirs` | Isolated default runtime home (`~/.gbx/runtime` / `GBX_GROK_HOME`) |
| `crates/codegen/xai-grok-tools` | Tool implementations (terminal, file edit, search, …) |
| `crates/codegen/xai-grok-workspace` | Host filesystem, VCS, execution, checkpoints |
| `crates/codegen/...` | Remaining CLI crate closure (MCP, markdown, sandbox, …) |
| `scripts/build-runtime.sh` | Reproducible release archive builder (`OUTPUT.gz`, `.sha256`, `.version`) |
| `scripts/upload-darwin-release.sh` | Local macOS build & release supplement script (updates `manifest.json` and `SHA256SUMS`) |
| `docs/release.md` | Release versioning, CI/CD, and upstream sync guide |
| `third_party/` | Vendored upstream source (Mermaid diagram stack) — see below |

> [!IMPORTANT]
> The root `Cargo.toml` (workspace members, dependency versions, lints,
> profiles) is **generated** — treat it as read-only. Prefer editing per-crate
> `Cargo.toml` files.

## Development

```sh
PROTOC="$(command -v protoc)" cargo check --locked -p <crate>  # target specific crates; full-workspace builds are slow
PROTOC="$(command -v protoc)" cargo test --locked -p xai-grok-shell --lib gbx_control
PROTOC="$(command -v protoc)" cargo clippy -p <crate>          # lint config: clippy.toml
cargo fmt --all                                                # rustfmt.toml
```

## License

First-party code in this repository is licensed under the **Apache License,
Version 2.0** — see [`LICENSE`](LICENSE).

Third-party and vendored code remains under its original licenses. See:

- [`THIRD-PARTY-NOTICES`](THIRD-PARTY-NOTICES) — crates.io / git dependencies,
  bundled UI themes, and **in-tree source ports** (including openai/codex and
  sst/opencode tool implementations)
- [`crates/codegen/xai-grok-tools/THIRD_PARTY_NOTICES.md`](crates/codegen/xai-grok-tools/THIRD_PARTY_NOTICES.md)
  — crate-local notice for the codex and opencode ports (license texts +
  Apache §4(b) change notice)
- [`third_party/NOTICE`](third_party/NOTICE) — vendored Mermaid-stack index
