🇧🇷 [Leia em português](docs/pt-BR/SECURITY.md)

# Security Policy

## Supported versions

Only the latest version receives security fixes.

| Version | Supported |
| ------- | --------- |
| 1.1.x   | Yes       |
| < 1.1   | No        |

If you are using an earlier version, update to the latest one before reporting a problem. It may already be fixed.

## How to report a vulnerability

Do not open a public issue for vulnerabilities. Use GitHub's private reporting:

1. Go to the **Security** tab of the repository.
2. Click **Report a vulnerability**.
3. Or open it directly: <https://github.com/actus7/buscaultra/security/advisories/new>

Describe the problem, how to reproduce it, the impact you expect, and the version you tested. A proof of concept helps but is not required.

## Timelines

This is a project maintained by one person, so these timelines are reasonable effort, not guarantees:

- **Acknowledgement**: within 7 days.
- **Initial assessment** (whether the problem is real and in scope): within 14 days of the acknowledgement.
- **Fix and release**: depends on severity and complexity. Critical issues get priority.

You will be kept informed at each step. If you get no response for more than 14 days after the acknowledgement, you can mention that in the advisory itself.

When the fix is released, the advisory is published and, if you want, your name is credited as the reporter. We ask that you wait for the disclosure before publishing details.

## Scope

In scope:

- **Windows service (`crates/service`)**: runs as SYSTEM and exposes a local named pipe, `\\.\pipe\buscaultra`, available only to locally authenticated users. Issues that let a standard user elevate privileges, bypass the pipe's authentication check, or perform actions they should not be able to perform are critical.
- **Content reading (`crates/content`)**: the `content:` feature reads files by impersonating the pipe client. Issues that let a user read files beyond the permissions of the user who made the query are critical.
- **NSIS installer (`installer/`)**: integrity problems, privilege escalation during installation, or unsafe paths.
- **Auto-updater (`crates/gui/src/update.rs`)**: checks this repository's GitHub releases over HTTPS and runs the downloaded installer. Issues that allow replacing the installer or the download address are critical.
- **MCP server (`bu.exe`, stdio mode)**: inputs that could lead to command execution, reading or writing outside the requested scope, or data leaking to third parties.
- **Dependencies**: vulnerabilities in dependencies only matter if BuscaUltra actually exposes them.

## Out of scope

- Issues that require the attacker to already have administrator privileges or physical access to the machine, without BuscaUltra expanding that access.
- Search results that show files the user can already see.
- Configuration weaknesses in Windows, NTFS, or other software.
- Automated reports from scanning tools without proof of real impact.
- Missing headers or hardening measures without practical consequence (BuscaUltra is not a website).
- Social engineering and attacks that depend on deceiving people.

If you are unsure whether something is in scope, report it anyway through the private channel.
