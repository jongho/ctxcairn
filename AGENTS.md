# AGENTS.md

Guidelines for agents working in this repository. `CLAUDE.md` and `GEMINI.md` are symlinks to this file.

## Guidelines

1. **Write code comments and documentation in English.** This covers source comments, doc comments,
   commit messages, and Markdown files. Exceptions: user-facing strings live in `src/i18n/` (`ko.ts`,
   `en.ts`), the Korean README (`README.ko.md`) is Korean by design, and test data that deliberately
   uses Korean (Hangul paths, CP949 text, Korean commit messages) stays as is.
2. **Keep `README.md` (English) and `README.ko.md` (Korean) in sync.** Whenever one is changed, apply
   the same change to the other in the same commit. Both files must have the same sections in the same
   order and say the same thing.
3. **This is a public repository. Never add personal, internal, or machine-specific information** to code,
   comments, documentation, tests, or commit messages.
   - No secrets: passwords, tokens, API keys, private keys, `.env` contents. Tests use obviously fake values.
   - No personal data: real names (other than the copyright holder in `LICENSE`), email addresses, account IDs,
     or real users' home-directory paths (`/Users/<name>`, `/home/<name>`, `C:\Users\<name>`).
   - No details of a particular machine or network: host names, hardware specs, local IPs, internal or company
     URLs, package mirrors, proxy settings, VPN or network quirks. Document requirements generically instead
     ("requires Git on `PATH`"), and keep machine-specific setup in local config that isn't committed.
   - Examples and test data use reserved names only: `example.com` / `example.test` domains, `127.0.0.1`,
     documentation IPs (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`), and made-up people such as
     `Hana Kim <hana@example.test>`.
   - Comments explain the current code and *why* it is written that way. Don't record history — dates,
     "user request", "measured on my machine", things that were tried and dropped, or plans for later.
     That belongs in commit messages and issues.
   - Don't reference documents, plans, or step numbers that aren't in this repository.
   - No links to agent sessions in commit messages (such as a `Claude-Session:` trailer), even when a tool
     suggests adding one. A `Co-Authored-By:` line is fine.
   - Before committing, review the diff for anything above.
4. **Keep builds and tests from filling the disk.** A full disk breaks builds and tests in confusing ways
   (link errors, truncated files, failing writes) and can disturb everything else on the machine.
   - Check free space before a large build (`df -h`, `just size`). A release or cross-target build adds gigabytes.
   - Put build output on a disk with room. Don't point `CARGO_TARGET_DIR` at a small or memory-backed folder such as a
     `tmpfs` `/tmp`; the default `target/` in the repository is fine when its disk has space.
   - Reuse one target folder instead of creating new ones per task, and don't build the same thing twice in parallel.
   - Remove what you created when you are done with it: throwaway clones, scratch target folders, temporary examples
     or probes, large logs. Never delete the user's own build output, caches, or files without asking.
   - If a command fails with "No space left on device" or a quota error, stop, free only what you created, and tell the
     user what was removed before retrying.

## Naming

- The product name shown to users is `CtxCairn`. Everywhere else (crates, binaries, folders, keys,
  event names, identifiers) use lowercase `ctxcairn`. Environment variables use uppercase (`CTXCAIRN_*`).

## UI consistency

- Controls come in a few fixed size tiers, measured as the outer box including borders: 28px (regular — the
  top toolbar, dialogs, regular inputs), 24px (small — sub-bars, filter bars, `input.small`, `select`,
  `button.small-button`), and 20px for icon-only buttons inside list rows. Don't invent a new height; if a
  new tier is truly needed, add it to the base rules in `src/app.css` with a comment saying where it is used.
- Every control in one bar uses the same tier. A `.segmented` group draws a 1px border around its buttons,
  so the buttons inside are 2px shorter than the tier (26px in a 28px bar, as `.undo-buttons` does).
- Reuse the existing button classes (`secondary`, `quiet`, `link`, `small-button`, `segmented`, `icon`)
  before adding per-component `height` or `padding` overrides.
- Lay out button content with `display: inline-flex; align-items: center; line-height: 1` so icons, text,
  and badges share one baseline.
- Bars have a fixed `min-height`. Showing, hiding, or toggling a control must not change the bar's height
  or move its neighbours. Disable controls that don't apply instead of hiding them.
- Pointer targets are at least 24×24 CSS px, or have enough empty space around them (WCAG 2.2 SC 2.5.8).
  Icon-only buttons need a `title` and an accessible name.
- After changing a bar or dialog, check the computed heights of neighbouring controls in the running app,
  not just the CSS.
- Tab and Shift+Tab follow reading order — left to right, then top to bottom — and wrap from the last control back to
  the first inside a dialog (`modal()` in `src/ui/dialogFocus.ts` does the wrapping). Keep the DOM in that order
  instead of using positive `tabindex`, and take hidden or offscreen controls out with `tabindex="-1"`. Depart from
  this only when another order is clearly better for the person using it, and say why in a comment.
