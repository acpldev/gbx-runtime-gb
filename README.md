# gbx-runtime-gb

Open-source fork of [`xai-org/grok-build`](https://github.com/xai-org/grok-build)
customized as the terminal and ACP coding agent runtime for
[`gbx`](https://github.com/acpldev/gbx).

> [!IMPORTANT]
> **Unofficial Open-Source Fork for `gbx`**
>
> `gbx-runtime-gb` is an independent open-source project and is **not**
> affiliated with, endorsed by, or an official distribution of X.AI LLC (xAI).
> Every release is compiled in public GitHub Actions from this repository's Rust
> source (tracking the open-source upstream commit in [`SOURCE_REV`](SOURCE_REV))
> — never from closed-source upstream binaries.

[Versioning](#versioning) ·
[Disabled & Restricted Features](#disabled--restricted-upstream-grok-build-features-xai--grok-api-isolation) ·
[GBX Capabilities (v1.0.45-1)](#gbx-capabilities-v1045-1) ·
[Using with gbx](#using-with-gbx) ·
[Building from Source](#building-from-source) ·
[Release & CI](#release--ci) ·
[Repository Layout](#repository-layout) ·
[Development](#development) ·
[License](#license)

---

## Versioning

Release tags follow upstream open-source `xai-org/grok-build`'s `MAJOR.MINOR.PATCH`
base version with an optional fork iteration suffix (`<upstream>` or
`<upstream>-<fork>`):

- **`v1.0.45`** (runtime version `1.0.45`): clean upstream-aligned open-source
  baseline with reproducible CI/CD packaging and release manifests.
- **`v1.0.45-1`, `v1.0.45-2`, …** (runtime versions `1.0.45-1`, `1.0.45-2`, …):
  custom `gbx` fork iterations adding `Distribution::GBX` isolation, xAI/Grok
  official API restrictions, `GBX_` environment/home separation, loopback
  control-plane slash commands, native ACP integration, and built-in Streamable
  HTTP MCP support.
- When upstream `xai-org/grok-build` publishes a newer open-source release, the
  base version in [`crates/codegen/xai-grok-version/Cargo.toml`](crates/codegen/xai-grok-version/Cargo.toml)
  advances accordingly (`v1.0.46`, `v1.0.46-1`, …).

CI and [`scripts/build-runtime.sh`](scripts/build-runtime.sh) inject the stamped
version at compile time via `GROK_VERSION` (without the leading `v`), keeping
`Cargo.toml` and `Cargo.lock` clean for upstream merges. See
[`docs/release.md`](docs/release.md) for tag validation, release assets, and
CI/CD details.

---

## Disabled & Restricted Upstream Grok Build Features (xAI / Grok API Isolation)

Starting in **`v1.0.45-1`**, `gbx-runtime-gb` compiles with
`Distribution::current() == Distribution::GBX`
([`crates/codegen/xai-grok-config/src/distribution.rs`](crates/codegen/xai-grok-config/src/distribution.rs)),
withholding `Telemetry`, `ErrorReporting`, `RemoteFetch`, `AccountLogin`,
`RemoteControl`, and `Voice` so the runtime never phones home to xAI/Grok
proprietary services, never prompts for xAI login/billing, and never collides
with an official `grok` installation on the same machine:

| # | Area | Restricted Modules, Commands & UI | Blocked Official Endpoints / Services | Replacement / `gbx` Behavior |
|---|---|---|---|---|
| 1 | **Feedback & ratings** | [`xai-grok-feedback`](crates/codegen/xai-grok-feedback), pager & shell `/feedback` ([`BuiltinGate::Feedback`](crates/codegen/xai-grok-shell/src/session/slash_commands.rs), [`FeedbackManager`](crates/codegen/xai-grok-shell/src/session/feedback_manager.rs)), inline feedback popups, Command Palette `Send Feedback` | `cli-chat-proxy.grok.com/v1/feedback*` | Disabled under `Distribution::GBX` (`Capability::Telemetry` withheld); `/feedback` is never advertised or intercepted and never writes local `feedback.jsonl`. |
| 2 | **xAI Billing, Usage & SuperGrok CTAs** | `x.ai/billing`, `grok.com/supergrok` upgrade banners, `/usage manage` | `x.ai/billing`, `grok.com/supergrok` | Replaced by local `gbx` loopback `GET /gbx/v1/usage` (active provider plan, live quotas/credits, transport status, and proxy log path) combined with runtime-native `UsageLedger` / `PromptUsage` token accounting. |
| 3 | **Self-updater & online changelog** | [`xai-grok-update/src/auto_update.rs`](crates/codegen/xai-grok-update/src/auto_update.rs), [`xai-grok-shell-base/src/util/changelog.rs`](crates/codegen/xai-grok-shell-base/src/util/changelog.rs), `/release-notes`, welcome screen `Changelog` | `storage.googleapis.com/grok-build-public-artifacts/cli`, `x.ai/cli/changelogs` | Self-updater & online changelog disabled (`Capability::RemoteFetch` withheld); `update` reports that updates are managed solely by `gbx`, preventing closed-source upstream binaries from overwriting the runtime. |
| 4 | **Remote cloud config, policies, announcements & promos** | [`xai-grok-cloud-config`](crates/codegen/xai-grok-cloud-config), [`xai-grok-announcements`](crates/codegen/xai-grok-announcements), `/announcements` | `cli-chat-proxy.grok.com/v1/settings`, `/deployment/config`, `x.ai/promo` | Withheld via `Distribution::GBX` (`Capability::RemoteFetch`); runtime reads only local config and `gbx`-injected overlays. |
| 5 | **Built-in xAI telemetry, error reporting & Mixpanel** | [`xai-grok-telemetry`](crates/codegen/xai-grok-telemetry), [`xai-mixpanel`](crates/codegen/xai-mixpanel), Sentry / crash reporting, trace uploads | `cli-chat-proxy.grok.com/v1/traces`, `api.mixpanel.com` | Withheld via `Capability::Telemetry` & `Capability::ErrorReporting`; built-in xAI telemetry stays off (user-configured external OTLP remains opt-in). |
| 6 | **xAI official account login, logout & managed connectors** | [`xai-grok-login`](crates/codegen/xai-grok-login), `/login`, `/logout`, managed connector wait screens | `auth.x.ai`, `accounts.x.ai`, `api.x.ai/v1/api-key`, `grok.com/connectors`, xAI Keychain probes | Withheld via `Capability::AccountLogin`; runtime authenticates exclusively with the per-session ephemeral `GBX_XAI_API_KEY` issued by `gbx`. |
| 7 | **Cloud session sync, sharing, remote workspaces & remote skills** | [`xai-grok-shell/src/remote/`](crates/codegen/xai-grok-shell/src/remote) (`conversations_client.rs`, `workspaces_client.rs`, `skills_client.rs`, `sync.rs`, `pull.rs`), `/share`, Command Palette `Share Session`, Remote Control | `cli-chat-proxy.grok.com`, `code.grok.com`, `grok.com/build/*`, `/rest/skills` | Withheld via `Capability::RemoteControl` & `Distribution::GBX`; sessions stay local under `~/.gbx/sessions` (or `GBX_GROK_HOME`) with zero cloud upload. |
| 8 | **xAI-proprietary media, voice & online docs** | `/imagine`, `/imagine-video`, `/voice`, `/docs`, Command Palette `How-to Guides` | `api.x.ai/v1/images`, `/videos`, `/stt`, `docs.x.ai` | Removed from TUI builtins & Command Palette (`Capability::Voice`, `Distribution::GBX`); stripped trigger keys are unreserved so user skills with those names are not blocked. |
| 9 | **Host config, MDM, branding & environment isolation** | [`xai-grok-env`](crates/codegen/xai-grok-env/src/registry.rs), [`xai-dirs`](crates/codegen/xai-dirs/src/lib.rs), [`xai-grok-config/src/paths.rs`](crates/codegen/xai-grok-config/src/paths.rs), [`macos_managed.rs`](crates/codegen/xai-grok-config/src/macos_managed.rs), [`xai-grok-otel/src/provider.rs`](crates/codegen/xai-grok-otel/src/provider.rs), [`notifications/`](crates/codegen/xai-grok-pager/src/notifications), [`welcome/`](crates/codegen/xai-grok-pager/src/views/welcome) | Unprefixed `GROK_*` / `XAI_*` env vars, `/etc/grok`, macOS `ai.x.grok` MDM | Reads only `GBX_GROK_*` / `GBX_XAI_*`, disables `/etc/grok` & `ai.x.grok` MDM, defaults runtime home to `~/.gbx/runtime` (`GBX_GROK_HOME`), sets OTel tracer to `gbx-runtime`, and replaces welcome branding, terminal titles (`gbx` / `<title> - gbx`), and desktop notifications (`OSC 99` / `OSC 777`) with `gbx` / `GBX`. |

---

## GBX Capabilities (v1.0.45-1)

All capabilities below ship starting with **`v1.0.45-1`** (`v1.0.45` is the clean
upstream-aligned open-source baseline).

### Environment, Home & Multi-Directory Skills Isolation

- **Strict `GBX_` env isolation** ([`xai-grok-env`](crates/codegen/xai-grok-env/src/registry.rs)):
  all runtime `GROK_*` and `XAI_*` variables are mapped to `GBX_GROK_*` /
  `GBX_XAI_*` with no fallback to unprefixed names (including
  `GBX_PROVIDER_NAME` for initial turn-1 provider attribution,
  `GBX_GROK_DEBUG_LOG=<path>` for paired runtime debug logs when `gbx` runs in
  debug mode, and `GBX_GROK_TEST_OPEN_URL_FILE` for browser-free test
  isolation).
- **Isolated runtime home** ([`xai-dirs`](crates/codegen/xai-dirs/src/lib.rs),
  [`xai-grok-config/src/paths.rs`](crates/codegen/xai-grok-config/src/paths.rs)):
  defaults to `~/.gbx/runtime`, overridable via `GBX_GROK_HOME` (set by `gbx`
  to `~/.gbx/grok` with `sessions` symlinked to `~/.gbx/sessions`); `/etc/grok`
  and macOS `ai.x.grok` MDM are disabled.
- **Multi-directory skills discovery** ([`xai-grok-agent/src/prompt/skills.rs`](crates/codegen/xai-grok-agent/src/prompt/skills.rs)):
  reads `GBX_SKILLS_DIRS` (defaulting under `Distribution::GBX` to
  `~/.gbx/skills`, `~/.agents/skills`, `~/.grok/skills`) with deterministic
  priority (`project` > `GBX_SKILLS_DIRS` > user config > bundled), clean
  missing-directory skipping, and skill name deduplication.
- **OTel tracer identity** ([`xai-grok-otel/src/provider.rs`](crates/codegen/xai-grok-otel/src/provider.rs)):
  uses `TRACER_NAME = "gbx-runtime"` instead of `"grok-cli"`.

### Loopback Control Plane & In-Session Slash Commands

[`crates/codegen/xai-grok-shell/src/gbx_control.rs`](crates/codegen/xai-grok-shell/src/gbx_control.rs)
communicates with the parent `gbx` process over loopback `GBX_CONTROL_BASE_URL`
using the per-session ephemeral bearer key `GBX_XAI_API_KEY` (never real
upstream credentials):

| Command / Surface | Control Endpoint | Behavior |
|---|---|---|
| `/provider <provider> [model] [effort] [--save]` (alias `/p`) | `GET /gbx/v1/providers`, `POST /gbx/v1/provider/switch` | 3-stage interactive chained picker (**Pick provider** → **Pick model** → **Pick reasoning effort**) for live in-session hot-switching without restarting; displays human-facing model names and optional provider-advertised credit multipliers (`0.3×`, `2×`, `8×`, `0× (free)` for Qoder/Kiro; omitted when absent; also in `/model` and `/helper-model`). |
| `/usage` & `/session-info` | `GET /gbx/v1/usage[?refresh=1]` + runtime `UsageLedger` / `PromptUsage` | Combines provider plan, live quotas/credits (Qoder Plan/Team & Add-on credits, OpenRouter, NewAPI/OneAPI, custom quota URLs, manual `usage:` budgets), and proxy log path from `gbx` with **runtime-native** provider-attributed (`<provider> / <wrapped_display_model>`) token totals and prompt cache hit % computed directly in `UsageLedger` / `PromptUsage` (zero proxy token interception; drives the status-bar `cache N%` / `缓存 N%` pill and `/session-info` `Cache Hit` field). |
| `/helper-model [show\|clear\|<role> <model\|clear>\|<model>] [--save]` | `GET`/`POST /gbx/v1/helper-model` | Inspects or updates global and per-role (`summary`, `compact`, `classifier`, `subagent`) helper model bindings live in-session ([`helper_model.rs`](crates/codegen/xai-grok-pager/src/slash/commands/helper_model.rs)). `xai-grok-shell` tags outgoing inference requests with `x-gbx-role` (`main`, `subagent`, `compact`, `summary`, `classifier`) so `gbx` routes side calls automatically. |
| `/log [on\|off\|info\|debug\|path]` | `GET`/`POST /gbx/v1/log` | Inspects or dynamically toggles live proxy session logging without restarting ([`log.rs`](crates/codegen/xai-grok-pager/src/slash/commands/log.rs); `/transcript` remains canonical for session transcripts). Supports paired runtime debug logging via `GBX_GROK_DEBUG_LOG=<path>` when `gbx` launches in debug mode. |
| Live retry/failover spinner & error recovery | `GET /gbx/v1/status` | Polls every 1s **only** while a turn is running (zero idle polling) to surface transport-level proxy `retrying` / `switching_account` progress in the turn spinner; on `rate_limit`, `quota_exceeded`, or `auth_expired` turn errors, renders an actionable recovery banner listing ready `suggested_providers` and a `/provider <name>` switch hint. |

### Context-Window & Modality Switch Guard

- Reads `context_window`, `compact_threshold_pct` (default `0.85`), and
  `input_modalities` from `/v1/models` and `/gbx/v1/providers` (`ModelOption` /
  ACP `ModelInfo._meta`).
- Before executing `/model` or `/provider` switches in an active session,
  [`crates/codegen/xai-grok-pager/src/views/context_guard.rs`](crates/codegen/xai-grok-pager/src/views/context_guard.rs)
  checks whether current context tokens reach `context_window * compact_threshold_pct`
  or whether the session contains images unsupported by the target model.
- When triggered, opens a 3-choice guard modal: **Compact then switch**
  (runs `/compact` and automatically executes the switch upon completion),
  **Switch anyway**, or **Cancel** (skipped silently when safely below threshold
  or when the target window is unknown).

### Bilingual TUI (`GBX_LANG`) & GBX Branding

- **Bilingual TUI** ([`crates/codegen/xai-grok-pager/src/gbx_i18n.rs`](crates/codegen/xai-grok-pager/src/gbx_i18n.rs)):
  reads `GBX_LANG` (`zh` / `en`, English default via `xai_grok_env::is_zh()`)
  across the welcome screen, Command Palette, `/provider`, `/helper-model`,
  `/log`, `/usage`, `/session-info`, permission approval actions, context guard
  modal, and retry/recovery UI.
- **GBX branding**: welcome chrome, terminal window/tab titles (`gbx` /
  `<title> - gbx`), and desktop notifications (`OSC 99` / `OSC 777`).
- **Unified exit handoff (`GBX_EXIT_META_FILE` / `GBX_RESUME_CMD`)**: writes
  structured exit metadata JSON (`session_id`, `minimal`, `title`,
  `last_prompt`, `last_response`, `model`, `model_name`, and runtime-tracked
  `usage` with `input_tokens`, `output_tokens`, `cache_read_tokens`,
  `cache_write_tokens`, `reasoning_tokens`, `requests`, and per-`(provider, model)`
  wrapped-name `models[]` entries) on quit and suppresses duplicate stderr
  resume lines so `gbx` renders one unified exit summary directly from runtime
  accounting (honoring `GBX_RESUME_CMD`, defaulting to `gbx`).

### Native ACP 4-Mode, `provider` ConfigOption & `_x.ai/gbx/*` Extensions

- Advertises all 4 standard ACP `SessionMode`s (`default`, `auto`, `plan`,
  `bypassPermissions`) and a native `provider` `SessionConfigOption` on
  `session/new` and `session/load`, enabling IDE-native permission mode and
  `gbx` provider switching (GoLand, Zed, etc.) without worker restarts.
- Implements ACP extension methods for zero-restart control and unified usage:
  - `_x.ai/gbx/reload_provider_models` — refreshes the model catalog, updates
    active session model/effort, and clears stale `unavailable_model` latches
    in-place after a provider switch.
  - `_x.ai/gbx/reload_mcp` — reloads disk and built-in MCP servers in-place for
    resident sessions.
  - `_x.ai/gbx/usage` — returns live `UsageResponse` JSON from
    `GBX_CONTROL_BASE_URL`.
- Hardened for long-lived persistent ACP worker pools (`gbx serve` / `gbx acp`):
  per-session mode/permission isolation across multi-session reuse, stale
  catalog prefetch clearing across provider switches, and non-blocking
  unknown-session handling.

### Built-in Streamable HTTP MCP Auto-Loader

- Reads `GBX_BUILTIN_MCP_URL`, `GBX_BUILTIN_MCP_NAME` (default
  `gbx-computer-use`), and `GBX_NO_COMPUTER_USE`
  ([`crates/codegen/xai-grok-config/src/mcp_servers/builtin_mcp.rs`](crates/codegen/xai-grok-config/src/mcp_servers/builtin_mcp.rs)).
- Automatically attaches the parent `gbx` loopback Streamable HTTP MCP server
  (`Authorization: Bearer <GBX_XAI_API_KEY>`, loopback `.no_proxy()`, no
  redirects), deduplicates/overrides any legacy `gbx-computer-use` stdio entry,
  exempts it from untrusted-project filtering, and suppresses `gbx-computer-use`
  when `GBX_NO_COMPUTER_USE` is truthy.

---

## Using with gbx

Release builds of [`gbx`](https://github.com/acpldev/gbx) on macOS and Linux
pin a specific `gbx-runtime-gb` release tag, commit, and archive SHA-256,
downloading and verifying `gbx-runtime-<os>-<arch>.gz` into
`~/.gbx/grok/<tag>-<commit>/` automatically on first launch.

To test a locally compiled runtime with `gbx`, point `GBX_GROK_BIN` at your
built binary:

```sh
GBX_GROK_BIN=/path/to/xai-grok-pager gbx
```

## Building from Source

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

Release builds split into two independent jobs:

- **`build-linux` (blocking)**: `linux-amd64` (`ubuntu-latest`) and
  `linux-arm64` (`ubuntu-24.04-arm`).
- **`build-darwin` (optional best-effort)**: `darwin-arm64` and `darwin-amd64`
  in parallel on `macos-latest`. If hosted macOS runner capacity causes either
  target to fail or time out, Linux assets still publish and macOS binaries can
  be built and attached locally from macOS via
  [`scripts/upload-darwin-release.sh`](scripts/upload-darwin-release.sh):

```sh
scripts/upload-darwin-release.sh v1.0.45-1
```

## Repository Layout

| Path | Contents |
|------|----------|
| `crates/codegen/xai-grok-pager-bin` | Composition-root package; builds the `xai-grok-pager` binary |
| `crates/codegen/xai-grok-pager` | TUI: scrollback, prompt, modals, `gbx_i18n`, `/provider`, `/helper-model`, `/log`, runtime-sourced `/usage` & `/session-info`, context guard, exit metadata |
| `crates/codegen/xai-grok-shell` | Agent runtime, ACP/stdio/headless entry points, native 4-mode/`provider` ACP & `_x.ai/gbx/*` ext methods, `x-gbx-role` tagging, `PromptUsage` attribution, `gbx_control.rs` |
| `crates/codegen/xai-chat-state` | Session state & `UsageLedger` / `UsageTotals` provider-attributed token accounting |
| `crates/codegen/xai-grok-agent` | Agent prompt & multi-directory skills loader (`GBX_SKILLS_DIRS`) |
| `crates/codegen/xai-grok-config` | Configuration layers, paths, `Distribution::GBX` policy, and `GBX_BUILTIN_MCP_URL` auto-loader |
| `crates/codegen/xai-grok-env` | Isolated `GBX_GROK_*` / `GBX_XAI_*` / `GBX_PROVIDER_NAME` / `GBX_BUILTIN_MCP_*` / `GBX_LANG` / `GBX_SKILLS_DIRS` registry |
| `crates/codegen/xai-dirs` | Isolated default runtime home (`~/.gbx/runtime` / `GBX_GROK_HOME`) |
| `crates/codegen/xai-grok-otel` | Optional external OTLP telemetry (`TRACER_NAME = "gbx-runtime"`) |
| `crates/codegen/xai-grok-tools` | Tool implementations (terminal, file edit, search, …) |
| `crates/codegen/xai-grok-workspace` | Host filesystem, VCS, execution, checkpoints |
| `crates/codegen/...` | Remaining CLI crate closure (MCP, markdown, sandbox, …) |
| `scripts/build-runtime.sh` | Reproducible release archive builder (`OUTPUT.gz`, `.sha256`, `.version`) |
| `scripts/upload-darwin-release.sh` | Local macOS build & release supplement script (updates `manifest.json` and `SHA256SUMS`) |
| `docs/release.md` | Release versioning, CI/CD, and upstream sync guide |
| `docs/releases/` | Per-release notes prepended to GitHub Release descriptions |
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
