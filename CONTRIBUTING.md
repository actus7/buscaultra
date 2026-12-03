🇧🇷 [Leia em português](docs/pt-BR/CONTRIBUTING.md)

# Contributing to BuscaUltra

Thanks for wanting to help. This guide explains how to report problems, suggest ideas, set up your environment, and send changes.

BuscaUltra is licensed under the [PolyForm Noncommercial 1.0.0](LICENSE). The source code is public, but commercial use is not allowed. Please also read [Contribution licensing](#contribution-licensing) before you send code.

## Reporting a bug

1. Search the [issues](https://github.com/actus7/buscaultra/issues), open and closed, to see whether someone has already reported it.
2. Open a [bug report](https://github.com/actus7/buscaultra/issues/new?template=bug_report.yml) and fill in the form: BuscaUltra version, Windows version, steps to reproduce, what you expected, and what happened.
3. If you can, attach the log. It lives in `%ProgramData%\BuscaUltra`. Review it before attaching and remove personal paths or file names, if any.

Security vulnerabilities do not go in public issues. See [SECURITY.md](SECURITY.md).

## Suggesting an idea

Open a [feature request](https://github.com/actus7/buscaultra/issues/new?template=feature_request.yml) and describe the problem you want to solve, not only the solution. Small, focused ideas have a better chance of being accepted. For large changes, discuss the idea in an issue before you start coding.

## Setting up your environment

You need:

- Windows 10 or 11, 64-bit
- Rust 1.91 or newer, with the `x86_64-pc-windows-msvc` target (install it with `rustup`)
- The Visual Studio build tools (C++), required by the MSVC target

To run the tests and the linter:

```powershell
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings
```

Clippy runs with `-D warnings`, so any warning fails the check. Fix the warning instead of silencing it, unless there is a clear, commented reason.

### Running without installing the service

BuscaUltra normally runs as a Windows service, with access to the NTFS MFT/USN, which requires elevated privileges. To develop without installing anything, use console mode with its own data directory. In one terminal:

```powershell
$env:BUSCAULTRA_DATA = "$PWD\target\dev-data"
cargo run -p buscaultra-service -- console
```

In another terminal, in the same repository:

```powershell
cargo run -p buscaultra
```

## Style and workflow

- **Commit messages** follow [Conventional Commits](https://www.conventionalcommits.org/) and are written in English: `type: description`, with a short description. Accepted types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `chore`, `ci`. Example: `fix: open the context menu with the Menu key`.
- **Issues and pull requests** are welcome in English or Portuguese.
- **Pull requests** should be small and focused on one thing. A PR that mixes refactoring, fixes, and features is hard to review and takes longer to merge.
- **Tests**: new logic needs tests. Bug fixes should come with a test that fails before the fix and passes after it.
- **Before opening a PR**, run `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets -- -D warnings`.
- Use the [PR template](.github/pull_request_template.md) and fill in the checklist.

## Contribution licensing

BuscaUltra is published under the PolyForm Noncommercial 1.0.0. To keep that model working, contributions follow two rules.

**1. Developer Certificate of Origin (DCO).** Every commit needs a `Signed-off-by` line with your name and email. It confirms that you have the right to submit that code. Use `git commit -s` to add it. The full text of DCO 1.1 is at <https://developercertificate.org/>. If you forget, add it afterwards with `git commit --amend -s` (or `git rebase --signoff` for several commits).

**2. Grant of rights to the maintainer.** By submitting a contribution, you agree that the project maintainer, Alex Schmitt, may relicense that contribution, including under commercial terms. In practice, your code may become part of versions of BuscaUltra released under another license, including a license that allows commercial use. You still own what you wrote. You only grant the right to use, modify, and redistribute it under other licenses, non-exclusively and at no cost.

If you cannot or do not want to grant this right, do not submit the contribution. You can always report problems and suggest ideas.

## Questions

If something is unclear, open an issue with your question. Ask before you spend hours on a change that may not be merged.
