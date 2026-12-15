# Arcmin

A cosmic desktop console for building software with AI helpers.

Every project is a solar system. Open one, and a team of helpers (each a real Claude Code running on your own subscription) picks its own work and builds it planet by planet while you watch. Zoom out and the whole system glows as colored dots; zoom in to see each world being made.

- **Kepler**: your guide in the Dashboard Manager. Plans new projects, answers questions, diagnoses problems.
- **Helpers**: as many as you like, with human names, who can all see what each other is doing.
- **Project board**: Planning, Building, Finished, with a live screenshot of each project.
- **Stargazer** (planned): a built-in taste picker for design choices.
- **Image Studio**: free image generation on your own graphics card (Windows only for now).

Status: early and still being built. Written in Rust. The original plan is in [docs/PLAN.md](docs/PLAN.md).

## Download

**The first download isn't out yet.** When it is, it will be on the [Releases page](https://github.com/Rendergy/arcmin/releases), for Windows and Mac.

You'll need a paid Claude plan (Pro or higher). Arcmin can install everything else it needs the first time you open it.

### If your computer shows a warning

You may see a warning the first time you open Arcmin. That's because Arcmin is new and isn't signed with a paid Microsoft or Apple certificate yet, so your computer doesn't recognize who made it. It doesn't mean a virus was found.

**On Windows** ("Windows protected your PC"):

1. Click **More info**.
2. Click **Run anyway**.

**On a Mac** (Arcmin "was not opened"):

1. Click **Done**. Don't move it to the Trash.
2. Open **System Settings**, then **Privacy & Security**.
3. Scroll down to the message about Arcmin and click **Open Anyway**.

Only do this for a copy of Arcmin you downloaded from this project. If a warning says it found a virus or malware, don't open the file, and please [tell us](https://github.com/Rendergy/arcmin/issues).

Licensed under the [MIT License](LICENSE).

Arcmin is an independent project, not affiliated with or endorsed by Anthropic. It uses your own Claude Code install and sign-in.

## Building it yourself

You need [Rust](https://rustup.rs), [Claude Code](https://claude.com/claude-code) (installed and signed in), and two build tools:

```
rustup target add wasm32-unknown-unknown
cargo install --locked trunk tauri-cli
cargo tauri dev
```

The screens are written in Rust with [Leptos](https://leptos.dev) and compiled to WebAssembly; the app around them is [Tauri](https://tauri.app). Kepler and the helpers are your own Claude Code, started in its streaming mode.

The Outfit typeface is by the Outfit Project Authors, under the SIL Open Font License (see `assets/fonts/OFL.txt`).
