// Git mode for a folder git doesn't manage: says so, in place of the graph.

import { Show } from "solid-js";
import { t } from "../i18n";

export default function NoRepo(props: { onOpenOther: () => void; onInit?: () => void }) {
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
      </div>
    </div>
  );
}
