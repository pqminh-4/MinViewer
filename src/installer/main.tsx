import React from "react";
import ReactDOM from "react-dom/client";
import "../styles.css";
import { getBootInfo } from "./bridge";
import { SetupApp } from "./SetupApp";
import { UninstallApp } from "./UninstallApp";

const boot = getBootInfo();

ReactDOM.createRoot(document.getElementById("installer-root")!).render(
  <React.StrictMode>
    {boot.appMode === "uninstall" ? (
      <UninstallApp boot={boot} />
    ) : (
      <SetupApp boot={boot} />
    )}
  </React.StrictMode>
);
