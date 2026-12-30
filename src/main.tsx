import "./styles/layers.css";
import React from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { loadLocale, LOCALES, type Locale } from "./i18n";

const root = createRoot(document.getElementById("root")!);
const params = new URLSearchParams(location.search);

/** What the app is shown in; a preview is asked for one with `?lang=`. */
async function language(): Promise<Locale> {
  if ("__TAURI_INTERNALS__" in window)
    return invoke<Locale>("get_language").catch(() => "zh-Hans" as const);
  const asked = params.get("lang");
  return LOCALES.find((locale) => locale === asked) ?? "zh-Hans";
}

function loadQuickEntry() {
  return import("./QuickEntry");
}

function loadAppEntry() {
  return import("./AppEntry");
}

// Labels are made as modules load, so the words come before any page does.
void (async () => {
  await loadLocale(await language());
  const [{ default: Entry }, { ready }] = await Promise.all([
    params.get("panel") === "quick" ? loadQuickEntry() : loadAppEntry(),
    import("./bridge"),
  ]);
  // The first render already knows the current instance, so pages read once.
  await ready;
  root.render(
    <React.StrictMode>
      <Entry />
    </React.StrictMode>,
  );
})();
