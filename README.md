# Arcmin

A cosmic desktop console for building software with AI helpers.

Every project is a solar system. Open one, and a team of helpers (each a real Claude Code running on your own subscription) picks its own work and builds it planet by planet while you watch. Zoom out and the whole system glows as colored dots; zoom in to see each world being made.

- **Kepler**: your guide in the Dashboard Manager. Plans new projects, answers questions, diagnoses problems.
- **Helpers**: as many as you like, with human names, who can all see what each other is doing.
- **Project board**: Planning, Building, Finished, with a live screenshot of each project.
- **Stargazer**: a built-in taste picker for design choices.
- **Image Studio**: free image generation on your own graphics card.

Status: early planning. Written in Rust. See [docs/PLAN.md](docs/PLAN.md).

Licensed under the [MIT License](LICENSE).

Arcmin is an independent project, not affiliated with or endorsed by Anthropic. It uses your own Claude Code install and sign-in.

## Running it (for now)

You need [Rust](https://rustup.rs), [Claude Code](https://claude.com/claude-code) (installed and signed in), and two build tools:

```
rustup target add wasm32-unknown-unknown
cargo install --locked trunk tauri-cli
cargo tauri dev
```

The screens are written in Rust with [Leptos](https://leptos.dev) and compiled to WebAssembly; the app around them is [Tauri](https://tauri.app). Kepler is your own Claude Code, started in its streaming mode and kept in plan mode (it looks and plans, it doesn't build).

The Outfit typeface is by the Outfit Project Authors, under the SIL Open Font License (see `assets/fonts/OFL.txt`).
