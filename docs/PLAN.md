# Arcmin: plan (draft 2, 2026-12-14)

A desktop app that replaces Mochi Garden. You see projects instead of terminal sessions. Inside each project, any number of Claude "helpers" build a solar system you can watch.

## How it runs (the important part for a public app)

- **Helpers are the real `claude` CLI.** Each user installs Claude Code and signs in through Anthropic's own sign-in. The app never sees or handles that login. This is how Mochi Garden works too ("Every tab runs the real claude CLI with your own login"). Each user pays with their own subscription.
- **Policy note:** Anthropic's Agent SDK docs say third-party products may not *offer* claude.ai login or subscription rate limits "unless previously approved". Launching the user's own installed CLI is the same gray zone Mochi Garden sits in. Before the public launch: check with Anthropic, never use "Claude Code" as our product's name or branding, and say "independent, not affiliated with Anthropic" (as Mochi Garden does).
- **Desktop shell:** Tauri (Windows + Mac, small installer, auto-update), same as Mochi Garden. The UI is a web page drawn with WebGL (PixiJS for 2D or Three.js for 3D, chosen after the look is picked).
- **Events and usage:** each helper is launched with a settings file that adds HTTP hooks (every tool use, stop, question and permission request goes to the app) and a status line that reports `rate_limits` (five_hour / seven_day), the same method Mochi Garden uses.
- **No collisions:** each helper works in its own git worktree, and the app merges finished work back to the main branch.

## All Rust (decided 2026-12-14)

- **App shell and backend:** Tauri 2 (Rust). It handles:
  - Launching `claude` in terminals (portable-pty).
  - The hook + status line server (axum).
  - The Star Chart MCP server (rmcp, the official Rust MCP SDK).
  - Git worktrees.
  - Screenshots.
  - Image generation.
- **Screens and panels:** Leptos (Rust compiled to WebAssembly). This covers the board, the chat, settings and cards. Only the styling (CSS) isn't Rust.
- **Solar system:** Bevy (a Rust game engine) drawing into the window, for bloom, particles, smooth zoom and heavy animation.
- **Terminal view:** a Rust terminal emulator (alacritty_terminal) instead of xterm.js.
- **Nothing reused from Mochi Garden.** Everything is written from scratch (decided 2026-12-14).

## Name and camera (2026-12-14)

- **Name: Arcmin** (ARK-min, the arcminute). The assistant is **Kepler**. Name check 2026-12-14: no ARCMIN trademark found (closest is ARCMINAXIS, Melexis sensors). The crates.io name `arcmin` is free. GitHub `arcmin` is an empty 2017 personal account, so use an org like `arcmin-app` (free). arcmin.com is parked (maybe for sale), arcmin.app is registered by someone else, and arcmin.dev, arcmin.io and getarcmin.com did not resolve (probably free).
- **Camera:** top-down view.
  - Zoomed far out: the whole system in motion, each planet a small glowing dot in its own color.
  - Zooming in: more detail and color.
  - Zoomed all the way in: a slightly tilted 2.5D look (still drawn flat, not real 3D).
  - No minimap or second view. All zooming happens in the one main view (the Star Chart). Scroll out to see the whole system as glowing dots, scroll in for detail.

## Our own Curator ("Stargazer", working name)

- **Head-to-head picks:** two options at a time, the winner advances.
- **Refine cards:** Keep, or write a note, or draw red marker on the image.
- **Taste board:** what you Keep becomes a star in your taste constellation. Taste rules show as headlines.
- **For the helpers:** Claude uses it through MCP tools served by the app, the same way I use Curator now.

## Image Studio, free for users

- Runs an open image model on the user's own graphics card with candle (Hugging Face's Rust ML library). No subscription and no API key.
  - Model: FLUX.1-schnell (Apache 2.0, OK for a public app) or SDXL. Downloaded once on first use (several GB).
  - An 8 GB graphics card (for example an RTX 5060) can run a compressed FLUX schnell or SDXL in roughly 10-30 s per image (estimate).
  - With no good graphics card, it falls back to a small, fast model, which is slower and lower quality.
- **For UI and website ideas,** Claude builds a live mockup page (HTML/SVG) instead. That's free under the user's Claude plan, and it's a real, clickable example.
- Optional later: plug in a paid image service for higher quality.

## The pieces

1. **Dashboard Manager (home):** a Claude used only to plan, answer questions, set things up and diagnose other projects. It can read other projects' Star Charts and logs.
2. **Project board:** Planning, Building and Finished columns of square cards, each showing a live screenshot. Drag between columns. Moving a card to Finished sets off a supernova.
3. **New-project flow:**
   - Category: Game, Website, App/Software, or Mix.
   - Where it's built: Roblox Studio, Unity, Godot, web browser, etc.
   - Plan mode starts with "Tell me about your game."
   - Clickable multiple-choice answers, or type your own.
   - Research, then a final brief: features (which become planets), chosen language and why, and a time estimate.
4. **Project view (the solar system):**
   - Every project starts as one star. A random type is rolled: Normal, Ordered, Anti-Ordered, Mixed, Binary, Multi-Star, or rarely Collapsed (a black hole).
   - Zoom and pan. Planets orbit with real-looking motion.
   - Age is counted in orbits.
   - A habitability meter.
5. **Helpers:**
   - Each gets a random human name and a ship.
   - A shared **Star Chart** lets each one see everyone's claims and progress. It's served to the helpers as an MCP server by the app.
   - Free will: each helper claims its own task and designs its planet (color, type, habitable or not, distance, gravity). The user can't steer them.
   - A planet's size comes from the tokens spent on it.
   - Tethers show what each helper is on right now. A flare means a helper needs permission.
6. **Rocket suggestions:** when a helper has a real idea, a "?" rocket flies in. Clicking it shows the idea with "Let's do it" / "No thanks", then "Keep offering suggestions?" yes / no.
7. **Settings tab:** every Claude Code setting as plain controls: model, effort, permission mode, thinking, output style, MCP servers, plugins, environment, notifications. This replaces typing /model, /effort and other commands.
8. **Curator inside:** design suggestions while a project is being planned.
9. **Image Studio:** a separate space where the user asks for an image and sees a real generated example. Needs an image generator (open question).
10. **Usage bars:** 5-hour and weekly, always visible.

## Build slices

- S0: repo, Tauri shell, one real `claude` running in the app, hooks + usage bars.
- S1: project board + project storage + screenshots.
- S2: new-project flow + planning chat with clickable choices.
- S3: solar system renderer (types, zoom, orbits, age, habitability, black hole).
- S4: helpers: spawn N, worktrees, Star Chart MCP, ships and tethers, free-will planets.
- S5: rocket suggestions.
- S6: Settings tab.
- S7: Curator + Image Studio.
- S8: installer, auto-update, public README, signing, first release.

## Open questions

- Product name and repo name (pitches: Orrery, Starforge, Accrete, Stardock, Helio).
- Curator: can the public get it? If not, Curator-like picking has to be built into the app.
- Image Studio generator: whose and which (Claude can't make images).
