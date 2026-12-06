import "./styles/layers.css";
import React from "react";
import { createRoot } from "react-dom/client";
import { ready } from "./bridge";

const root = createRoot(document.getElementById("root")!);
const isQuickPanel =
  new URLSearchParams(location.search).get("panel") === "quick";

function loadQuickEntry() {
  return import("./QuickEntry");
}

function loadAppEntry() {
  return import("./AppEntry");
}

// The first render already knows the current instance, so pages read once.
const entryPromise = isQuickPanel ? loadQuickEntry() : loadAppEntry();
void Promise.all([entryPromise, ready]).then(([{ default: Entry }]) => {
  root.render(
    <React.StrictMode>
      <Entry />
    </React.StrictMode>,
  );
});
