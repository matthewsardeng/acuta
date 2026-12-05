import { render } from "solid-js/web";
import "./styles/tokens.css";
import { App } from "./App";
import { syncWindowVibrancy } from "./styles/vibrancy";

void syncWindowVibrancy();

const root = document.getElementById("root");
if (root) {
  render(() => <App />, root);
}
