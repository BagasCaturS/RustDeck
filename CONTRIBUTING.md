# Contributing to RemoteDeck

Thanks for taking the time to help improve RemoteDeck! Bug reports, feature ideas, documentation fixes, and pull requests are all welcome.

## Reporting bugs and requesting features

- Search existing [issues](../../issues) first to avoid duplicates.
- For bugs, include your Windows version, RemoteDeck version, steps to reproduce, expected vs. actual behavior, and relevant logs/console output.
- For security issues, **do not** open a public issue — follow [SECURITY.md](SECURITY.md).
- If you plan a large change, open an issue to discuss the approach first. The roadmap in [tasks/todo.md](tasks/todo.md) lists current priorities and known gaps.

## Development setup

Prerequisites:

- Windows 10/11 x64
- Rust 1.85+ (edition 2024) with the default MSVC toolchain
- Visual Studio Build Tools with the *Desktop development with C++* workload
- WebView2 Runtime (for running the desktop shell)

```powershell
git clone https://github.com/BagasCaturS/RustDeck.git
cd RustDeck
cargo run
```

## Before submitting a pull request

Run the same checks as CI:

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

Guidelines:

- Keep pull requests focused; separate unrelated refactors from fixes/features.
- Follow existing patterns and keep the embedded HTML/CSS/JS dependency-free (no Node build step).
- Add or update unit tests for protocol, layout validation, server logic, and other non-UI behavior.
- Do not commit personal config or credentials (`discord.json`, `layout.json`, `auth.json`, `network.json`).
- Ask before adding new crates; the project aims to keep dependencies lean.
- Describe what changed and why, and include screenshots/GIFs for UI changes when possible.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
