import "@nuage/ui/styles.css";
import "@xyflow/react/dist/style.css";
import "./style.css";
import "./gearFaces";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { installPwaGuards } from "./pwaGuards";

installPwaGuards();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
