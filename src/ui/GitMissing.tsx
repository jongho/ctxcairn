// Shown when git can't be found. Says how to install it on the user's OS.

import { For, type JSX, Show } from "solid-js";
import type { GitInfo } from "../api";
import { type MessageKey, t } from "../i18n";
import { copyText } from "./ContextMenu";
import { holdFocus } from "./dialogFocus";

/** One way to install git: a sentence, plus a command to type or a page to visit. */
interface Step {
  text: MessageKey;
  command?: string;
  link?: string;
}

const DOWNLOAD = "https://git-scm.com/downloads";

const STEPS: Record<string, Step[]> = {
  macos: [
    { text: "git.install.macClt", command: "xcode-select --install" },
    { text: "git.install.macBrew", command: "brew install git" },
  ],
  windows: [
    { text: "git.install.winWinget", command: "winget install --id Git.Git -e --source winget" },
    { text: "git.install.winDownload", link: "https://git-scm.com/download/win" },
  ],
  linux: [
    { text: "git.install.linuxDebian", command: "sudo apt install git" },
    { text: "git.install.linuxFedora", command: "sudo dnf install git" },
    { text: "git.install.linuxArch", command: "sudo pacman -S git" },
    { text: "git.install.linuxSuse", command: "sudo zypper install git" },
  ],
};

export function installSteps(os: string): Step[] {
  return STEPS[os] ?? [{ text: "git.install.other", link: DOWNLOAD }];
}

export default function GitMissing(props: { info: GitInfo; onRecheck: () => void; onSettings: () => void; onClose: () => void }): JSX.Element {
  return (
    <div class="overlay" onClick={props.onClose}>
      <div ref={holdFocus} class="dialog git-missing" role="alertdialog" aria-label={t("git.missingTitle")} onClick={(e) => e.stopPropagation()}>
        <h2>{t("git.missingTitle")}</h2>
        <p>{t("git.missingBody")}</p>
        <Show when={props.info.customError}>
          <p class="notice warn">{t("settings.gitCustomBroken", { error: props.info.customError })}</p>
        </Show>
        <InstallSteps os={props.info.os} />
        <div class="row end">
          <button class="secondary" onClick={props.onClose}>
            {t("settings.close")}
          </button>
          <button class="secondary" onClick={props.onSettings}>
            {t("git.openSettings")}
          </button>
          <button onClick={props.onRecheck}>{t("settings.gitRecheck")}</button>
        </div>
      </div>
    </div>
  );
}

/** The install instructions for `os`, each command with a copy button. Also used in settings. */
export function InstallSteps(props: { os: string }): JSX.Element {
  return (
    <ol class="git-install">
      <For each={installSteps(props.os)}>
        {(step) => (
          <li>
            <span>{t(step.text)}</span>
            <Show when={step.command ?? step.link}>
              {(text) => (
                <span class="git-install-cmd">
                  <code>{text()}</code>
                  <button type="button" class="quiet" title={t("git.copy")} onClick={() => copyText(text())}>
                    {t("git.copy")}
                  </button>
                </span>
              )}
            </Show>
          </li>
        )}
      </For>
      <Show when={props.os in STEPS}>
        <li>
          <span>{t("git.install.other")}</span>
          <span class="git-install-cmd">
            <code>{DOWNLOAD}</code>
            <button type="button" class="quiet" title={t("git.copy")} onClick={() => copyText(DOWNLOAD)}>
              {t("git.copy")}
            </button>
          </span>
        </li>
      </Show>
    </ol>
  );
}
