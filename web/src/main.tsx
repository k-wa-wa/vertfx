import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { installPwaGuards } from "./pwaGuards";
import "./style.css";
import "./gearFaces";

installPwaGuards();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
