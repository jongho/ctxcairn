// Git mode for a folder git doesn't manage: says so, in place of the graph.

import { type JSX, Show } from "solid-js";
import { t } from "../i18n";

/// `children`: shown below, such as the repositories inside the folder.
export default function NoRepo(props: { onOpenOther: () => void; onInit?: () => void; children?: JSX.Element }) {
  return (
    <div class="welcome no-repo">
      <div class="welcome-box">
        <h2>{t("norepo.title")}</h2>
        <p class="welcome-lead dim">{t("norepo.lead")}</p>
        <p>
          <Show when={props.onInit}>
            <button type="button" onClick={() => props.onInit?.()}>
              {t("norepo.init")}
            </button>{" "}
          </Show>
          <button type="button" class="quiet" onClick={() => props.onOpenOther()}>
            {t("norepo.openOther")}
          </button>
        </p>
        {props.children}
      </div>
    </div>
  );
}
