# Vela

<p align="left">
  <img src="assets/icon.svg" alt="Vela icon" width="96" />
</p>

<p align="left">
  <a href="./README.md">简体中文</a> | <strong>English</strong>
</p>

<p align="left">
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-Stable-000000?logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black" alt="React 19" />
  <img src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux%20Server-4A90E2" alt="Platform" />
  <img src="https://img.shields.io/badge/Privacy-Local--First%20%26%20Zero%20Telemetry-10B981" alt="Privacy" />
  <img src="https://img.shields.io/badge/License-MIT-F59E0B" alt="MIT License" />
</p>

**Vela** is a native, local-first AI client manager and high-availability API gateway for **macOS**, **Windows**, and **Linux servers** (built with **Tauri 2 + Rust + React 19**).

Designed for developers working across **Codex**, **Claude Code**, **Grok Build**, **DSH**, **Antigravity** (the app and the `agy` CLI), and **pi** (`pi-coding-agent`), Vela provides a unified local workbench to manage multi-platform credentials, route local traffic with automatic failover, safely edit client configurations, and track real-time quotas and granular token usage.

> **Security & Privacy Commitment**: All account credentials, provider API keys, and configuration files are stored strictly inside your local user directory (`~/.vela` with `0700`/`0600` permissions). **Zero telemetry, zero cloud sync, and no data is ever uploaded to any third-party or project server.** Codex's official direct mode keeps official and third-party API settings apart strictly on local files and does not guarantee bypassing upstream platform risk controls.

---

## Key Features

### 1. Real-Time Quota Tracking & Cache Savings Analytics (Claude Code, Antigravity & pi)
- **Remaining Quota Indicators**: Displays real-time remaining quota percentages across **Claude Code** windows (`5h`, `7d`, `Sonnet`, `Opus`), **Antigravity** dual-track windows (`Gemini` & `Claude / GPT` `5h` / `7d`), and the Anthropic (Claude Pro/Max) and ChatGPT Plus/Pro (Codex) subscription sign-ins of **pi**, complete with status color coding and a header ring indicator highlighting the most constrained window. A period reset ahead of its time, such as a limit reset used on claude.ai or in the desktop app, is detected and its usage is counted from the reset.
- **Token Breakdown & Cache Savings (USD)**: Automatically separates fresh input, cache reads, cache writes, visible output, and reasoning tokens. Visual meters display **cache hit rates** and **reasoning token ratios**, while calculating exact **estimated cache savings in USD** from historical pricing snapshots.
- **Bidirectional Deduplication & Bill Export**: Correlates live gateway streaming metrics (TTFT, generation TPS, cache TTL tiers, reasoning tokens, and web search billing) with incremental local session file cursors across all clients to prevent double-counting. Supports exporting second-accurate bills for **Claude Code**, **Antigravity app**, and **pi**, with optional atomic pruning of settled history.

