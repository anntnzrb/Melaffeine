# Repository Guidelines

## Project Overview

Melaffeine is a tiny native macOS menu-bar utility that prevents sleep using native IOKit power assertions. It is implemented in 100% Rust (Rust 2024 edition) using modern `objc2` bindings for AppKit and IOKit. It contains no Objective-C, Swift, SwiftUI, or Xcode project files.

User-facing behavior:
- icon-only menu-bar app, no Dock icon (`LSUIElement = true` / `NSApplicationActivationPolicyAccessory`)
- left-click opens controls
- right-click shows Quit with no shortcut hint
- Start/Stop sleep prevention
- duration presets (30m, 1h, 2h default, 4h, ∞ for no time limit, Custom minutes/hours/days)
- three mutually exclusive awake modes as segments: "Screen off" (default), "Screen on", or "Lid closed" (finite timers only)
- idle popover shows setup controls; active popover shows a status card (time left, end time, mode) and Stop
- popover laid out with `NSStackView`/Auto Layout; height is the content stack's fitting height
- no persisted active state after quit/reboot
## Architecture & Data Flow
Melaffeine is structured as a four-crate Cargo workspace:
- `crates/melaffeine-core`: Sans-I/O domain logic with `#![forbid(unsafe_code)]`. Contains duration parsing (`DurationUnit`, `parse_duration`), compact minute formatting (`format_compact_duration`), the IPC protocol and framing (`IpcCommand`, `IpcResponse`, `exchange`), runtime path layout, `PowerController` session ownership, and the `UiProjection` presentation model. It never touches `std::fs`, `std::net`, `std::process`, or `std::env`.
- `crates/melaffeine-ffi`: The only crate with unsafe code, confined to `.gate/escape-hatch-paths`. Contains the `NSApplicationDelegate` lifecycle, AppKit view construction, Apple framework adapters (`IOKitProvider`), lid-closed mode, the runtime directory and instance lock, the Unix socket IPC server, and `launch::run`.
- `crates/melaffeine`: Thin `Melaffeine` menu-bar binary that installs diagnostics and calls `melaffeine_ffi::launch::run`.
- `crates/melaffeine-cli`: Command-line controller (`melaffeine` binary, logic in its library) powered by `clap`. Connects to the running AppKit app via Unix domain socket.

High-level flow:

```text
main.rs
  -> NSApplication + AppDelegate (objc2 define_class!)
  -> AppDelegate owns NSStatusItem, NSPopover, controls, PowerController<IOKitProvider>
  -> PowerController acquires/releases IOPMAssertion via IOKitProvider (objc2-io-kit)
  -> UiProjection derives UI state deterministically from PowerController + control inputs
  -> AppDelegate updates status icon, button labels, countdown text, and input enabled states
```

Key patterns:
- `AppDelegate` is the UI and lifecycle coordinator, strictly constrained to the main thread with `MainThreadMarker` / `MainThreadOnly`.
- `PowerController` is generic over `AssertionProvider` (RAII handle drop semantics) and manages active session timestamps and display mode.
- `UiProjection` computes UI presentation state purely and deterministically from model state.
- Unsafe code is strictly forbidden outside `melaffeine-ffi`, where it is isolated to narrow, documented Apple framework adapters.
- No `Arc<Mutex<_>>`, no async runtime, no thread pools. Main run loop timers (`NSTimer`) handle finite expiry and countdown ticks. The IPC server uses a single background accept thread that dispatches each command synchronously onto the main queue (dispatch2) — no thread pool, no polling timer.
- No persisted runtime state. Active sessions die with the process.
- Lid-closed mode (`lid.rs`): finite-timer-only option backed by a one-time macOS administrator prompt that installs `/etc/sudoers.d/melaffeine` for passwordless `pmset -a disablesleep {1|0}`, a `LidSession` RAII guard + crash watchdog child process that resets sleep instantly on process termination via pipe EOF (`read _`), and a 30-second thermal guard that turns lid-closed mode off and resets UI mode to SystemOnly if `NSProcessInfo.thermalState` reaches Serious or Critical.

## Key Directories

```text
crates/melaffeine-core/  Sans-I/O domain logic, protocol, session and presentation models, and tests
crates/melaffeine-ffi/   Native macOS AppKit, IOKit, lid, runtime directory, IPC server, and integration tests
crates/melaffeine/       Thin Melaffeine.app binary entry point
crates/melaffeine-cli/   CLI controller (melaffeine) powered by clap
Resources/               Checked-in Info.plist and app bundle metadata
nix/parts/               Modular flake parts (packages, checks, dev shell, toolchain, formatting)
```

