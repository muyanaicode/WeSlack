import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles/app.css";
import "./styles/primitives.css";

const rootEl = document.getElementById("root");
if (!rootEl) {
  throw new Error("Missing #root mount container");
}

createRoot(rootEl).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
