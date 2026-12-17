// Code blocks in a rendered Markdown view: a copy button at each one's top right. Shared by edit mode and remote
// browsing, so code blocks look and copy the same in both.

import { t } from "../i18n";
import { copyText } from "./ContextMenu";
import { iconElement } from "./Icon";

/// Wraps a code block so a copy button can sit at its top right. The button stays put when the block scrolls sideways,
/// because it belongs to the wrapper, not to the scrolling `pre`. It holds only an icon, so find-in-page never matches it.
export function addCopyButton(pre: HTMLPreElement) {
  const wrap = document.createElement("div");
  wrap.className = "md-code-box";
  const button = document.createElement("button");
  button.type = "button";
  button.className = "md-code-copy";
  button.title = t("edit.copyCode");
  button.setAttribute("aria-label", t("edit.copyCode"));
  button.append(iconElement("copy"));
  pre.replaceWith(wrap);
  wrap.append(pre, button);
}

/// Copies the code of the block whose copy button was pressed — the plain text, without highlight tags.
/// For 1.5 s the icon turns into a check and the tooltip says it was copied.
export function copyCode(button: HTMLButtonElement) {
  const code = button.parentElement?.querySelector("pre.md-code code");
  if (!code) return;
  copyText(code.textContent ?? "");
  const done = t("edit.copiedCode");
  button.replaceChildren(iconElement("check"));
  button.classList.add("done");
  button.title = done;
  button.setAttribute("aria-label", done);
  window.setTimeout(() => {
    if (!button.isConnected) return;
    button.replaceChildren(iconElement("copy"));
    button.classList.remove("done");
    button.title = t("edit.copyCode");
    button.setAttribute("aria-label", t("edit.copyCode"));
  }, 1500);
}