## Development Commands

Do not invoke `cargo`, `rustc`, or `nix` directly; always use `just` recipes within the dev environment (`nix develop`).

From repo root:

```sh
just                         # show interactive menu of available recipes
just build                   # build release app bundle and ad-hoc sign
just check                   # run clippy, tests, and formatting checks
just test                    # run workspace tests via cargo-nextest
just coverage                # run workspace code coverage via cargo-llvm-cov
just format                  # format project sources via nix fmt
just run                     # build debug app bundle and launch Melaffeine.app
just cli [ARGS]             # run CLI controller (e.g. just cli start 2h, just cli status)
just clean                   # remove target, result, and generated bundle artifacts
```

## Code Conventions & Common Patterns

- Rust 2024 edition, workspace resolver 2.
- Strict lints: workspace-level `rust.lints` and `clippy.lints` with warnings denied in CI/checks; test exemptions configured in `clippy.toml`.
  - Modern `objc2` ecosystem (`objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-io-kit`, `objc2-core-foundation`).
  - Do not introduce obsolete crates (`cocoa`, `objc`, `objc-foundation`, `objc-id`, `io-kit-sys`).
  - Use `MainThreadMarker` / `MainThreadOnly` for all AppKit UI interactions.
  - Retain cycles prevented via `Weak` delegate references in event monitor / timer block callbacks.
- State sync:
  - Do not read UI as source of truth except user inputs at Start time.
  - `PowerController.is_active()` determines Start/Stop title and status icon state (`cup.and.saucer` vs `cup.and.saucer.fill`).
  - Timer expiry stops `PowerController` and triggers UI projection update.
  - Finite countdown text is derived from `PowerController.ends_at()` and Foundation localized time; UI timer only runs while popover is open for an active finite session.
  - Duration input must parse strictly through `app_core::parse_duration` (checked positive integer, max 365 days / 525,600 minutes).
- Error handling:
  - Error `Display` text is user-facing copy (popover label, IPC replies, CLI stderr) and stays sentence-cased with punctuation; this deliberately overrides the Rust skill's lowercase-`Display` rule. Characterization tests pin the exact wording.
  - `PowerController` returns `Result<(), PowerError>`.
  - UI displays errors inline through the red error label.
- Resource cleanup:
  - `IOKitAssertion` releases `IOPMAssertionID` on `Drop`.
  - Popover close removes global event monitors and invalidates countdown timer.
  - App termination cleans up assertions and invalidates timers.

## Important Files

```text
Cargo.toml                               Workspace manifest & lint configuration
clippy.toml                              Clippy configuration
crates/melaffeine-core/src/lib.rs        Core domain entry point
crates/melaffeine-core/src/duration.rs   Duration parsing and compact formatting
crates/melaffeine-core/src/ipc.rs        IPC protocol types, framing, exchange, and runtime path layout
crates/melaffeine-core/src/power.rs      PowerController & assertion session model
crates/melaffeine-core/src/presentation.rs  Awake modes and UiProjection
crates/melaffeine/src/main.rs            App entry point
crates/melaffeine-ffi/src/launch.rs      Single-instance bootstrap & NSApplication run loop
crates/melaffeine-ffi/src/app_delegate.rs  NSApplicationDelegate & AppKit lifecycle
crates/melaffeine-ffi/src/ui.rs          Popover UI layout
crates/melaffeine-ffi/src/runtime_dir.rs Runtime directory, instance lock, and socket path on disk
crates/melaffeine-ffi/src/ipc_server.rs  Unix domain socket IPC listener and dispatcher
crates/melaffeine-ffi/src/conflicts.rs   Conflicting assertion detection
crates/melaffeine-ffi/src/iokit.rs       IOKit assertion provider adapter
crates/melaffeine-ffi/src/lid.rs         Lid-closed mode, sudoers setup, and watchdog
crates/melaffeine-cli/src/lib.rs         CLI controller logic
Resources/Info.plist                     Bundle Info.plist definition
justfile                                 Primary command runner (POSIX /bin/sh)
flake.nix                                Pinned Nix flake using flake-parts, crane, fenix (stable toolchain)
nix/parts/                               Modular Nix flake definitions
```

## Runtime/Tooling Preferences

