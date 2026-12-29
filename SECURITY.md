# Security Policy

## Supported Versions

Only the latest release line receives security fixes.

| Version | Supported |
| --- | --- |
| `1.0.x` | Yes |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

When this repository is public, report vulnerabilities privately using GitHub's
**Private Vulnerability Reporting** feature:

1. Navigate to the repository's **Security** tab:
   `https://github.com/CodesByNitin/multiout/security/advisories/new`
2. Submit a private advisory describing the issue.

*(Maintainer setup note: ensure **Private vulnerability reporting** is enabled
under **Settings → Code security and analysis** before making the repository
public.)*

## What to Include

To help reproduce and resolve the issue quickly, please include:

- MultiOut version and Windows version/build
- Component affected (e.g., Tauri IPC command, capabilities, config parser, WASAPI audio engine, installer)
- Clear reproduction steps or a minimal proof of concept
- Expected impact and any suggested mitigation

Do not attach passwords, API tokens, or unnecessary personal data.

## Response Process

As a small open-source project, response targets are best-effort:

- **Acknowledgement**: aim to respond within 5 business days.
- **Triage & fix**: confirmed issues are investigated privately, patched in a release, and disclosed only after a fix is available (or coordinated with the reporter).
- **Credit**: reporters may be credited in release notes if they wish.
