# ctxcairn commands. Run `just` alone to list them.

default:
    @just --list

# Install dependencies (once)
setup:
    pnpm install

# Launch the app in dev mode. Give a repository path to open it directly: just dev ~/src/linux
dev repo="":
    CTXCAIRN_REPO="{{repo}}" cargo tauri dev

# For building the UI in a browser: run `just bridge` and `just ui` in two terminals
bridge:
    cargo run -p ctxcairn-devserver

# UI dev server — http://localhost:1420 (core calls go to the bridge)
ui:
    pnpm dev

# All tests — unit, fixture repository, git comparison. TypeScript types are regenerated too
test:
    cargo test --workspace

# Regenerate only the TypeScript types (src/bindings) from Rust types
types:
    cargo test -p ctxcairn-session --lib

# Type check + lint
check:
    pnpm exec tsc --noEmit
    cargo clippy --workspace --all-targets

# Core benchmark: prints the time (ms) to open a repository, per stage
bench repo runs="5":
    cargo run --release -p ctxcairn-graph --example graph_bench -- "{{repo}}" {{runs}}

# Build only the release executable (no bundle) — target/release/ctxcairn-app
build:
    cargo tauri build --no-bundle

# Open a repository with the release app and print per-command timings to the terminal (close the window yourself)
run repo: build
    CTXCAIRN_REPO="{{repo}}" CTXCAIRN_TRACE=1 ./target/release/ctxcairn-app

# Remove build output — target/ (Rust) and dist/ (UI). The next build starts from scratch and takes a few minutes
clean:
    cargo clean
    rm -rf dist

# Also remove downloaded packages (node_modules). Run `just setup` before using again
clean-all: clean
    rm -rf node_modules

# Show how much disk the build output uses
size:
    du -sh target node_modules dist 2>/dev/null || true

# Build the installers for this OS with both apps (CtxCairn and CtxCairn Preview)
bundle:
    packaging/build.sh

# Build the Mac app (CtxCairn.app) — target/release/bundle/macos/CtxCairn.app
app:
    cargo tauri build --bundles app

# Build the Mac app and put it in ~/Applications. Open it as "CtxCairn" from Launchpad or Spotlight
# Move rather than copy — if a copy stays in the build folder, Spotlight finds it too and the app shows up twice.
install: app
    mkdir -p "$HOME/Applications"
    rm -rf "$HOME/Applications/CtxCairn.app"
    mv target/release/bundle/macos/CtxCairn.app "$HOME/Applications/"
    @echo "Installed: $HOME/Applications/CtxCairn.app"

# Launch the preview app in dev mode, opening the given file: just preview ~/Pictures/a.png
preview file="":
    cd src-preview && cargo tauri dev -- -- "{{file}}"
