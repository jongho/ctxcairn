# Design documents

One document per new feature, written before the feature is built and kept up to date as it lands.

Each document covers:

- **Goal and scope:** what the feature does, and what it deliberately leaves out.
- **Current code:** the parts of the codebase it touches, and what has to change there.
- **Core API:** commands, DTOs, and error codes in `ctxcairn-session`.
- **UI:** where the feature appears and how it behaves.
- **Edge cases and tests.**
- **Phases:** the order in which it is built, each phase shippable on its own.

| Feature | Document | Status |
|---|---|---|
| Worktrees | [worktrees.md](worktrees.md) | Done (phases 0–4) |
| WSL support on Windows | [wsl.md](wsl.md) | Accepted (see its Resolution) |
| Git runtime: bundled git and working without git | [git-runtime.md](git-runtime.md) | Accepted (see its Resolution) |