### 2. Menu Bar Quick Panel & System Sleep Control
- **Lightweight Tray Access**: Left-click the menu bar / system tray icon to open the code-split Quick Panel, allowing instant switching between **`Codex` · `Claude` · `agy` · `Grok` · `DSH` · `pi`** (Settings lets you choose the enabled platforms per instance; the main window's client switcher follows) with independent state memory and real-time synchronization.
- **In-Place Queue & Rate Management**: Reorder provider priority via drag-and-drop, inspect account balances, adjust concurrency caps and RPM limits inline, reset circuit breakers, resend individual requests pending for over 60 seconds, or cleanly terminate background CLI processes per platform—all without opening the main window.
- **Per-Platform Freeze, Scheduled Resume & Clamshell Sleep Guard**: Freeze any of the six platforms independently with optional scheduled resume, or engage **Global Freeze** to pause all gateway traffic—in-flight requests finish safely while new requests wait with paused timeout budgets. On macOS, the clamshell power helper turns off automatically only once Global Freeze finishes draining; see [Quick Panel & System Controls](docs/controls.md).

### 3. Single-Port Multi-Client Gateway & Zero-Downtime Failover
- **Single-Port Token Multiplexing**: Listens on `127.0.0.1:43721` by default, authenticating and routing each client via dedicated local bearer tokens on `/` and `/v1`. Passes HTTP, SSE, and native WebSocket streams through with zero lossy protocol conversion.
- **Codex Thread Affinity & Compaction Handoff**: Accurately distinguishes true Codex `thread-id`s from cache `session-id`s and empty warmups. Supports per-provider **New Thread Takeover** and **Post-Compaction Takeover** with atomic epoch handoffs that never replay already-streamed output.
- **pi Side by Side**: pi has no "current provider", so Vela writes a `vela` node into `models.json` (each model carries the address of its own protocol; Responses, Chat Completions, Messages, and Gemini requests each go to providers of that protocol), listed in pi's `/model` beside your own providers and OAuth subscriptions. **OAuth subscriptions and your other providers keep connecting directly; Vela does not forward them.** pi can also **link straight to the other platforms' gateways**: a `vela-<platform>` node each for Codex, Claude Code, Antigravity, Grok Build, and DSH sends requests into that platform's provider queue, sharing its concurrency, circuit breaking, and quota. pi's own providers can be imported from pi's `models.json` or from CC Switch, pi's default model can optionally be set to a gateway model, and pi conversations are told apart by session and protocol so a provider can take **New Thread Takeover**.
- **Multi-Endpoint Probing & Fault Policies**: Supports 1 primary address and up to 8 auxiliary `base_url`s per provider with credential-free header latency probing to automatically select the fastest healthy endpoint. Includes a structured error classifier, and an upstream error in the log can be added as a custom fault rule directly.
- **Compaction, Auxiliary & Web Search Request Routing, Endless Mode**: Codex and Claude providers can each take over compaction requests and auxiliary requests (auto-approval, titles, summaries, memory), and Codex, Claude, and Grok providers can take over web search requests, each on a model and reasoning effort you name. DSH providers can take over the searches and page fetches of its `web_search` and `web_fetch` tools (while attached, Vela points the two tools at the local gateway; they are charged per request). The compaction, auxiliary, search, fetch, and ordinary queues are isolated from one another and each tried in list order: a request that has takers stays among them. Endless mode keeps transient failures inside the gateway, retrying on the same provider at separate risk-control, rate-limit, and ordinary intervals that scale with provider load. See [Gateway Routing & Failover](docs/gateway.md).

### 4. Multi-Platform Account Vault & Dual-Mode Configuration Center
- **Centralized Account Vault**:
  - **Codex**: Supports browser OAuth, device-code login, lossless token refresh, official direct mode, and batch import/export for Codex / Sub2API / CLIProxyAPI / CC Switch formats.
  - **Antigravity**: Automatically picks up OAuth accounts signed in inside the app, with one-click switching, rename, and delete across multiple accounts. The `agy` CLI shares the same sign-in, and Vela warns when `agy` sessions are still running.
  - **pi**: Picks up every provider sign-in (OAuth and API key) made with `/login` in pi and switches them per provider. A switch replaces only that provider's entry in `auth.json`, and pi's next request uses the new account without a restart. Accounts can be renamed, split when wrongly merged, and exchanged in Vela's own file format; a Google AI Ultra sign-in is asked of Google once while its token is valid, so signing in again no longer adds an account. Vela neither signs in for pi nor renews its tokens.
- **Visual Form + Code Dual-Mode Editor**:
  - **Claude Code** (`settings.json`) and **Antigravity** (the app's `config.json` and the CLI's `settings.json`) offer synchronized grouped forms and JSON tree editors that **losslessly preserve unknown custom fields and plugin settings**, complete with secret masking, redacted diff previews, and one-click backup restore. **pi**'s `settings.json` and `models.json` get the same visual + JSON editing; `models.json` keeps its `//` comments and trailing commas, the gateway's `vela` and `vela-*` nodes are read-only there, and `auth.json` is shown only as a summary of its sign-ins.
  - **Codex / Grok Build** (`config.toml`) and **DSH** (YAML patches) add visual settings on top of syntax highlighting, live validation, and external-edit conflict protection: common options are grouped into forms, every other key appears in a structure tree, `true` / `false` and `0` / `1` values become switches, and saving only touches the keys you edited.

### 5. Provider Connectivity Testing & Model Fingerprint Attribution
- **Streaming Tests & Offline Fingerprint Attribution**: Run per-provider streaming chat tests, [ModelTrace](https://github.com/Hanmo123/ModelTrace) and [LM Detector](https://github.com/Ikaleio/dubias) (`lmfpd`) model fingerprint challenges, and optional tokenizer probes. All reference comparisons and closed-set statistical attribution scoring are executed offline locally without routing through upstream proxy services.
- **Adaptive Scheduled Inspections**: Configure fixed intervals or traffic-aware dynamic schedules (5–30 minutes based on last-hour request volume, auto-pausing when idle). When statistical attribution results trigger locally configured degradation threshold rules (supporting strict/lenient modes), Vela automatically flags the endpoint and removes it from the active routing queue.

### 6. Atomic Configuration Transactions & Compact Local Storage
- **Self-Healing Cross-File Transactions**: Every client configuration takeover and restore is guarded by private transaction journals (`gateway-takeover.json`, etc.) and optimistic revision locks—automatically rolling back or completing interrupted writes on startup before services initialize, never corrupting original user configurations.
- **Zstd Dictionary-Compressed SQLite**: Separates hot metric columns from deduplicated pricing snapshots and Zstd-compressed diagnostic blobs, maintaining the main database and WAL around an `~80 MiB` steady-state target (archiving routine diagnostics after 7 days and compacting daily rollups after 30 days).

### 7. In-App Updates & Agent Version Management
- **Direct In-App Updates**: When an automatic or manual check finds a new release, read its notes in Settings, then download it, verify its signature against the built-in public key, and install it in one step; Vela restarts as the new version with the gateways back as they were. A failed update keeps the current version. See [Quick Panel & System Controls](docs/controls.md).
- **One-Click Agent Update Check**: Settings lists the installed and latest versions and the install source of Codex, Claude Code, `agy`, Grok Build, DSH, and pi on the selected instance, compared on each one's own channel. Those from a known source can run their own update command in one click, with the version checked again afterwards; the others show a command to copy.

---

## Client Support Matrix

| Client | Quick Panel | Default Local Gateway | Auth & Integration | Configuration Editor | Usage & Quota Analytics |
| --- | --- | --- | --- | --- | --- |
| **Codex** | `Codex` | `127.0.0.1:43721/v1` | Cross-file Bearer or API Key transactions; ChatGPT OAuth vault & official direct mode; one-switch model list takeover | `config.toml` validation, managed field guards & backup restore | Live gateway metering + active/archived local session deduplication |
| **Claude Code** | `Claude` | `127.0.0.1:43721` | `settings.json` env integration; providers may use a Vertex AI Key | `settings.json` **Visual (5 groups) + JSON** dual-mode editor | **Official 5h/7d/Sonnet remaining %** + main/subagent deduplication + **Bill export** |
| **Antigravity** | `agy` | `127.0.0.1:43721` (`agy` CLI only; the app connects directly) | An `agy` shell function written to your shell startup file routes the CLI through the gateway, with Gemini API Key or Vertex AI Key providers; the app's OAuth accounts are auto-detected with multi-account switching | App `config.json` and CLI `settings.json` **Visual + JSON** dual-mode editor | **Gemini & Claude/GPT dual-track remaining %** + gateway metering deduplicated against app / CLI sessions + **Bill export** |
| **Grok Build** | `Grok` | `127.0.0.1:43721/v1` | Dedicated managed API model coexisting with native official OAuth models; one-switch model list takeover | `config.toml` validation & `endpoint.env` import preview | Live gateway metering + per-turn multi-model session stats |
| **DSH** | `DSH` | `127.0.0.1:43721/v1` | Chat Completions protocol; multi-profile sync & official model catalog mapping; optional takeover of the `web_search` / `web_fetch` tools | `desktop` / per-profile YAML patch editor & recovery | Live gateway request, model invocation & per-request search / fetch metering |
| **pi** | `pi` | `127.0.0.1:43721/v1` (Responses, Chat Completions), `127.0.0.1:43721` (Messages), `127.0.0.1:43721/v1beta` (Gemini) | A `vela` node in `models.json`, each model on its own protocol, plus links to other platforms' gateways (`vela-<platform>` nodes); coexists with pi's own providers and OAuth subscriptions (subscriptions bypass the gateway); provider import from `models.json` and CC Switch; multi-account switching in `auth.json` | `settings.json` / `models.json` **Visual + JSON** dual-mode editor, read-only `auth.json` summary | Gateway metering + local session deduplication (linked requests included); official quota of Anthropic / ChatGPT subscription sign-ins, local usage of Google AI Ultra + **Bill export**; errors from pi sessions on the log page |

---

## Architecture Overview

```mermaid
flowchart LR
  subgraph Clients["Local AI Clients"]
    Codex["Codex"]
    Claude["Claude Code"]
    Grok["Grok Build"]
    DSH["DSH"]
    AG["Antigravity\n(App / agy CLI)"]
    PI["pi"]
  end

  subgraph Core["Vela Core (Tauri 2 / Rust)"]
    GW["Shared Loopback Gateway\n127.0.0.1:43721"]
    Watch["Atomic Config Transactions & File Watcher"]
    Sync["Incremental Session Sync & Quota Collector"]
    DB[("SQLite Usage Store (Zstd)\n+ Private Vault & Journals")]
  end

  subgraph UI["Code-Split Frontend (React 19)"]
    Main["Main Window (AppEntry)\nAccounts / Config / Gateway / Usage / Logs"]
    Quick["Tray Quick Panel (QuickEntry)\nCodex · Claude · agy · Grok · DSH · pi"]
  end

  Upstreams["Upstream API Providers"]
  Direct["pi's OAuth Subscriptions & Other Providers"]

  Codex & Claude & Grok & DSH & AG & PI -->|"Per-Client Local Token (HTTP / SSE / WS; agy CLI only; pi's vela node only, links through each platform's key)"| GW
  GW -->|"Fault Policy / Thread Affinity / Endpoint Probing"| Upstreams
  PI -->|"Direct, Not Through the Gateway"| Direct
  Codex & Claude & Grok & DSH & AG & PI <-->|"Atomic Writes / File Events / Read-Only Sync"| Watch & Sync
  GW & Sync --> DB
  Main & Quick <-->|"On-Demand Visible Window IPC"| Core
```

---

## Installation & Checksum Verification

Download the installer for your platform from [GitHub Releases](https://github.com/lich13/vela/releases):

- **macOS (Apple Silicon)**: `.dmg` disk image (ad-hoc signed; if Gatekeeper prompts on first launch, confirm opening under **System Settings → Privacy & Security**).
- **Windows (x64)**: NSIS `.exe` installer (confirm execution if prompted by SmartScreen). To upgrade, run the new installer directly: it installs over the existing version without uninstalling first, and your settings and data are kept.
- **Linux Server (x86_64, glibc 2.35+)**: `vela-server_<version>_x86_64-linux.tar.gz`, headless systemd service installed via `sudo sh ./install.sh` and controlled over SSH from your desktop Vela app; see [docs/server.md](./docs/server.md).

Verify the downloaded installer against the `SHA256SUMS` file attached to the same release:

```sh
# macOS
shasum -a 256 -c SHA256SUMS --ignore-missing
```

```powershell
# Windows PowerShell
Get-FileHash .\Vela_*.exe -Algorithm SHA256
```

From v0.61.0 on, Vela updates itself from **Check for updates** in Settings (download, signature check, install, and restart); v0.60.0 and earlier need v0.61.0 installed by hand once. The `*.app.tar.gz`, `*.sig`, and `latest.json` assets of a release are for in-app updates; manual installs still use the `.dmg` / `.exe`.

See [RELEASE.md](./RELEASE.md) for the full release history.

---

## Quick Start

1. **Configure & Enable the Gateway**: Open the **Gateway** tab in the main window, select your target client (Codex / Claude Code / Antigravity `agy` / Grok Build / DSH / pi), add upstream providers, and configure queue order, concurrency, and RPM limits. Toggle the gateway switch on and restart the corresponding client to apply (switching providers while running only affects new requests without interrupting active streams). pi needs no restart: once the gateway is on, pick `vela/<model>` in pi's `/model`.
2. **Control from the Quick Panel**: Click the menu bar / system tray icon to open the Quick Panel. Switch between **`Codex` / `Claude` / `agy` / `Grok` / `DSH` / `pi`** in one click to reorder providers, check balances, resend long-waiting requests, or engage **Global Freeze**.
3. **Monitor Quotas & Export Bills**: Switch to the **Claude Code**, **Antigravity**, or **pi** view under the **Usage** tab to inspect remaining quota percentages, token mix breakdowns, estimated cache savings, and session rankings, or click **Export Bill** to generate an itemized statement.
4. **Edit Configs Safely**: Use the visual form or code editor under the **Config** tab to maintain client configurations. Preview redacted diffs before saving, and restore the previous backup with one click if needed.

Further documentation:
- [Design System & Interaction Spec (DESIGN.md)](./DESIGN.md) · [Privacy & Security Boundaries (PRIVACY.md)](./PRIVACY.md)
- [Client Integration & Config (docs/clients.md)](./docs/clients.md) · [Gateway Routing & Failover (docs/gateway.md)](./docs/gateway.md)
- [Quick Panel & System Controls (docs/controls.md)](./docs/controls.md) · [Usage Accounting & Pricing (docs/usage.md)](./docs/usage.md) · [Data Directory & Recovery (docs/data.md)](./docs/data.md) · [Server Edition & Instance Switching (docs/server.md)](./docs/server.md)

---

## Local Development & Verification

### Prerequisites
- **Node.js** & **pnpm**: Current stable release (with `--frozen-lockfile`)
- **Rust**: Stable toolchain (see [rust-toolchain.toml](./rust-toolchain.toml))
- **Platform dependencies**: See [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/)

### Verification Commands

```sh
# 1. Install frontend dependencies
pnpm install --frozen-lockfile

# 2. Frontend unit tests, typecheck, and production build
pnpm test
pnpm build

# 3. Rust unit tests, Clippy lints, and formatting check
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
```

- **Privacy & Network Boundaries**: Documented in [PRIVACY.md](./PRIVACY.md).
- **Dependabot & Dependency Policy**: Checks compatible `minor/patch` updates for Cargo, npm, and GitHub Actions every Monday (ignoring breaking major upgrades and grouping frontend updates into a single `frontend-compatible` group to avoid lockfile conflicts).
- **Security Reporting**: Please report security vulnerabilities privately via [GitHub Security Advisories](https://github.com/lich13/vela/security/advisories/new).

---

## Open-Source Acknowledgments & Disclaimers

### Third-Party Acknowledgments
- **Model Fingerprint Attribution Algorithms & Public Reference Banks**:
  - **[ModelTrace](https://github.com/Hanmo123/ModelTrace)** (derived from [xqy2006/ModelTrace](https://github.com/xqy2006/ModelTrace), MIT License, Copyright (c) 2026 xqy2006): Provides the long-integer sequence challenge design, Hellinger statistical attribution algorithm reference, and the `unified_bank.json` public reference bank.
  - **[LM Detector](https://github.com/Ikaleio/dubias)** (`lmfpd`, MIT License, Copyright (c) 2026 xqy2006): Provides the offline fingerprint challenge and scoring Rust SDK (`lmfpd`), tokenizer posterior probing algorithm reference, and public model reference bundle.
- For the complete list of third-party components, algorithm port notes, and license texts, see [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) and the [licenses/](./licenses/) directory.

### Model Fingerprinting & Degradation Detection Disclaimer
1. **Statistical Attribution Nature (Not Authenticity Certification)**: Both ModelTrace and LM Detector perform **closed-set statistical distribution ranking (Closed-set Statistical Attribution)** against currently bundled or public reference banks—not cryptographic model identity authentication or official signature verification. Unlisted models will still be matched to the closest known candidate in the reference bank; fine-tuning/quantization, sampling parameters, system prompts, context environment, and gateway post-processing can all significantly affect matching scores and rankings.
2. **No Evaluation or Endorsement of Providers**: All tests are configured and initiated locally by the user solely to assist local gateway routing. **Results do not constitute model authenticity certification, service quality endorsement, or fraud accusation against any third-party API provider, relay, or channel.** Do not use test results, confidence rankings, or degradation flags from this software as the basis for complaints, refunds, claims, public accusations, or any legal disputes.
3. **Separation of Liability from Upstream Projects**: ModelTrace and LM Detector provide only the underlying challenges, statistical scoring algorithms, and public reference data. The strict/lenient degradation threshold rules and automatic queue removal policies in Vela are independently defined and executed by Vela, and are unrelated to the upstream projects or their authors. Neither the upstream authors nor the authors of this project assume any direct or indirect liability for detection results or any disputes arising therefrom.
4. **Cost & Compliance Responsibility**: Direct connection tests, tokenizer probes, and scheduled inspections send requests directly to user-configured endpoints using user-provided credentials without routing through any third-party detection proxy. Any resulting API token consumption and compliance with the target provider's Terms of Service (ToS) are the sole responsibility of the user.

---

## Community

For bug reports and feature requests, please use [GitHub Issues](https://github.com/lich13/vela/issues).

Special thanks to the [LINUX DO](https://linux.do) community for providing an open and welcoming platform for technical exchange.

---

## License

[MIT License](./LICENSE). Vela is an independent open-source project and is not affiliated with OpenAI, Anthropic, xAI, Google, or any of the integrated third-party open-source projects.
