import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "@fontsource/source-sans-3/400.css";
import "@fontsource/source-sans-3/600.css";
import "./tokens.css";
import "./app.css";

const away = () => {
  if (document.hidden || !document.hasFocus()) document.documentElement.dataset.away = "";
  else delete document.documentElement.dataset.away;
};
window.addEventListener("focus", away);
window.addEventListener("blur", away);
document.addEventListener("visibilitychange", away);
away();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
