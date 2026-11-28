import React from "react";
import { HomeDashboard } from "./views/HomeDashboard";
import { RemoteSessionWindow } from "./views/RemoteSessionWindow";

export const App: React.FC = () => {
  const params = new URLSearchParams(window.location.search);
  const view = params.get("view");
  const sessionId = params.get("sessionId");
  const mode = params.get("mode");

  if (view === "session" && sessionId) {
    return <RemoteSessionWindow sessionId={sessionId} initialMode={mode} />;
  }

  return <HomeDashboard />;
};
