import React, { useEffect, useMemo, useState } from "react";
import { MotionConfig } from "motion/react";
import {
  ArrowLeft,
  ArrowRight,
  Building2,
  Check,
  CheckCircle2,
  FolderOpen,
  Info,
  Lock,
  Minus,
  Monitor,
  Moon,
  Play,
  RotateCcw,
  Shield,
  ShieldCheck,
  Sun,
  UserCheck,
  Wifi,
  X,
  Zap,
} from "lucide-react";
import {
  applyThemeDom,
  BrandMark,
  CheckOption,
  SegmentedControl,
  StatusDot,
  StudioBadge,
  StudioCard,
  ToggleSwitch,
} from "../components/ui/Primitives";
import type { PerformanceMode } from "../types/protocol";
import {
  type BootEnvironmentInfo,
  type ExecutionSummary,
  type InstallScope,
  type PreferredCodecChoice,
  type SetupPlanPayload,
  type SetupPresetMode,
  getNativeBackdrop,
  installerBridge,
} from "./bridge";
import { INSTALLER_TEXT, type InstallerLang } from "./i18n";

interface Props {
  boot: BootEnvironmentInfo;
}

function isProgramFilesInstallDir(dir: string): boolean {
  const norm = dir.trim().replace(/\//g, "\\").toLowerCase();
  return (
    norm.includes("\\program files\\") ||
    norm.includes("\\program files (x86)\\")
  );
}

export const SetupApp: React.FC<Props> = ({ boot }) => {
  const [lang, setLang] = useState<InstallerLang>(
    boot.existingSettings?.language ?? boot.osLang ?? "vi"
  );
  const [theme, setTheme] = useState<"dark" | "light">(
    boot.existingSettings?.theme ?? "dark"
  );
  const [performanceMode, setPerformanceMode] = useState<PerformanceMode>(
    boot.existingSettings?.performanceMode ?? "balanced"
  );
  const [step, setStep] = useState<0 | 1 | 2 | 3>(0);

  const isExistingMachineInstall = boot.existingScope === "perMachine";

  // Personalization State
  const [mode, setMode] = useState<SetupPresetMode>(
    isExistingMachineInstall ? "office247" : "personal"
  );
  const [deviceName, setDeviceName] = useState<string>(
    boot.existingSettings?.deviceName || boot.defaultDeviceName || "MinViewer-PC"
  );
  const [preferredCodec, setPreferredCodec] = useState<PreferredCodecChoice>(
    boot.existingSettings?.preferredCodec ?? "DirtyTilesJpeg"
  );

  // System & Location State
  const [scope, setScope] = useState<InstallScope>(
    isExistingMachineInstall ? "perMachine" : "currentUser"
  );
  const [installDir, setInstallDir] = useState<string>(
    boot.existingInstallDir ||
      (isExistingMachineInstall ? boot.machineInstallDir : boot.userInstallDir)
  );
  const [freeSpaceBytes, setFreeSpaceBytes] = useState<number>(
    boot.freeSpaceBytes
  );
  const [installService, setInstallService] = useState<boolean>(
    isExistingMachineInstall &&
      boot.serviceState !== "NotInstalled" &&
      isProgramFilesInstallDir(
        boot.existingInstallDir || boot.machineInstallDir
      )
  );
  const [configureFirewall, setConfigureFirewall] = useState<boolean>(
    isExistingMachineInstall ? (boot.firewallConfigured ?? true) : false
  );
  const [launchAtStartup, setLaunchAtStartup] = useState<boolean>(
    boot.autostartEnabled ?? false
  );
  const [createDesktopShortcut, setCreateDesktopShortcut] =
    useState<boolean>(true);
  const [createStartMenuShortcut, setCreateStartMenuShortcut] =
    useState<boolean>(true);

  // Execution State
  const [installing, setInstalling] = useState<boolean>(false);
  const [progressPct, setProgressPct] = useState<number>(0);
  const [progressMsg, setProgressMsg] = useState<{ vi: string; en: string }>({
    vi: "",
    en: "",
  });
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [completedSummary, setCompletedSummary] =
    useState<ExecutionSummary | null>(null);
  const [launchOnExit, setLaunchOnExit] = useState<boolean>(true);

  const t = INSTALLER_TEXT[lang];
  const isLight = theme === "light";

  useEffect(() => {
    const backdrop =
      performanceMode === "low_spec" ? "solid" : getNativeBackdrop();
    applyThemeDom(isLight, backdrop, performanceMode);
    installerBridge.setTheme(!isLight);
  }, [isLight, performanceMode]);

  useEffect(() => {
    return installerBridge.subscribe((ev) => {
      if (ev.event === "folderPicked") {
        setInstallDir(ev.path);
        setFreeSpaceBytes(ev.freeSpaceBytes);
        if (!isProgramFilesInstallDir(ev.path)) {
          setInstallService(false);
        }
      } else if (ev.event === "diskSpaceUpdated") {
        setFreeSpaceBytes(ev.freeSpaceBytes);
      } else if (ev.event === "progress") {
        setProgressPct(ev.percent);
        setProgressMsg({ vi: ev.messageVi, en: ev.messageEn });
      } else if (ev.event === "completed") {
        setInstalling(false);
        setProgressPct(100);
        setCompletedSummary(ev.summary);
        if (ev.summary.portable) {
          installerBridge.launchInstalledApp(
            ev.summary.exePath,
            true,
            ev.summary.portableDataDir
          );
        }
      } else if (ev.event === "error") {
        setInstalling(false);
        setErrorMsg(ev.message);
      }
    });
  }, []);

  const applyPreset = (nextMode: SetupPresetMode) => {
    setMode(nextMode);
    if (nextMode === "personal") {
      setScope("currentUser");
      const target =
        boot.existingScope === "currentUser" && boot.existingInstallDir
          ? boot.existingInstallDir
          : boot.userInstallDir;
      setInstallDir(target);
      installerBridge.queryDiskSpace(target);
      setInstallService(false);
      setConfigureFirewall(false);
      setLaunchAtStartup(false);
      setCreateDesktopShortcut(true);
      setCreateStartMenuShortcut(true);
    } else if (nextMode === "office247") {
      setScope("perMachine");
      const target =
        boot.existingScope === "perMachine" && boot.existingInstallDir
          ? boot.existingInstallDir
          : boot.machineInstallDir;
      setInstallDir(target);
      installerBridge.queryDiskSpace(target);
      setInstallService(true);
      setConfigureFirewall(true);
      setLaunchAtStartup(true);
      setCreateDesktopShortcut(true);
      setCreateStartMenuShortcut(true);
    } else {
      setInstallService(false);
      setConfigureFirewall(false);
      setLaunchAtStartup(false);
    }
  };

  const handleScopeChange = (nextScope: InstallScope) => {
    setScope(nextScope);
    const nextDir =
      nextScope === "perMachine" ? boot.machineInstallDir : boot.userInstallDir;
    setInstallDir(nextDir);
    installerBridge.queryDiskSpace(nextDir);
    if (nextScope === "currentUser" && installService) {
      setInstallService(false);
    }
  };

  const handleToggleInstallService = (next: boolean) => {
    if (next) {
      if (scope !== "perMachine") {
        setScope("perMachine");
      }
      if (!isProgramFilesInstallDir(installDir)) {
        setInstallDir(boot.machineInstallDir);
        installerBridge.queryDiskSpace(boot.machineInstallDir);
      }
      setInstallService(true);
    } else {
      setInstallService(false);
    }
  };

  const servicePathInvalid =
    mode !== "portable" &&
    installService &&
    (scope !== "perMachine" || !isProgramFilesInstallDir(installDir));

  const requiresAdmin = useMemo(() => {
    if (mode === "portable") return false;
    const switchingDownFromMachine =
      scope === "currentUser" && boot.existingScope === "perMachine";
    return (
      !boot.isElevated &&
      (scope === "perMachine" ||
        switchingDownFromMachine ||
        installService ||
        configureFirewall)
    );
  }, [
    boot.isElevated,
    boot.existingScope,
    mode,
    scope,
    installService,
    configureFirewall,
  ]);

  const buildPlan = (): SetupPlanPayload => ({
    mode,
    installDir: installDir.trim() || boot.userInstallDir,
    scope,
    deviceName: deviceName.trim() || boot.defaultDeviceName || "MinViewer-PC",
    theme,
    language: lang,
    preferredCodec,
    performanceMode,
    installService: mode === "portable" ? false : installService,
    configureFirewall: mode === "portable" ? false : configureFirewall,
    launchAtStartup: mode === "portable" ? false : launchAtStartup,
    createDesktopShortcut: mode === "portable" ? false : createDesktopShortcut,
    createStartMenuShortcut:
      mode === "portable" ? false : createStartMenuShortcut,
  });

  const triggerExecution = () => {
    setErrorMsg(null);
    setCompletedSummary(null);
    setInstalling(true);
    setProgressPct(8);
    setProgressMsg({
      vi: "Đang khởi tạo tiến trình thiết lập...",
      en: "Initializing setup workflow...",
    });
    setStep(3);
    installerBridge.startSetup(buildPlan());
  };

  const reqMbNum = Math.max(
    1,
    Math.round(boot.estimatedRequiredBytes / (1024 * 1024))
  );
  const reqMb = reqMbNum.toString();
  const freeGb = (freeSpaceBytes / (1024 * 1024 * 1024)).toFixed(1);
  const insufficientDisk =
    mode !== "portable" &&
    freeSpaceBytes > 0 &&
    freeSpaceBytes < boot.estimatedRequiredBytes;
  const diskBarPercent =
    freeSpaceBytes > 0
      ? Math.min(
          100,
          Math.max(
            6,
            Math.round((boot.estimatedRequiredBytes / freeSpaceBytes) * 100)
          )
        )
      : 12;

  return (
    <MotionConfig
      reducedMotion={performanceMode === "low_spec" ? "always" : "user"}
    >
      <div className="w-screen h-screen rounded-xl border border-mv-strong mv-window-shell text-mv-fg flex flex-col overflow-hidden">
        {/* Clean Frameless Studio Header */}
        <header
          onMouseDown={(e) => {
            if ((e.target as HTMLElement).closest("button")) return;
            installerBridge.dragWindow();
          }}
          className="h-10 pl-4 pr-0 flex items-center justify-between bg-mv-rail border-b border-mv-subtle shrink-0 cursor-default z-20"
        >
          <div className="flex items-center gap-2 pointer-events-none">
            <BrandMark size="sm" />
            <span className="font-semibold tracking-tight text-[13px] text-mv-fg">
              MinViewer
            </span>
            <span className="text-[11.5px] text-mv-muted">
              • {t.setupBadge} v{boot.version}
            </span>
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
              title={isLight ? "Deep Sky Slate" : "Warm Porcelain"}
              className="w-7 h-7 rounded-md flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
            >
              {isLight ? (
                <Moon className="w-3.5 h-3.5" />
              ) : (
                <Sun className="w-3.5 h-3.5" />
              )}
            </button>

            <div className="h-3.5 w-px bg-mv-subtle ml-0.5" />

            <button
              type="button"
              onClick={() => installerBridge.minimizeWindow()}
              className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
              title={t.minimizeTitle}
            >
              <Minus className="w-3.5 h-3.5" />
            </button>

            <button
              type="button"
              disabled={installing}
              onClick={() => installerBridge.closeWindow()}
              className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white disabled:opacity-35 transition-colors cursor-pointer"
              title={t.closeTitle}
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </header>

        {/* Main Split Stage */}
        <div className="flex-1 flex min-h-0">
          {/* Left Step Rail + Compact Identity Preview */}
          <aside className="w-[242px] border-r border-mv-subtle bg-mv-rail p-4 flex flex-col justify-between shrink-0">
            <div>
              <div className="text-[11px] font-semibold text-mv-muted mb-2.5 px-2">
                {t.workflowHeader}
              </div>

              <div className="space-y-1">
                {t.steps.map((s, idx) => {
                  const isCurrent = step === idx;
                  const isDone =
                    step > idx || (idx === 3 && completedSummary !== null);
                  return (
                    <button
                      key={s.title}
                      type="button"
                      disabled={installing || idx > step}
                      onClick={() => {
                        if (!installing && idx < 3) setStep(idx as 0 | 1 | 2);
                      }}
                      className={`w-full text-left px-2.5 py-2 rounded-lg flex items-center gap-2.5 transition-colors border ${
                        isCurrent
                          ? "bg-mv-panel border-mv-subtle text-mv-fg"
                          : "border-transparent"
                      } ${
                        !installing && idx <= step && idx < 3
                          ? "cursor-pointer hover:bg-mv-hover"
                          : "cursor-default"
                      }`}
                    >
                      <div
                        className={`w-6 h-6 rounded-full flex items-center justify-center text-[11px] font-mono font-semibold shrink-0 border ${
                          isDone
                            ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                            : isCurrent
                            ? "bg-mv-accent border-mv-accent text-white"
                            : "bg-mv-recessed border-mv-strong text-mv-muted"
                        }`}
                      >
                        {isDone ? <Check className="w-3.5 h-3.5" /> : idx + 1}
                      </div>
                      <div className="min-w-0">
                        <div
                          className={`text-[12.5px] font-semibold truncate ${
                            isCurrent || isDone
                              ? "text-mv-fg"
                              : "text-mv-secondary"
                          }`}
                        >
                          {s.title}
                        </div>
                        <div className="text-[11px] text-mv-muted truncate">
                          {s.desc}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Clean Workstation Preview Card */}
            <div className="rounded-xl mv-surface-recessed p-3 space-y-2.5">
              <div className="flex items-center justify-between gap-1.5">
                <span className="text-[11px] font-medium text-mv-muted truncate">
                  {t.livePreviewTitle}
                </span>
                <span className="inline-flex items-center gap-1.5 text-[11px] font-medium text-mv-emerald-fg shrink-0">
                  <StatusDot color="emerald" size="xs" />
                  {t.readyOnline}
                </span>
              </div>

              <div className="flex items-center gap-2.5 min-w-0">
                <div className="w-8 h-8 rounded-lg bg-mv-panel border border-mv-subtle flex items-center justify-center text-mv-accent-fg shrink-0">
                  <Monitor className="w-4 h-4" />
                </div>
                <div className="min-w-0">
                  <div className="text-[12.5px] font-semibold text-mv-fg truncate">
                    {deviceName.trim() || boot.defaultDeviceName}
                  </div>
                  <div className="text-[11px] text-mv-muted truncate">
                    {boot.osVersion}
                  </div>
                </div>
              </div>

              <div className="rounded-lg px-2.5 py-1.5 bg-mv-panel border border-mv-subtle flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-[10px] text-mv-muted">
                    {t.partnerIdLabel}
                  </div>
                  <div className="text-[12px] font-mono font-semibold tracking-wide text-mv-fg whitespace-nowrap">
                    842 ••• •••
                  </div>
                </div>
                <StudioBadge tone="accent" mono className="shrink-0">
                  {t.fixedBadge}
                </StudioBadge>
              </div>

              <div className="flex flex-wrap gap-1.5">
                <StudioBadge
                  mono
                  tone={mode === "portable" ? "amber" : "accent"}
                >
                  {mode === "portable"
                    ? "Portable"
                    : mode === "office247"
                    ? "Host 24/7"
                    : "Personal"}
                </StudioBadge>
                {performanceMode === "low_spec" && (
                  <StudioBadge mono tone="emerald">
                    Low-Spec
                  </StudioBadge>
                )}
                {installService && mode !== "portable" && (
                  <StudioBadge mono tone="emerald">
                    UAC
                  </StudioBadge>
                )}
              </div>
            </div>
          </aside>

          {/* Right Interactive Content Stage */}
          <main className="flex-1 flex flex-col justify-between p-6 min-w-0">
            {/* STEP 0: Deployment Presets */}
            {step === 0 && (
              <div className="flex-1 flex flex-col justify-between min-h-0">
                <div className="space-y-3.5 overflow-y-auto pr-1">
                  <div>
                    <h1 className="text-[18px] font-semibold tracking-[-0.02em] text-mv-fg">
                      {t.step1Heading}
                    </h1>
                    <p className="text-[12.5px] text-mv-secondary mt-0.5">
                      {t.step1Sub}
                    </p>
                  </div>

                  {boot.existingVersion && (
                    <div className="px-3.5 py-2 rounded-lg border border-mv-accent-border bg-mv-accent-soft text-[12px] text-mv-fg flex items-center gap-2">
                      <Info className="w-3.5 h-3.5 text-mv-accent-fg shrink-0" />
                      <span>{t.updateDetected(boot.existingVersion)}</span>
                    </div>
                  )}

                  <div className="space-y-2.5">
                    {(
                      [
                        {
                          id: "personal" as const,
                          icon: UserCheck,
                          tone: "accent" as const,
                          data: t.presets.personal,
                        },
                        {
                          id: "office247" as const,
                          icon: Building2,
                          tone: "emerald" as const,
                          data: t.presets.office247,
                        },
                        {
                          id: "portable" as const,
                          icon: Zap,
                          tone: "amber" as const,
                          data: t.presets.portable,
                        },
                      ] as const
                    ).map((item) => {
                      const selected = mode === item.id;
                      return (
                        <StudioCard
                          key={item.id}
                          interactive
                          tone={selected ? "accent" : "default"}
                          onClick={() => applyPreset(item.id)}
                          className={`w-full text-left p-4 rounded-xl flex items-start gap-3 cursor-pointer ${
                            selected ? "bg-mv-accent-soft/50" : ""
                          }`}
                        >
                          <div
                            className={`mt-0.5 w-4 h-4 rounded-full border flex items-center justify-center shrink-0 ${
                              selected
                                ? "border-mv-accent bg-mv-accent"
                                : "border-mv-strong bg-mv-input"
                            }`}
                          >
                            {selected && (
                              <span className="w-1.5 h-1.5 rounded-full bg-white" />
                            )}
                          </div>

                          <div className="flex-1 min-w-0">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-[13.5px] font-semibold text-mv-fg">
                                {item.data.title}
                              </span>
                              <StudioBadge tone={item.tone}>
                                {item.data.badge}
                              </StudioBadge>
                            </div>
                            <p className="text-[12px] text-mv-secondary mt-1 leading-relaxed">
                              {item.data.desc}
                            </p>
                            <div className="flex flex-wrap items-center gap-3 mt-2 text-[11.5px] text-mv-muted">
                              {item.data.highlights.map((hl) => (
                                <span
                                  key={hl}
                                  className="inline-flex items-center gap-1"
                                >
                                  <Check className="w-3 h-3 text-mv-emerald-fg" />
                                  <span>{hl}</span>
                                </span>
                              ))}
                            </div>
                          </div>
                        </StudioCard>
                      );
                    })}
                  </div>
                </div>

                <div className="pt-3.5 border-t border-mv-subtle flex items-center justify-between gap-3 shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(1)}
                    className="px-3.5 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                  >
                    <span>{t.customizeBtn}</span>
                    <ArrowRight className="w-3.5 h-3.5" />
                  </button>

                  <div className="flex items-center gap-3">
                    <span className="hidden sm:inline font-mono text-[11.5px] text-mv-muted">
                      {t.sizeEstimate(reqMb)}
                    </span>
                    <button
                      type="button"
                      disabled={insufficientDisk}
                      onClick={triggerExecution}
                      className="px-4 py-2 rounded-lg mv-btn-primary disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer"
                    >
                      {requiresAdmin && <Shield className="w-3.5 h-3.5" />}
                      <span>
                        {mode === "portable"
                          ? t.quickPortableBtn
                          : t.quickInstallBtn}
                      </span>
                      <Play className="w-3 h-3 fill-current" />
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* STEP 1: Personalize Device, Theme, Performance Mode & Codec */}
            {step === 1 && (
              <div className="flex-1 flex flex-col justify-between min-h-0">
                <div className="space-y-3 overflow-y-auto pr-1">
                  <div>
                    <div className="flex items-center gap-2">
                      <StudioBadge tone="accent" mono>
                        {t.stepTag(2)}
                      </StudioBadge>
                      <h2 className="text-[16px] font-semibold text-mv-fg">
                        {t.step2Heading}
                      </h2>
                    </div>
                    <p className="text-[12px] text-mv-secondary mt-0.5">
                      {t.step2Sub}
                    </p>
                  </div>

                  {/* Device Name */}
                  <StudioCard className="rounded-xl px-4 py-3 space-y-2">
                    <div className="flex items-center justify-between text-[12px]">
                      <label className="font-medium text-mv-fg">
                        {t.deviceNameLabel}
                      </label>
                      {deviceName.trim().length > 0 && (
                        <span className="font-mono text-[11px] text-mv-emerald-fg">
                          {t.validLabel}
                        </span>
                      )}
                    </div>
                    <input
                      type="text"
                      maxLength={42}
                      value={deviceName}
                      onChange={(e) => setDeviceName(e.target.value)}
                      placeholder={t.deviceNamePlaceholder}
                      className="w-full px-3 py-1.5 rounded-lg mv-input text-[12.5px] font-mono font-medium text-mv-fg"
                    />
                    <div className="flex flex-wrap items-center gap-1.5">
                      {t.nameSuggestions.map((chip) => (
                        <button
                          key={chip}
                          type="button"
                          onClick={() => setDeviceName(chip)}
                          className={`text-[11px] px-2.5 py-0.5 rounded-md border transition-colors cursor-pointer ${
                            deviceName === chip
                              ? "mv-btn-primary font-medium"
                              : "bg-mv-elevated border-mv-subtle text-mv-secondary hover:text-mv-fg"
                          }`}
                        >
                          {chip}
                        </button>
                      ))}
                      <button
                        type="button"
                        onClick={() => setDeviceName(boot.defaultDeviceName)}
                        className="text-[11px] px-2.5 py-0.5 rounded-md border border-mv-subtle bg-mv-elevated text-mv-secondary hover:text-mv-fg flex items-center gap-1 cursor-pointer"
                      >
                        <RotateCcw className="w-2.5 h-2.5" />
                        <span>
                          {t.resetHostname} ({boot.defaultDeviceName})
                        </span>
                      </button>
                    </div>
                  </StudioCard>

                  {/* Theme + Performance Mode */}
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <StudioCard className="rounded-xl p-3.5 space-y-2">
                      <div className="text-[12px] font-semibold text-mv-fg">
                        {t.themeLabel}
                      </div>
                      <SegmentedControl
                        fullWidth
                        size="xs"
                        value={theme}
                        onChange={setTheme}
                        options={[
                          { value: "dark", label: t.themeDarkTitle },
                          { value: "light", label: t.themeLightTitle },
                        ]}
                      />
                      <p className="text-[11px] text-mv-secondary leading-snug">
                        {theme === "dark" ? t.themeDarkDesc : t.themeLightDesc}
                      </p>
                    </StudioCard>

                    <StudioCard className="rounded-xl p-3.5 space-y-2">
                      <div className="text-[12px] font-semibold text-mv-fg flex items-center justify-between">
                        <span>{t.perfLabel}</span>
                        <Zap className="w-3.5 h-3.5 text-mv-emerald-fg" />
                      </div>
                      <SegmentedControl
                        fullWidth
                        size="xs"
                        value={performanceMode}
                        onChange={setPerformanceMode}
                        options={[
                          { value: "balanced", label: t.perfBalancedShort },
                          { value: "low_spec", label: t.perfLowSpecShort },
                          { value: "full", label: t.perfFullShort },
                        ]}
                      />
                      <p className="text-[11px] text-mv-secondary leading-snug">
                        {performanceMode === "low_spec"
                          ? t.perfLowSpecHint
                          : performanceMode === "full"
                          ? t.perfFullHint
                          : t.perfBalancedHint}
                      </p>
                    </StudioCard>
                  </div>

                  {/* Preferred Codec */}
                  <div className="space-y-1.5">
                    <label className="block text-[12px] font-medium text-mv-secondary">
                      {t.codecLabel}
                    </label>
                    <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                      {(
                        [
                          {
                            id: "DirtyTilesJpeg" as const,
                            title: t.codecTilesTitle,
                            tag: t.codecTilesTag,
                            desc: t.codecTilesDesc,
                          },
                          {
                            id: "DirtyTilesLz4" as const,
                            title: t.codecLz4Title,
                            tag: t.codecLz4Tag,
                            desc: t.codecLz4Desc,
                          },
                          {
                            id: "H264AnnexB" as const,
                            title: t.codecH264Title,
                            tag: t.codecH264Tag,
                            desc: t.codecH264Desc,
                          },
                        ] as const
                      ).map((c) => {
                        const active = preferredCodec === c.id;
                        return (
                          <StudioCard
                            key={c.id}
                            interactive
                            tone={active ? "accent" : "default"}
                            onClick={() => setPreferredCodec(c.id)}
                            className={`p-3 rounded-xl text-left cursor-pointer ${
                              active ? "bg-mv-accent-soft/50" : ""
                            }`}
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-[12.5px] font-semibold text-mv-fg">
                                {c.title}
                              </span>
                              <StudioBadge tone="emerald" mono>
                                {c.tag}
                              </StudioBadge>
                            </div>
                            <div className="text-[11px] text-mv-secondary mt-1 leading-snug">
                              {c.desc}
                            </div>
                          </StudioCard>
                        );
                      })}
                    </div>
                  </div>
                </div>

                <div className="pt-3.5 border-t border-mv-subtle flex items-center justify-between shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(0)}
                    className="px-3.5 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                  >
                    <ArrowLeft className="w-3.5 h-3.5" />
                    <span>{t.backBtn}</span>
                  </button>

                  {mode === "portable" ? (
                    <button
                      type="button"
                      onClick={triggerExecution}
                      className="px-4 py-2 rounded-lg mv-btn-primary text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer"
                    >
                      <span>{t.quickPortableBtn}</span>
                      <Play className="w-3 h-3 fill-current" />
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() => setStep(2)}
                      className="px-4 py-2 rounded-lg mv-btn-primary text-[12.5px] font-semibold flex items-center gap-1.5 cursor-pointer"
                    >
                      <span>{t.nextBtn}</span>
                      <ArrowRight className="w-3.5 h-3.5" />
                    </button>
                  )}
                </div>
              </div>
            )}

            {/* STEP 2: System Integration & Folder */}
            {step === 2 && (
              <div className="flex-1 flex flex-col justify-between min-h-0">
                <div className="space-y-3 overflow-y-auto pr-1">
                  <div>
                    <div className="flex items-center gap-2">
                      <StudioBadge tone="emerald" mono>
                        {t.stepTag(3)}
                      </StudioBadge>
                      <h2 className="text-[16px] font-semibold text-mv-fg">
                        {t.step3Heading}
                      </h2>
                    </div>
                    <p className="text-[12px] text-mv-secondary mt-0.5">
                      {t.step3Sub}
                    </p>
                  </div>

                  {/* Scope + Path + Disk Space Meter */}
                  <StudioCard className="px-4 py-3.5 rounded-xl space-y-2.5">
                    <SegmentedControl
                      fullWidth
                      value={scope}
                      onChange={handleScopeChange}
                      options={[
                        { value: "currentUser", label: t.scopeUser },
                        { value: "perMachine", label: t.scopeMachine },
                      ]}
                    />

                    <div className="flex items-center justify-between text-[11.5px]">
                      <span className="font-medium text-mv-secondary">
                        {t.installDirLabel}:
                      </span>
                      <span
                        className={`font-mono ${
                          insufficientDisk
                            ? "text-mv-danger-fg font-semibold"
                            : "text-mv-emerald-fg"
                        }`}
                      >
                        {t.diskSpaceInfo(reqMb, freeGb)}
                      </span>
                    </div>

                    <div className="flex gap-2">
                      <input
                        type="text"
                        value={installDir}
                        onChange={(e) => setInstallDir(e.target.value)}
                        onBlur={() => installerBridge.queryDiskSpace(installDir)}
                        className="flex-1 px-3 py-1.5 rounded-lg mv-input text-[12px] font-mono text-mv-fg"
                      />
                      <button
                        type="button"
                        onClick={() => installerBridge.pickFolder(installDir)}
                        className="px-3 py-1.5 rounded-lg mv-btn-secondary text-[12px] font-medium flex items-center gap-1.5 shrink-0 cursor-pointer"
                      >
                        <FolderOpen className="w-3.5 h-3.5 text-mv-accent-fg" />
                        <span>{t.browseBtn}</span>
                      </button>
                    </div>

                    <div className="h-1.5 rounded-full bg-mv-recessed overflow-hidden">
                      <div
                        className={`h-full rounded-full ${
                          insufficientDisk ? "bg-mv-danger" : "bg-mv-emerald"
                        }`}
                        style={{ width: `${diskBarPercent}%` }}
                      />
                    </div>

                    {insufficientDisk && (
                      <div className="text-[11px] text-mv-danger-fg font-medium">
                        {t.insufficientDiskWarn(reqMb)}
                      </div>
                    )}
                  </StudioCard>

                  {/* System Integration Switches */}
                  <StudioCard className="rounded-xl divide-y divide-mv-subtle overflow-hidden">
                    {[
                      {
                        checked: installService,
                        onChange: handleToggleInstallService,
                        title: t.toggles.serviceTitle,
                        desc: t.toggles.serviceDesc,
                        note: servicePathInvalid
                          ? t.toggles.servicePathWarn
                          : scope === "currentUser"
                          ? t.toggles.serviceSecurityNote
                          : null,
                        noteIsError: servicePathInvalid,
                        admin: true,
                      },
                      {
                        checked: configureFirewall,
                        onChange: setConfigureFirewall,
                        title: t.toggles.firewallTitle,
                        desc: t.toggles.firewallDesc,
                        note: null,
                        noteIsError: false,
                        admin: true,
                      },
                      {
                        checked: launchAtStartup,
                        onChange: setLaunchAtStartup,
                        title: t.toggles.startupTitle,
                        desc: t.toggles.startupDesc,
                        note: null,
                        noteIsError: false,
                        admin: false,
                      },
                    ].map((item) => (
                      <div
                        key={item.title}
                        onClick={() => item.onChange(!item.checked)}
                        className="px-4 py-2.5 flex items-center justify-between gap-3 cursor-pointer hover:bg-mv-hover transition-colors"
                      >
                        <div className="min-w-0">
                          <div className="text-[12.5px] font-medium text-mv-fg flex flex-wrap items-center gap-1.5">
                            <span>{item.title}</span>
                            {item.admin && (
                              <StudioBadge tone="amber" mono>
                                <Shield className="w-2.5 h-2.5" />
                                {t.adminBadge}
                              </StudioBadge>
                            )}
                          </div>
                          <div className="text-[11px] text-mv-secondary mt-0.5">
                            {item.desc}
                          </div>
                          {item.note && (
                            <div
                              className={`text-[10.5px] mt-1 leading-snug ${
                                item.noteIsError
                                  ? "text-mv-danger-fg font-medium"
                                  : "text-mv-amber-fg"
                              }`}
                            >
                              {item.note}
                            </div>
                          )}
                        </div>
                        <ToggleSwitch
                          size="sm"
                          checked={item.checked}
                          onChange={item.onChange}
                        />
                      </div>
                    ))}

                    <div className="px-4 py-2.5 flex flex-wrap items-center gap-5">
                      <CheckOption
                        checked={createDesktopShortcut}
                        onChange={setCreateDesktopShortcut}
                        label={t.toggles.desktopTitle}
                      />
                      <CheckOption
                        checked={createStartMenuShortcut}
                        onChange={setCreateStartMenuShortcut}
                        label={t.toggles.startMenuTitle}
                      />
                    </div>
                  </StudioCard>

                  <div
                    className={`text-[11.5px] flex items-center gap-1.5 font-medium ${
                      requiresAdmin ? "text-mv-amber-fg" : "text-mv-emerald-fg"
                    }`}
                  >
                    {requiresAdmin ? (
                      <Lock className="w-3.5 h-3.5 shrink-0" />
                    ) : (
                      <Wifi className="w-3.5 h-3.5 shrink-0" />
                    )}
                    <span>{requiresAdmin ? t.uacNotice : t.noUacNotice}</span>
                  </div>
                </div>

                <div className="pt-3.5 border-t border-mv-subtle flex items-center justify-between shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(1)}
                    className="px-3.5 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                  >
                    <ArrowLeft className="w-3.5 h-3.5" />
                    <span>{t.backBtn}</span>
                  </button>

                  <button
                    type="button"
                    disabled={insufficientDisk || servicePathInvalid}
                    onClick={triggerExecution}
                    className="px-5 py-2 rounded-lg mv-btn-primary disabled:opacity-45 disabled:cursor-not-allowed text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer"
                  >
                    {requiresAdmin && <Shield className="w-3.5 h-3.5" />}
                    <span>{t.installNowBtn}</span>
                    <Play className="w-3 h-3 fill-current" />
                  </button>
                </div>
              </div>
            )}

            {/* STEP 3: Execution Progress & Ready Screen */}
            {step === 3 && (
              <div className="flex-1 flex flex-col justify-between min-h-0">
                <div className="space-y-4 my-auto">
                  {installing && (
                    <StudioCard tone="accent" className="rounded-xl p-6 space-y-4">
                      <div className="flex items-center gap-3">
                        <BrandMark size="md" />
                        <div>
                          <h2 className="text-[14.5px] font-semibold text-mv-fg">
                            {mode === "portable"
                              ? t.step4PortableHeading
                              : t.step4InstallingHeading}
                          </h2>
                          <p className="text-[12.5px] text-mv-secondary mt-0.5">
                            {lang === "vi" ? progressMsg.vi : progressMsg.en}
                          </p>
                        </div>
                      </div>

                      <div className="space-y-1.5">
                        <div className="h-2 rounded-full bg-mv-recessed border border-mv-subtle overflow-hidden">
                          <div
                            className="h-full mv-progress-bar rounded-full"
                            style={{ width: `${progressPct}%` }}
                          />
                        </div>
                        <div className="flex items-center justify-between text-[11.5px] font-mono text-mv-secondary tabular-nums">
                          <span>Zlib Payload Stream</span>
                          <span className="text-mv-accent-fg font-semibold">
                            {progressPct}%
                          </span>
                        </div>
                      </div>
                    </StudioCard>
                  )}

                  {errorMsg && !installing && (
                    <div className="p-4 rounded-xl border border-mv-danger-border bg-mv-danger-soft space-y-2">
                      <div className="text-[14px] font-semibold text-mv-danger-fg">
                        {lang === "vi"
                          ? "Không thể hoàn tất cài đặt"
                          : "Setup encountered an issue"}
                      </div>
                      <p className="text-[12.5px] text-mv-fg break-words">
                        {errorMsg}
                      </p>
                    </div>
                  )}

                  {completedSummary && !installing && (
                    <div className="space-y-4">
                      <div className="flex items-center gap-3">
                        <div className="w-10 h-10 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center text-mv-emerald-fg shrink-0">
                          <CheckCircle2 className="w-5 h-5" />
                        </div>
                        <div>
                          <h2 className="text-[15.5px] font-semibold text-mv-fg">
                            {completedSummary.portable
                              ? t.step4PortableReadyHeading
                              : t.step4ReadyHeading}
                          </h2>
                          <p className="text-[12.5px] text-mv-secondary">
                            {t.step4ReadySub}
                          </p>
                        </div>
                      </div>

                      <StudioCard
                        tone="emerald"
                        className="rounded-xl p-4 grid grid-cols-2 gap-3 text-[12.5px]"
                      >
                        <div>
                          <div className="text-[11px] font-medium text-mv-muted">
                            {t.summaryLabels.device}
                          </div>
                          <div className="font-semibold text-mv-fg mt-0.5 truncate">
                            {deviceName}
                          </div>
                        </div>
                        <div>
                          <div className="text-[11px] font-medium text-mv-muted">
                            {t.summaryLabels.appearance}
                          </div>
                          <div className="font-semibold text-mv-fg mt-0.5">
                            {theme === "dark"
                              ? "Deep Sky Slate"
                              : "Warm Porcelain"}{" "}
                            •{" "}
                            {lang.toUpperCase()}
                          </div>
                        </div>
                        <div className="col-span-2 pt-2.5 border-t border-mv-subtle">
                          <div className="text-[11px] font-medium text-mv-muted">
                            {t.summaryLabels.location}
                          </div>
                          <div className="font-mono text-[11.5px] text-mv-secondary mt-0.5 truncate">
                            {completedSummary.installDir}
                          </div>
                        </div>
                        <div className="col-span-2 flex flex-wrap gap-1.5 pt-1">
                          <StudioBadge tone="accent" mono>
                            {preferredCodec === "DirtyTilesJpeg"
                              ? t.codecTilesTitle
                              : preferredCodec === "DirtyTilesLz4"
                              ? t.codecLz4Title
                              : t.codecH264Title}
                          </StudioBadge>
                          <StudioBadge
                            tone={
                              performanceMode === "low_spec"
                                ? "emerald"
                                : "neutral"
                            }
                            mono
                          >
                            {performanceMode === "low_spec"
                              ? t.summaryBadges.lowSpec
                              : performanceMode === "full"
                              ? t.summaryBadges.fullVisuals
                              : t.summaryBadges.balanced}
                          </StudioBadge>
                          {completedSummary.serviceInstalled && (
                            <StudioBadge tone="emerald" mono>
                              {t.summaryBadges.serviceActive}
                            </StudioBadge>
                          )}
                          {completedSummary.firewallConfigured && (
                            <StudioBadge mono>
                              {t.summaryBadges.firewallReady}
                            </StudioBadge>
                          )}
                        </div>
                      </StudioCard>

                      {!completedSummary.portable && (
                        <CheckOption
                          checked={launchOnExit}
                          onChange={setLaunchOnExit}
                          label={t.launchOnExit}
                        />
                      )}
                    </div>
                  )}
                </div>

                <div className="pt-3.5 border-t border-mv-subtle flex items-center justify-between gap-2.5 shrink-0">
                  <span className="font-mono text-[11px] text-mv-muted flex items-center gap-1.5">
                    <ShieldCheck className="w-3.5 h-3.5 text-mv-emerald-fg" />
                    Ed25519 • QUIC TLS 1.3
                  </span>

                  <div>
                    {errorMsg && !installing && (
                      <button
                        type="button"
                        onClick={() => setStep(mode === "portable" ? 1 : 2)}
                        className="px-4 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium cursor-pointer"
                      >
                        {t.retryBtn}
                      </button>
                    )}

                    {completedSummary && !installing && (
                      <button
                        type="button"
                        onClick={() => {
                          if (launchOnExit && !completedSummary.portable) {
                            installerBridge.launchInstalledApp(
                              completedSummary.exePath,
                              false,
                              null
                            );
                          } else {
                            installerBridge.closeWindow();
                          }
                        }}
                        className="px-5 py-2 rounded-lg mv-btn-primary text-[12.5px] font-semibold flex items-center gap-2 cursor-pointer"
                      >
                        <span>
                          {launchOnExit ? t.finishAndLaunchBtn : t.closeBtn}
                        </span>
                        <Play className="w-3 h-3 fill-current" />
                      </button>
                    )}
                  </div>
                </div>
              </div>
            )}
          </main>
        </div>
      </div>
    </MotionConfig>
  );
};
