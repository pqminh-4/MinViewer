import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  FolderOpen,
  Minus,
  Moon,
  Play,
  RotateCw,
  Shield,
  Sun,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import {
  applyThemeDom,
  BrandMark,
  SegmentedControl,
  ToggleSwitch,
} from "../components/ui/Primitives";
import { type BootEnvironmentInfo, installerBridge } from "./bridge";
import { INSTALLER_TEXT, type InstallerLang } from "./i18n";

interface Props {
  boot: BootEnvironmentInfo;
}

export const UninstallApp: React.FC<Props> = ({ boot }) => {
  const [lang, setLang] = useState<InstallerLang>(
    boot.existingSettings?.language ?? boot.osLang ?? "vi"
  );
  const [theme, setTheme] = useState<"dark" | "light">(
    boot.existingSettings?.theme ?? "dark"
  );
  const [keepUserData, setKeepUserData] = useState<boolean>(true);
  const [working, setWorking] = useState<"repair" | "uninstall" | null>(null);
  const [progressPct, setProgressPct] = useState<number>(0);
  const [progressText, setProgressText] = useState<string>("");
  const [doneAction, setDoneAction] = useState<"repair" | "uninstall" | null>(
    null
  );
  const [repairedExe, setRepairedExe] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const t = INSTALLER_TEXT[lang];
  const u = t.uninstall;
  const isLight = theme === "light";

  useEffect(() => {
    applyThemeDom(isLight);
  }, [isLight]);

  useEffect(() => {
    return installerBridge.subscribe((ev) => {
      if (ev.event === "progress") {
        setProgressPct(ev.percent);
        setProgressText(lang === "vi" ? ev.messageVi : ev.messageEn);
      } else if (ev.event === "maintenanceCompleted") {
        setWorking(null);
        setProgressPct(100);
        setDoneAction(ev.action);
        setRepairedExe(ev.exePath ?? null);
      } else if (ev.event === "error") {
        setWorking(null);
        setErrorMsg(ev.message);
      }
    });
  }, [lang]);

  const reqMb = Math.max(
    1,
    Math.round(boot.estimatedRequiredBytes / (1024 * 1024))
  );

  return (
    <div className="w-screen h-screen rounded-xl border border-mv-strong bg-mv-canvas text-mv-fg flex flex-col overflow-hidden transition-colors duration-150">
      {/* Draggable Frameless Header */}
      <header
        onMouseDown={(e) => {
          if ((e.target as HTMLElement).closest("button")) return;
          installerBridge.dragWindow();
        }}
        className="h-11 pl-4 pr-0 flex items-center justify-between bg-mv-panel border-b border-mv-subtle shrink-0 cursor-default"
      >
        <div className="flex items-center gap-2.5 pointer-events-none">
          <BrandMark variant="maintenance" size="sm" />
          <div className="flex items-center gap-2">
            <span className="font-bold tracking-tight text-[13px] text-mv-fg">
              MinViewer
            </span>
            <span className="font-mono text-[10.5px] font-medium px-2 py-0.5 rounded-md bg-mv-elevated border border-mv-subtle text-mv-secondary">
              {t.maintenanceBadge} • v{boot.version}
            </span>
          </div>
        </div>

        <div className="flex items-center h-full gap-1.5">
          <SegmentedControl
            size="xs"
            value={lang}
            onChange={setLang}
            options={[
              { value: "vi", label: "VI" },
              { value: "en", label: "EN" },
            ]}
          />

          <button
            type="button"
            onClick={() => setTheme(isLight ? "dark" : "light")}
            title={isLight ? "Precision Dark" : "Crisp Light"}
            className="w-7 h-7 rounded-md flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          >
            {isLight ? (
              <Moon className="w-3.5 h-3.5" />
            ) : (
              <Sun className="w-3.5 h-3.5" />
            )}
          </button>

          <div className="h-4 w-px bg-mv-subtle ml-0.5" />

          <button
            type="button"
            onClick={() => installerBridge.minimizeWindow()}
            className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors"
            title="Minimize"
          >
            <Minus className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            disabled={working !== null}
            onClick={() => installerBridge.closeWindow()}
            className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white disabled:opacity-35 transition-colors"
            title="Close"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      </header>

      <main className="flex-1 px-5 py-4 flex flex-col justify-between overflow-y-auto">
        {!working && !doneAction && (
          <>
            <div className="space-y-3.5">
              {/* Top Heading + Service Status Pill */}
              <div className="flex items-start justify-between gap-4">
                <div>
                  <h1 className="text-[17px] font-bold tracking-tight text-mv-fg">
                    {u.heading}
                  </h1>
                  <p className="text-xs text-mv-secondary mt-0.5">{u.sub}</p>
                </div>
                <span
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-semibold border shrink-0 ${
                    boot.serviceState === "Running"
                      ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                      : "bg-mv-elevated border-mv-subtle text-mv-secondary"
                  }`}
                >
                  <span
                    className={`w-1.5 h-1.5 rounded-full ${
                      boot.serviceState === "Running"
                        ? "bg-emerald-400"
                        : "bg-slate-400"
                    }`}
                  />
                  {boot.serviceState === "Running"
                    ? u.serviceRunning
                    : u.serviceNotRunning}
                </span>
              </div>

              {/* Installation Metadata Strip */}
              <div className="px-3.5 py-2 rounded-lg bg-mv-recessed border border-mv-subtle text-xs flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  <FolderOpen className="w-3.5 h-3.5 text-mv-muted shrink-0" />
                  <span className="text-mv-secondary shrink-0">
                    {u.installedAt}:
                  </span>
                  <span className="font-mono text-[11px] font-semibold text-mv-fg truncate px-2 py-0.5 rounded bg-mv-panel border border-mv-subtle">
                    {boot.existingInstallDir || boot.machineInstallDir}
                  </span>
                </div>
                <div className="font-mono text-[11px] text-mv-muted shrink-0">
                  ~{reqMb} MB • {u.versionLabel}: v{boot.version} (x64)
                </div>
              </div>

              {errorMsg && (
                <div className="p-3 rounded-lg border border-mv-danger-border bg-mv-danger-soft text-xs text-mv-danger-fg">
                  {errorMsg}
                </div>
              )}

              {/* Symmetrical 2-Column Action Deck */}
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                {/* Left Card: Repair & Restore */}
                <div className="rounded-xl border border-mv-subtle bg-mv-panel p-4 flex flex-col justify-between space-y-4">
                  <div className="space-y-2.5">
                    <div className="flex items-center gap-2.5">
                      <div className="w-9 h-9 rounded-lg bg-mv-accent-soft border border-mv-accent-border text-mv-accent-fg flex items-center justify-center shrink-0">
                        <Wrench className="w-4 h-4" />
                      </div>
                      <div>
                        <h3 className="text-xs font-bold text-mv-fg">
                          {u.repairCardTitle}
                        </h3>
                        <div className="text-[11px] font-medium text-mv-accent-fg">
                          {u.repairCardSub}
                        </div>
                      </div>
                    </div>

                    <p className="text-xs text-mv-secondary leading-relaxed">
                      {u.repairCardDesc}
                    </p>

                    <div className="space-y-1 pt-0.5 text-[11px] text-mv-secondary">
                      {u.repairChecks.map((chk) => (
                        <div key={chk} className="flex items-center gap-1.5">
                          <Check className="w-3.5 h-3.5 text-mv-emerald-fg shrink-0" />
                          <span>{chk}</span>
                        </div>
                      ))}
                    </div>
                  </div>

                  <button
                    type="button"
                    onClick={() => {
                      setErrorMsg(null);
                      setWorking("repair");
                      setProgressPct(20);
                      setProgressText(u.workingRepair);
                      installerBridge.startRepair(
                        boot.serviceState !== "NotInstalled",
                        true
                      );
                    }}
                    className="w-full py-2.5 rounded-lg bg-mv-accent hover:bg-mv-accent-hover text-white text-xs font-bold flex items-center justify-center gap-1.5 transition-colors cursor-pointer"
                  >
                    <RotateCw className="w-3.5 h-3.5" />
                    <span>{u.repairBtn}</span>
                  </button>
                </div>

                {/* Right Card: Clean Uninstall */}
                <div className="rounded-xl border border-mv-danger-border bg-mv-panel p-4 flex flex-col justify-between space-y-3">
                  <div className="space-y-2.5">
                    <div className="flex items-center gap-2.5">
                      <div className="w-9 h-9 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-mv-danger-fg flex items-center justify-center shrink-0">
                        <Trash2 className="w-4 h-4" />
                      </div>
                      <div>
                        <h3 className="text-xs font-bold text-mv-fg">
                          {u.uninstallCardTitle}
                        </h3>
                        <div className="text-[11px] font-medium text-mv-danger-fg">
                          {u.uninstallCardSub}
                        </div>
                      </div>
                    </div>

                    <p className="text-xs text-mv-secondary leading-relaxed">
                      {u.uninstallCardDesc}
                    </p>

                    {/* Recessed Safeguard Toggle Box */}
                    <div
                      onClick={() => setKeepUserData(!keepUserData)}
                      className="p-2.5 rounded-lg bg-mv-recessed border border-mv-subtle flex items-center justify-between gap-2.5 cursor-pointer hover:border-mv-strong transition-colors"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <Shield className="w-4 h-4 text-mv-accent-fg shrink-0" />
                        <div className="min-w-0">
                          <div className="text-[11.5px] font-semibold text-mv-fg truncate">
                            {u.keepDataTitle}
                          </div>
                          <div className="text-[10px] font-mono text-mv-muted truncate">
                            {u.keepDataDesc}
                          </div>
                        </div>
                      </div>
                      <ToggleSwitch
                        size="sm"
                        checked={keepUserData}
                        onChange={setKeepUserData}
                      />
                    </div>

                    {!keepUserData && (
                      <div className="p-2 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-[10.5px] text-mv-amber-fg flex items-start gap-1.5">
                        <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                        <span>{u.wipeDataWarn}</span>
                      </div>
                    )}
                  </div>

                  <button
                    type="button"
                    onClick={() => {
                      setErrorMsg(null);
                      setWorking("uninstall");
                      setProgressPct(18);
                      setProgressText(u.workingUninstall);
                      installerBridge.startUninstall(!keepUserData);
                    }}
                    className="w-full py-2.5 rounded-lg bg-mv-danger hover:bg-mv-danger-hover text-white text-xs font-bold flex items-center justify-center gap-1.5 transition-colors cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                    <span>{u.uninstallBtn}</span>
                  </button>
                </div>
              </div>
            </div>

            {/* Bottom System Context Bar */}
            <div className="pt-2.5 border-t border-mv-subtle flex items-center justify-between text-[10.5px] text-mv-muted">
              <span className="flex items-center gap-1.5">
                <span className="w-1.5 h-1.5 rounded-full bg-emerald-400" />
                {boot.isElevated ? u.elevatedReady : u.standardReady}
              </span>
              <span className="font-mono">MinViewer P2P Engine</span>
            </div>
          </>
        )}

        {working && (
          <div className="my-auto max-w-md mx-auto w-full rounded-xl border border-mv-subtle bg-mv-panel p-6 space-y-4 text-center">
            <h2 className="text-sm font-bold text-mv-fg">
              {working === "repair" ? u.workingRepair : u.workingUninstall}
            </h2>
            <p className="text-xs text-mv-secondary">{progressText}</p>
            <div className="h-2 rounded-full bg-mv-recessed border border-mv-subtle overflow-hidden">
              <div
                className={`h-full transition-all duration-300 ${
                  working === "uninstall" ? "bg-mv-danger" : "bg-mv-accent"
                }`}
                style={{ width: `${progressPct}%` }}
              />
            </div>
          </div>
        )}

        {doneAction && (
          <div className="my-auto max-w-md mx-auto w-full rounded-xl border border-mv-subtle bg-mv-panel p-6 space-y-4 text-center">
            <div className="w-11 h-11 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border mx-auto flex items-center justify-center text-mv-emerald-fg">
              <CheckCircle2 className="w-6 h-6" />
            </div>
            <div className="space-y-1">
              <h2 className="text-[15px] font-bold text-mv-fg">
                {doneAction === "repair"
                  ? u.doneRepairTitle
                  : u.doneUninstallTitle}
              </h2>
              <p className="text-xs text-mv-secondary">
                {doneAction === "repair" ? u.doneRepairSub : u.doneUninstallSub}
              </p>
            </div>

            <div className="flex items-center justify-center gap-2.5 pt-1">
              {doneAction === "repair" && repairedExe && (
                <button
                  type="button"
                  onClick={() =>
                    installerBridge.launchInstalledApp(repairedExe, false, null)
                  }
                  className="px-4 py-2 rounded-lg bg-mv-accent hover:bg-mv-accent-hover text-white text-xs font-bold flex items-center gap-1.5 cursor-pointer"
                >
                  <span>{t.finishAndLaunchBtn}</span>
                  <Play className="w-3 h-3 fill-current" />
                </button>
              )}
              <button
                type="button"
                onClick={() => installerBridge.closeWindow()}
                className="px-4 py-2 rounded-lg border border-mv-strong bg-mv-elevated hover:bg-mv-hover text-mv-fg text-xs font-semibold cursor-pointer"
              >
                {t.closeBtn}
              </button>
            </div>
          </div>
        )}
      </main>
    </div>
  );
};
