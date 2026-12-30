import React, { Suspense, lazy } from "react";

const HomeDashboard = lazy(() =>
  import("./views/HomeDashboard").then((m) => ({ default: m.HomeDashboard }))
);
const RemoteSessionWindow = lazy(() =>
  import("./views/RemoteSessionWindow").then((m) => ({
    default: m.RemoteSessionWindow,
  }))
);

const RouteFallback: React.FC = () => (
  <div className="w-screen h-screen mv-window-shell flex items-center justify-center">
    <div className="w-7 h-7 rounded-full border-2 border-mv-strong border-t-mv-accent animate-spin mv-spin-essential" />
  </div>
);

export const App: React.FC = () => {
  const params = new URLSearchParams(window.location.search);
  const view = params.get("view");
  const sessionId = params.get("sessionId");
  const mode = params.get("mode");

  return (
    <Suspense fallback={<RouteFallback />}>
      {view === "session" && sessionId ? (
        <RemoteSessionWindow sessionId={sessionId} initialMode={mode} />
      ) : (
        <HomeDashboard />
      )}
    </Suspense>
  );
};