- Target platform: macOS 14+ (`MACOSX_DEPLOYMENT_TARGET = "14.0"`).
- Packaging via Crane and the Fenix stable toolchain in the Nix flake.
- Local bundle packaging via `just build` uses `Resources/Info.plist` and ad-hoc codesigning.
- Testing via `cargo nextest`.

## Testing & QA

Run automated workspace tests and checks:

```sh
just check
just test
```

Fuzzing covers the untrusted-input parsers through the standalone cargo-fuzz crate in `fuzz/`; it is intentionally not a workspace member. Install rustup nightly and cargo-fuzz outside the Nix shell, then run `just fuzz ipc_command 300`, `just fuzz ipc_response 300`, or `just fuzz duration_spec 300`. Corpora, artifacts, coverage, and fuzz build output stay ignored under `fuzz/`; minimize any crash and add a deterministic regression test before fixing the parser.

Formal verification (both also run in CI):

```sh
just kani    # bounded proofs: Kani 0.68.0 via `cargo install --locked kani-verifier --version 0.68.0 && cargo kani setup`
just verus   # unbounded proofs: Verus release 0.2026.12.13.c2ee748, `vstd` pinned to the matching version
```

- Kani harnesses live in `#[cfg(kani)] mod verification` beside the code; Verus specs use `#[verus_spec]` on small pure helpers in `melaffeine-core` (`ceil_minutes`, `split_minutes`, `bounded_total_seconds`).
- Bump the Verus release and the `vstd` pin together. Kani's pinned nightly is why `rust-version` is `1.100`, not `1.100.1`.

Miri does not apply: every `unsafe` block calls AppKit or IOKit, which Miri cannot execute, and there is no pure-Rust unsafe code. Keep it that way; add a Miri job if pure-Rust unsafe ever appears.

Releases: a push to `main` cuts a release only when a shipped input changes (`crates/**` except `tests/`, the root `Cargo.toml`/`Cargo.lock`, `Resources/`, the Nix build, or `rust-toolchain.toml`). Test-only, docs, fuzz, and CI changes skip it; run the Release workflow manually to force one. Path filters cannot see inline `#[cfg(test)]`/`#[cfg(kani)]` modules inside `src/`, so a PR that changes only those must include `[skip release]` in its title (merge commits use the PR title, and the workflow skips that marker).

Merging: a ruleset on `main` requires a pull request and the `gates`, `governance`, `mutants`, `kani`, `verus`, and Nix checks. Changes to the CODEOWNERS-listed gate files always fail `governance`; only the repository admin may merge those, through the ruleset bypass.

Manual smoke checks after changes:

```sh
just build
just run
pgrep -x Melaffeine
pkill -x Melaffeine
```

Functional QA checklist:
- no Dock icon appears
- outline cup (`cup.and.saucer`) when off, filled cup (`cup.and.saucer.fill`) when on
- left-click opens the popover anchored under the icon
- popover fits its content: no empty space below Start/Stop in idle or active state; messages grow it and wrap
- click away closes popover
- right-click shows Quit with no shortcut hint
- Start creates assertion and button becomes Stop
- Stop releases assertion and button becomes Start
- finite duration auto-stops and UI/icon sync back to off
- finite active session shows a status card ("<compact> left", "Ends at <time>", mode) instead of the setup controls
- Return triggers Start (default button, accent tinted)
- Custom preset reveals the duration field and unit popup; other presets hide it
- finite duration accepts minutes/hours/days, rejects zero, negative, non-numeric, decimal, and excessive values (>365 days)
- `pmset -g assertions` confirms `PreventUserIdleSystemSleep` / `PreventUserIdleDisplaySleep`
- the three awake-mode segments ("Screen off", "Screen on", "Lid closed") are exclusive
- the "Lid closed" segment is disabled with a hint when the ∞ preset is selected (and selecting ∞ resets mode to "Screen off")
- first use of lid-closed mode from the popover Start button shows the macOS administrator password prompt once
- CLI never triggers the password prompt (non-interactive lid start returns an error directing user to open popover)
- a second launch exits immediately and leaves the first instance untouched (acquires exclusive advisory file lock before modifying system state or creating UI)
- `pmset -g | grep SleepDisabled` shows `1` while active and `0` after Stop, expiry, and Quit
- after `kill -9` of the app, `SleepDisabled` returns to `0` instantly via watchdog pipe EOF (`read _`)
