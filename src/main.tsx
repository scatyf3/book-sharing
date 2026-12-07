import "./polyfills";
import React from "react";
import ReactDOM from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import App from "./App";
import "./styles.css";

const root = document.getElementById("root") as HTMLElement;
ReactDOM.createRoot(root).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);

// Tell the backend we are up (see report_startup); failures are reported by
// the handler in index.html.
window.setTimeout(() => {
  if (root.childElementCount) invoke("report_startup", { ok: true, detail: navigator.userAgent }).catch(() => {});
}, 1000);
