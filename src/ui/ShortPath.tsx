import { Show } from "solid-js";
import { splitDisplayPath } from "./repoStore";

/// Renders a path whose middle shrinks with an ellipsis on narrow rows while keeping its prefix and trailing segments.
export default function ShortPath(props: { path: string; class?: string }) {
  const parts = () => splitDisplayPath(props.path);
  return (
    <span class={`repo-path mono${props.class ? ` ${props.class}` : ""}`} title={parts().full}>
      <Show when={parts().head}>
        <span class="repo-path-head">{parts().head}</span>
      </Show>
      <span class="repo-path-tail">{parts().tail}</span>
    </span>
  );
}
