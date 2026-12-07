import { Match, Switch } from "solid-js";
import "./App.css";
import { CaptureBar } from "./components/CaptureBar";
import { EditorShell } from "./components/EditorShell";
import { RecordingPill } from "./components/RecordingPill";
import { RegionOverlay } from "./components/RegionOverlay";
import { TelemetryDebugViewer } from "./components/TelemetryDebugViewer";

type AppView = "capture" | "region" | "pill" | "debug-viewer" | "editor";

function resolveView(): AppView {
  if (typeof window === "undefined") {
    return "capture";
  }
  const view = new URLSearchParams(window.location.search).get("view");
  if (
    view === "region" ||
    view === "pill" ||
    view === "debug-viewer" ||
    view === "editor"
  ) {
    document.documentElement.dataset.view = view;
    return view;
  }
  document.documentElement.dataset.view = "capture";
  return "capture";
}

export function App() {
  const view = resolveView();

  return (
    <Switch fallback={<CaptureBar />}>
      <Match when={view === "region"}>
        <RegionOverlay />
      </Match>
      <Match when={view === "pill"}>
        <RecordingPill />
      </Match>
      <Match when={view === "debug-viewer"}>
        <TelemetryDebugViewer />
      </Match>
      <Match when={view === "editor"}>
        <EditorShell />
      </Match>
    </Switch>
  );
}
