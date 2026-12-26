import React from "react";
import ReactDOM from "react-dom/client";
import { MotionConfig } from "motion/react";
import "../styles.css";
import { getBootInfo } from "./bridge";
import { SetupApp } from "./SetupApp";
import { UninstallApp } from "./UninstallApp";

const boot = getBootInfo();

ReactDOM.createRoot(document.getElementById("installer-root")!).render(
  <React.StrictMode>
    <MotionConfig reducedMotion="user">
      {boot.appMode === "uninstall" ? (
        <UninstallApp boot={boot} />
      ) : (
        <SetupApp boot={boot} />
      )}
    </MotionConfig>
  </React.StrictMode>
);
