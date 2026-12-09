/* @refresh reload */
import { render } from "solid-js/web";
import App from "./App";
import { guardComposition } from "./ime";

guardComposition();

render(() => <App />, document.getElementById("root") as HTMLElement);
