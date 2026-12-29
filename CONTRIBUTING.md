# Contributing to MultiOut

Thank you for your interest in contributing to **MultiOut**! Bug reports, hardware test reports across real audio devices, documentation improvements, and pull requests are all welcome.

## Before Opening an Issue

1. Search existing [issues](https://github.com/CodesByNitin/multiout/issues) to avoid duplicates.
2. Review [README.md Troubleshooting](README.md#troubleshooting) and [docs/TESTING.md](docs/TESTING.md) to check known limitations (such as Windows default-device delay, Bluetooth A2DP latency, WASAPI Exclusive Mode, and DRM).
3. Use the appropriate issue template:
   - [Bug report](.github/ISSUE_TEMPLATE/bug_report.yml)
   - [Feature request](.github/ISSUE_TEMPLATE/feature_request.yml)

Never include passwords, tokens, private paths, or sensitive personal data in issues or logs.

## Development Setup

### Prerequisites

- Windows 10 (x64) or Windows 11 (x64)
- Rust stable (`1.92+` recommended for Tauri 2.13 / tao 0.38 / wry 0.58) with `rustfmt` and `clippy`
- Visual Studio 2022 Build Tools (**Desktop development with C++** + Windows 10/11 SDK)
- Node.js 20+ (`npm`)
- WebView2 Runtime

### Getting Started

```powershell
git clone https://github.com/CodesByNitin/multiout.git
cd multiout
npm.cmd install
npm.cmd run tauri -- dev
```

*(In PowerShell with script execution restricted, invoke `npm.cmd` rather than `npm`.)*

## Repository Structure

- `src/` — React 19 + TypeScript (strict) + Vite + Tailwind CSS frontend
- `src-tauri/src/audio/` — real-time WASAPI capture, lock-free ring buffer, mixer, resampler, drift sync, render threads, engine supervisor
- `src-tauri/src/devices/` — endpoint enumeration, device classification, MTA notifications, ID-keyed registry
- `src-tauri/src/commands/` — validated Tauri IPC command handlers
- `src-tauri/src/config/` — atomic JSON configuration & profiles
- `src-tauri/src/errors/` & `events/` — structured error types and typed event payloads
- `src-tauri/tests/` — integration tests
- `docs/` — architecture, audio engine, research, dependency, and testing docs

## Branch & Commit Conventions

Create feature or fix branches from the default branch using descriptive prefixes:

- `feature/short-description`
- `fix/short-description`
- `docs/short-description`
- `refactor/short-description`
- `chore/short-description`

Use [Conventional Commits](https://www.conventionalcommits.org/):

- `feat:` — new user-facing capability
- `fix:` — bug fix
- `docs:` — documentation-only changes
- `refactor:` — code restructuring without behavior changes
- `test:` — adding or updating tests
- `chore:` — tooling, CI, dependencies, release preparation

## Required Checks Before Submitting a PR

### Rust (`src-tauri/`)

```powershell
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

### Frontend (repository root)

```powershell
npm.cmd run typecheck
npm.cmd run build
```

*(ESLint is not currently configured; strict TypeScript checking via `tsc --noEmit` is enforced.)*

## Audio Engine & Security Guidelines

- **Real-time audio safety**: Audio capture/render loops must avoid heap allocations, blocking mutexes, filesystem I/O, synchronous logging, and UI calls.
- **No fake implementations**: Do not commit mock devices, fabricated benchmarks, or unverified hardware claims.
- **Tauri permissions**: Keep `src-tauri/capabilities/default.json` minimal — never expose shell execution or unrestricted filesystem access to the frontend.
- **Input validation**: Validate and clamp all IPC inputs on the Rust side.
- **Licensing**: Ensure new dependencies are permissively licensed and compatible with MIT. Update `docs/DEPENDENCIES.md` when adding direct dependencies.

## Documentation & Pull Requests

1. Update relevant docs (`README.md`, `docs/*.md`, `CHANGELOG.md`) when behavior, settings, or prerequisites change.
2. Fill out the [pull request template](.github/PULL_REQUEST_TEMPLATE.md) clearly, distinguishing automated tests from physical audio hardware tests you actually ran.
3. Keep PRs focused and small where possible.
4. Maintainers review PRs for correctness, real-time safety, Windows edge cases, and adherence to repository conventions.

By contributing, you agree that your contributions will be licensed under the repository's [MIT License](LICENSE) and that you will abide by our [Code of Conduct](CODE_OF_CONDUCT.md).
