import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@kasou/ui-core/src/styles.css";
import "./app.css";
import { App } from "./App";
import { installGlobalGuards } from "./guards";

installGlobalGuards();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
