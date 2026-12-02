import React, { useEffect, useMemo, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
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
  AuroraCard,
  BrandMark,
  CheckOption,
  MV_EASE_OUT,
  MV_SPRING_SNAPPY,
  SegmentedControl,
  StatusDot,
  ToggleSwitch,
} from "../components/ui/Primitives";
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

export const SetupApp: React.FC<Props> = ({ boot }) => {
  const [lang, setLang] = useState<InstallerLang>(
    boot.existingSettings?.language ?? boot.osLang ?? "vi"
  );
  const [theme, setTheme] = useState<"dark" | "light">(
    boot.existingSettings?.theme ?? "dark"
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
    isExistingMachineInstall ? boot.serviceState !== "NotInstalled" : false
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
    applyThemeDom(isLight, getNativeBackdrop());
    installerBridge.setTheme(!isLight);
  }, [isLight]);

  useEffect(() => {
    return installerBridge.subscribe((ev) => {
      if (ev.event === "folderPicked") {
        setInstallDir(ev.path);
        setFreeSpaceBytes(ev.freeSpaceBytes);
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
  };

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
    <div className="w-screen h-screen rounded-xl border border-mv-strong mv-window-shell text-mv-fg flex flex-col overflow-hidden transition-colors duration-150">
      {/* Windows 11 Draggable Frameless Glass Header */}
      <header
        onMouseDown={(e) => {
          if ((e.target as HTMLElement).closest("button")) return;
          installerBridge.dragWindow();
        }}
        className="h-11 pl-4 pr-0 flex items-center justify-between bg-mv-rail backdrop-blur-2xl border-b border-mv-subtle mv-aurora-divider shrink-0 cursor-default z-20"
      >
        <div className="flex items-center gap-2.5 pointer-events-none">
          <BrandMark size="sm" />
          <div className="flex items-center gap-2">
            <span className="font-bold tracking-tight text-[13px] text-mv-fg">
              MinViewer
            </span>
            <span className="font-mono text-[10px] font-medium px-2 py-0.5 rounded-full bg-mv-elevated/80 border border-mv-subtle text-mv-secondary">
              {t.setupBadge} • v{boot.version}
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

          <motion.button
            type="button"
            whileTap={{ scale: 0.9 }}
            onClick={() => setTheme(isLight ? "dark" : "light")}
            title={isLight ? "Aurora Dark" : "Frosted Light"}
            className="w-7 h-7 rounded-lg flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          >
            {isLight ? (
              <Moon className="w-3.5 h-3.5" />
            ) : (
              <Sun className="w-3.5 h-3.5" />
            )}
          </motion.button>

          <div className="h-4 w-px bg-mv-subtle ml-0.5" />

          <button
            type="button"
            onClick={() => installerBridge.minimizeWindow()}
            className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
            title="Minimize"
          >
            <Minus className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            disabled={installing}
            onClick={() => installerBridge.closeWindow()}
            className="h-full w-10 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white disabled:opacity-35 transition-colors cursor-pointer"
            title="Close"
          >
            <X className="w-4 h-4" />
          </button>
        </div>
      </header>

      {/* Main Split Stage */}
      <div className="flex-1 flex min-h-0">
        {/* Left Step Rail + Live Network Node Preview */}
        <aside className="w-[248px] border-r border-mv-subtle bg-mv-rail backdrop-blur-2xl p-4 flex flex-col justify-between shrink-0">
          <div>
            <div className="text-[10px] font-bold uppercase tracking-widest text-mv-muted mb-3 px-1">
              {t.workflowHeader}
            </div>

            <div className="relative space-y-1">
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
                    className={`relative w-full text-left px-2.5 py-2 rounded-xl flex items-center gap-3 transition-colors ${
                      !installing && idx <= step && idx < 3
                        ? "cursor-pointer hover:bg-mv-hover/65"
                        : "cursor-default"
                    }`}
                  >
                    {isCurrent && (
                      <>
                        <motion.span
                          layoutId="setup-step-pill"
                          transition={MV_SPRING_SNAPPY}
                          className="absolute inset-0 rounded-xl bg-mv-accent-soft border border-mv-accent-border shadow-[inset_0_1px_0_var(--mv-specular-top)]"
                        />
                        <motion.span
                          layoutId="setup-step-bar"
                          transition={MV_SPRING_SNAPPY}
                          className="absolute left-0 top-2 bottom-2 w-[3px] rounded-full bg-gradient-to-b from-indigo-400 via-sky-400 to-violet-400 shadow-[0_0_8px_rgba(56,189,248,0.8)]"
                        />
                      </>
                    )}
                    <div
                      className={`relative z-10 w-6 h-6 rounded-full flex items-center justify-center text-[11px] font-mono font-bold shrink-0 border transition-colors ${
                        isDone
                          ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                          : isCurrent
                          ? "bg-gradient-to-br from-indigo-500 to-sky-500 border-white/30 text-white shadow-[0_0_12px_-2px_rgba(99,102,241,0.7)]"
                          : "bg-mv-recessed border-mv-strong text-mv-muted"
                      }`}
                    >
                      {isDone ? <Check className="w-3.5 h-3.5" /> : idx + 1}
                    </div>
                    <div className="relative z-10 min-w-0">
                      <div
                        className={`text-xs font-bold truncate ${
                          isCurrent || isDone
                            ? "text-mv-fg"
                            : "text-mv-secondary"
                        }`}
                      >
                        {s.title}
                      </div>
                      <div
                        className={`text-[10.5px] truncate ${
                          isCurrent
                            ? "text-mv-accent-fg font-medium"
                            : isDone
                            ? "text-mv-emerald-fg"
                            : "text-mv-muted"
                        }`}
                      >
                        {s.desc}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Live Network Node Identity Glass Card */}
          <div className="rounded-xl mv-glass-recessed p-3 space-y-2.5">
            <div className="flex items-center justify-between gap-1.5">
              <span className="text-[9.5px] font-bold uppercase tracking-wider text-mv-muted truncate">
                {t.livePreviewTitle}
              </span>
              <span className="inline-flex items-center gap-1.5 text-[10px] font-semibold text-mv-emerald-fg shrink-0 whitespace-nowrap">
                <StatusDot color="emerald" pulse size="xs" />
                {t.readyOnline}
              </span>
            </div>

            <div className="flex items-center gap-2.5 min-w-0">
              <div className="w-8 h-8 rounded-xl bg-mv-panel border border-mv-subtle flex items-center justify-center text-mv-accent-fg shrink-0">
                <Monitor className="w-4 h-4" />
              </div>
              <div className="min-w-0">
                <div className="text-xs font-bold text-mv-fg truncate">
                  {deviceName.trim() || boot.defaultDeviceName}
                </div>
                <div className="text-[10px] text-mv-muted truncate">
                  {boot.osVersion}
                </div>
              </div>
            </div>

            <div className="rounded-lg px-2.5 py-1.5 bg-mv-panel/80 border border-mv-subtle flex items-center justify-between gap-2">
              <div>
                <div className="text-[9.5px] text-mv-muted">
                  {t.partnerIdLabel}
                </div>
                <div className="text-xs font-mono font-bold tracking-wider mv-text-aurora">
                  842 ••• •••
                </div>
              </div>
              <span className="font-mono text-[9.5px] px-1.5 py-0.5 rounded-full bg-mv-accent-soft text-mv-accent-fg border border-mv-accent-border">
                {t.fixedBadge}
              </span>
            </div>

            <div className="flex flex-wrap gap-1">
              <span
                className={`text-[10px] font-mono px-2 py-0.5 rounded-full border font-semibold ${
                  mode === "portable"
                    ? "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                    : "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                }`}
              >
                {mode === "portable"
                  ? "Portable"
                  : mode === "office247"
                  ? "Host 24/7"
                  : "Personal"}
              </span>
              <span className="text-[10px] font-mono px-2 py-0.5 rounded-full border border-mv-subtle bg-mv-panel text-mv-secondary font-medium">
                {preferredCodec === "DirtyTilesJpeg" ? "4:4:4 Crisp" : "H.264"}
              </span>
              {installService && mode !== "portable" ? (
                <span className="text-[10px] font-mono px-2 py-0.5 rounded-full border bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg font-semibold">
                  UAC Service
                </span>
              ) : (
                <span className="text-[10px] font-mono px-2 py-0.5 rounded-full border border-mv-subtle bg-mv-panel text-mv-muted">
                  QUIC E2EE
                </span>
              )}
            </div>
          </div>
        </aside>

        {/* Right Interactive Content Stage */}
        <main className="flex-1 flex flex-col justify-between p-5 min-w-0">
          <AnimatePresence mode="wait" initial={false}>
            {/* STEP 0: Smart Deployment Presets */}
            {step === 0 && (
              <motion.div
                key="setup-step-0"
                initial={{ opacity: 0, x: 10 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -10 }}
                transition={{ duration: 0.18, ease: MV_EASE_OUT }}
                className="flex-1 flex flex-col justify-between min-h-0"
              >
                <div className="space-y-3 overflow-y-auto pr-1">
                  <div>
                    <h1 className="text-[17px] font-bold tracking-tight text-mv-fg">
                      {t.step1Heading}
                    </h1>
                    <p className="text-xs text-mv-secondary mt-0.5">
                      {t.step1Sub}
                    </p>
                  </div>

                  {boot.existingVersion && (
                    <div className="px-3 py-2 rounded-xl border border-mv-accent-border bg-mv-accent-soft text-[11px] text-mv-fg flex items-center gap-2">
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
                          badgeClass:
                            "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg",
                          data: t.presets.personal,
                        },
                        {
                          id: "office247" as const,
                          icon: Building2,
                          badgeClass:
                            "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
                          data: t.presets.office247,
                        },
                        {
                          id: "portable" as const,
                          icon: Zap,
                          badgeClass:
                            "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg",
                          data: t.presets.portable,
                        },
                      ] as const
                    ).map((item) => {
                      const selected = mode === item.id;
                      return (
                        <AuroraCard
                          key={item.id}
                          tone={selected ? "accent" : "default"}
                          onClick={() => applyPreset(item.id)}
                          className={`w-full text-left p-3.5 rounded-2xl transition-all flex items-start gap-3 cursor-pointer ${
                            selected
                              ? "border-mv-accent-border ring-1 ring-indigo-400/40"
                              : ""
                          }`}
                        >
                          <div
                            className={`mt-0.5 w-4 h-4 rounded-full border flex items-center justify-center shrink-0 transition-all ${
                              selected
                                ? "border-indigo-300/60 bg-gradient-to-br from-indigo-500 to-sky-500 shadow-[0_0_10px_-2px_rgba(99,102,241,0.7)]"
                                : "border-mv-strong bg-mv-input"
                            }`}
                          >
                            {selected && (
                              <span className="w-1.5 h-1.5 rounded-full bg-white" />
                            )}
                          </div>

                          <div className="flex-1 min-w-0">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-xs font-bold text-mv-fg">
                                {item.data.title}
                              </span>
                              <span
                                className={`text-[10px] font-semibold px-2 py-0.5 rounded-full border ${item.badgeClass}`}
                              >
                                {item.data.badge}
                              </span>
                            </div>
                            <p className="text-[11px] text-mv-secondary mt-1 leading-relaxed">
                              {item.data.desc}
                            </p>
                            <div className="flex flex-wrap items-center gap-3 mt-2 text-[10.5px] text-mv-muted">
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
                        </AuroraCard>
                      );
                    })}
                  </div>
                </div>

                <div className="pt-3 border-t border-mv-subtle flex items-center justify-between gap-3 shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(1)}
                    className="px-3.5 py-2 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg flex items-center gap-1.5 cursor-pointer"
                  >
                    <span>{t.customizeBtn}</span>
                    <ArrowRight className="w-3.5 h-3.5" />
                  </button>

                  <div className="flex items-center gap-3">
                    <span className="hidden sm:inline font-mono text-[11px] text-mv-muted">
                      {t.sizeEstimate(reqMb)}
                    </span>
                    <button
                      type="button"
                      disabled={insufficientDisk}
                      onClick={triggerExecution}
                      className="px-4 py-2 rounded-xl mv-btn-aurora disabled:opacity-45 disabled:cursor-not-allowed text-xs font-bold flex items-center gap-2 cursor-pointer"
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
              </motion.div>
            )}

            {/* STEP 1: Personalize Workstation Identity, Theme & Codec */}
            {step === 1 && (
              <motion.div
                key="setup-step-1"
                initial={{ opacity: 0, x: 10 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -10 }}
                transition={{ duration: 0.18, ease: MV_EASE_OUT }}
                className="flex-1 flex flex-col justify-between min-h-0"
              >
                <div className="space-y-2.5 overflow-y-auto pr-1">
                  <div>
                    <div className="flex items-center gap-2">
                      <span className="font-mono text-[10px] font-bold px-2 py-0.5 rounded-full bg-mv-accent-soft border border-mv-accent-border text-mv-accent-fg">
                        {t.stepTag(2)}
                      </span>
                      <h2 className="text-[15px] font-bold text-mv-fg">
                        {t.step2Heading}
                      </h2>
                    </div>
                    <p className="text-xs text-mv-secondary mt-0.5">
                      {t.step2Sub}
                    </p>
                  </div>

                  {/* Device Name + Quick Chips */}
                  <AuroraCard className="rounded-2xl px-3.5 py-2.5 space-y-1.5">
                    <div className="flex items-center justify-between text-xs">
                      <label className="font-semibold text-mv-fg">
                        {t.deviceNameLabel}
                      </label>
                      {deviceName.trim().length > 0 && (
                        <span className="font-mono text-[10.5px] text-mv-emerald-fg">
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
                      className="w-full px-3 py-1.5 rounded-xl mv-input-glass text-xs font-mono font-semibold text-mv-fg"
                    />
                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                      {t.nameSuggestions.map((chip) => (
                        <button
                          key={chip}
                          type="button"
                          onClick={() => setDeviceName(chip)}
                          className={`text-[10.5px] px-2.5 py-0.5 rounded-lg border transition-all cursor-pointer ${
                            deviceName === chip
                              ? "mv-btn-aurora font-semibold"
                              : "bg-mv-elevated/70 border-mv-subtle text-mv-secondary hover:text-mv-fg hover:border-mv-strong"
                          }`}
                        >
                          {chip}
                        </button>
                      ))}
                      <button
                        type="button"
                        onClick={() => setDeviceName(boot.defaultDeviceName)}
                        className="text-[10.5px] px-2.5 py-0.5 rounded-lg border border-mv-subtle bg-mv-elevated/70 text-mv-secondary hover:text-mv-fg flex items-center gap-1 transition-colors cursor-pointer"
                      >
                        <RotateCcw className="w-2.5 h-2.5" />
                        <span>
                          {t.resetHostname} ({boot.defaultDeviceName})
                        </span>
                      </button>
                    </div>
                  </AuroraCard>

                  {/* Visual Theme Picker */}
                  <div className="space-y-1.5">
                    <label className="block text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                      {t.themeLabel}
                    </label>
                    <div className="grid grid-cols-2 gap-2.5">
                      {(
                        [
                          {
                            id: "dark" as const,
                            title: t.themeDarkTitle,
                            desc: t.themeDarkDesc,
                            shell:
                              "bg-gradient-to-br from-[#0b1024] via-[#090d1b] to-[#0f172a] border-indigo-400/35",
                            bar: "bg-white/12 border border-white/15",
                          },
                          {
                            id: "light" as const,
                            title: t.themeLightTitle,
                            desc: t.themeLightDesc,
                            shell:
                              "bg-gradient-to-br from-[#eef4ff] via-[#f8fafd] to-[#e0f2fe] border-indigo-300/60",
                            bar: "bg-white/85 border border-slate-200",
                          },
                        ] as const
                      ).map((opt) => {
                        const active = theme === opt.id;
                        return (
                          <AuroraCard
                            key={opt.id}
                            tone={active ? "accent" : "default"}
                            onClick={() => setTheme(opt.id)}
                            className={`p-2.5 rounded-2xl text-left cursor-pointer ${
                              active ? "ring-1 ring-indigo-400/45" : ""
                            }`}
                          >
                            <div className="flex items-center justify-between mb-1.5">
                              <span className="text-xs font-bold text-mv-fg">
                                {opt.title}
                              </span>
                              <span
                                className={`w-3.5 h-3.5 rounded-full border flex items-center justify-center ${
                                  active
                                    ? "border-indigo-300/60 bg-gradient-to-br from-indigo-500 to-sky-500"
                                    : "border-mv-strong"
                                }`}
                              >
                                {active && (
                                  <span className="w-1.5 h-1.5 rounded-full bg-white" />
                                )}
                              </span>
                            </div>
                            <div
                              className={`h-8 rounded-lg border mb-1.5 px-2 py-1.5 flex flex-col justify-between ${opt.shell}`}
                            >
                              <div className="flex items-center justify-between">
                                <span className="h-1 w-10 rounded-full bg-gradient-to-r from-indigo-400 to-sky-400" />
                                <span className="flex gap-1">
                                  <span className="w-1 h-1 rounded-full bg-slate-400/60" />
                                  <span className="w-1 h-1 rounded-full bg-slate-400/60" />
                                </span>
                              </div>
                              <div className={`h-2 w-3/4 rounded ${opt.bar}`} />
                            </div>
                            <div className="text-[10.5px] text-mv-secondary leading-snug">
                              {opt.desc}
                            </div>
                          </AuroraCard>
                        );
                      })}
                    </div>
                  </div>

                  {/* Preferred Codec */}
                  <div className="space-y-1.5">
                    <label className="block text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                      {t.codecLabel}
                    </label>
                    <div className="grid grid-cols-2 gap-2.5">
                      {(
                        [
                          {
                            id: "DirtyTilesJpeg" as const,
                            title: t.codecTilesTitle,
                            tag: t.codecTilesTag,
                            desc: t.codecTilesDesc,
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
                          <AuroraCard
                            key={c.id}
                            tone={active ? "accent" : "default"}
                            onClick={() => setPreferredCodec(c.id)}
                            className={`p-2.5 rounded-2xl text-left cursor-pointer ${
                              active ? "ring-1 ring-indigo-400/45" : ""
                            }`}
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-xs font-bold text-mv-fg">
                                {c.title}
                              </span>
                              <span className="font-mono text-[9.5px] font-semibold px-2 py-0.5 rounded-full bg-mv-emerald-soft text-mv-emerald-fg">
                                {c.tag}
                              </span>
                            </div>
                            <div className="text-[10.5px] text-mv-secondary mt-0.5 leading-snug">
                              {c.desc}
                            </div>
                          </AuroraCard>
                        );
                      })}
                    </div>
                  </div>
                </div>

                <div className="pt-3 border-t border-mv-subtle flex items-center justify-between shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(0)}
                    className="px-3.5 py-2 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg flex items-center gap-1.5 cursor-pointer"
                  >
                    <ArrowLeft className="w-3.5 h-3.5" />
                    <span>{t.backBtn}</span>
                  </button>

                  {mode === "portable" ? (
                    <button
                      type="button"
                      onClick={triggerExecution}
                      className="px-4 py-2 rounded-xl mv-btn-aurora text-xs font-bold flex items-center gap-2 cursor-pointer"
                    >
                      <span>{t.quickPortableBtn}</span>
                      <Play className="w-3 h-3 fill-current" />
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() => setStep(2)}
                      className="px-4 py-2 rounded-xl mv-btn-aurora text-xs font-bold flex items-center gap-1.5 cursor-pointer"
                    >
                      <span>{t.nextBtn}</span>
                      <ArrowRight className="w-3.5 h-3.5" />
                    </button>
                  )}
                </div>
              </motion.div>
            )}

            {/* STEP 2: System Integration & Folder */}
            {step === 2 && (
              <motion.div
                key="setup-step-2"
                initial={{ opacity: 0, x: 10 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -10 }}
                transition={{ duration: 0.18, ease: MV_EASE_OUT }}
                className="flex-1 flex flex-col justify-between min-h-0"
              >
                <div className="space-y-2.5 overflow-y-auto pr-1">
                  <div>
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <span className="font-mono text-[10px] font-bold px-2 py-0.5 rounded-full bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                          {t.stepTag(3)}
                        </span>
                        <h2 className="text-[15px] font-bold text-mv-fg">
                          {t.step3Heading}
                        </h2>
                      </div>
                    </div>
                    <p className="text-xs text-mv-secondary mt-0.5">
                      {t.step3Sub}
                    </p>
                  </div>

                  {/* Scope + Path + Disk Space Meter */}
                  <AuroraCard className="px-3.5 py-3 rounded-2xl space-y-2">
                    <SegmentedControl
                      fullWidth
                      value={scope}
                      onChange={handleScopeChange}
                      options={[
                        { value: "currentUser", label: t.scopeUser },
                        { value: "perMachine", label: t.scopeMachine },
                      ]}
                    />

                    <div className="flex items-center justify-between text-[11px]">
                      <span className="font-semibold text-mv-secondary">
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
                        className="flex-1 px-3 py-1.5 rounded-xl mv-input-glass text-xs font-mono text-mv-fg"
                      />
                      <button
                        type="button"
                        onClick={() => installerBridge.pickFolder(installDir)}
                        className="px-3 py-1.5 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg flex items-center gap-1.5 shrink-0 cursor-pointer"
                      >
                        <FolderOpen className="w-3.5 h-3.5 text-mv-accent-fg" />
                        <span>{t.browseBtn}</span>
                      </button>
                    </div>

                    <div className="h-1.5 rounded-full bg-mv-recessed overflow-hidden">
                      <div
                        className={`h-full rounded-full transition-all ${
                          insufficientDisk
                            ? "bg-mv-danger"
                            : "bg-gradient-to-r from-emerald-500 to-teal-400"
                        }`}
                        style={{ width: `${diskBarPercent}%` }}
                      />
                    </div>

                    {insufficientDisk && (
                      <div className="text-[10.5px] text-mv-danger-fg font-medium">
                        {t.insufficientDiskWarn(reqMb)}
                      </div>
                    )}
                  </AuroraCard>

                  {/* System Integration Fluent Switches */}
                  <AuroraCard
                    spotlight={false}
                    className="rounded-2xl divide-y divide-mv-subtle overflow-hidden"
                  >
                    {[
                      {
                        checked: installService,
                        onChange: setInstallService,
                        title: t.toggles.serviceTitle,
                        desc: t.toggles.serviceDesc,
                        admin: true,
                      },
                      {
                        checked: configureFirewall,
                        onChange: setConfigureFirewall,
                        title: t.toggles.firewallTitle,
                        desc: t.toggles.firewallDesc,
                        admin: true,
                      },
                      {
                        checked: launchAtStartup,
                        onChange: setLaunchAtStartup,
                        title: t.toggles.startupTitle,
                        desc: t.toggles.startupDesc,
                        admin: false,
                      },
                    ].map((item) => (
                      <div
                        key={item.title}
                        onClick={() => item.onChange(!item.checked)}
                        className="px-3.5 py-2.5 flex items-center justify-between gap-3 cursor-pointer hover:bg-mv-hover/45 transition-colors"
                      >
                        <div className="min-w-0">
                          <div className="text-xs font-semibold text-mv-fg flex flex-wrap items-center gap-1.5">
                            <span>{item.title}</span>
                            {item.admin && (
                              <span className="font-mono text-[9.5px] px-1.5 py-0.5 rounded-full bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg font-semibold inline-flex items-center gap-0.5">
                                <Shield className="w-2.5 h-2.5" />
                                {t.adminBadge}
                              </span>
                            )}
                          </div>
                          <div className="text-[10.5px] text-mv-secondary mt-0.5">
                            {item.desc}
                          </div>
                        </div>
                        <ToggleSwitch
                          size="sm"
                          checked={item.checked}
                          onChange={item.onChange}
                        />
                      </div>
                    ))}

                    <div className="px-3.5 py-2.5 flex flex-wrap items-center gap-5">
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
                  </AuroraCard>

                  <div
                    className={`text-[11px] flex items-center gap-1.5 font-medium ${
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

                <div className="pt-3 border-t border-mv-subtle flex items-center justify-between shrink-0">
                  <button
                    type="button"
                    onClick={() => setStep(1)}
                    className="px-3.5 py-2 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg flex items-center gap-1.5 cursor-pointer"
                  >
                    <ArrowLeft className="w-3.5 h-3.5" />
                    <span>{t.backBtn}</span>
                  </button>

                  <button
                    type="button"
                    disabled={insufficientDisk}
                    onClick={triggerExecution}
                    className="px-5 py-2 rounded-xl mv-btn-aurora disabled:opacity-45 disabled:cursor-not-allowed text-xs font-bold flex items-center gap-2 cursor-pointer"
                  >
                    {requiresAdmin && <Shield className="w-3.5 h-3.5" />}
                    <span>{t.installNowBtn}</span>
                    <Play className="w-3 h-3 fill-current" />
                  </button>
                </div>
              </motion.div>
            )}

            {/* STEP 3: Execution Progress & Personalized Ready Screen */}
            {step === 3 && (
              <motion.div
                key="setup-step-3"
                initial={{ opacity: 0, x: 10 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0, x: -10 }}
                transition={{ duration: 0.18, ease: MV_EASE_OUT }}
                className="flex-1 flex flex-col justify-between min-h-0"
              >
                <div className="space-y-4 my-auto">
                  {installing && (
                    <AuroraCard tone="accent" className="rounded-2xl p-6 space-y-4">
                      <div className="flex items-center gap-3">
                        <BrandMark size="md" />
                        <div>
                          <h2 className="text-sm font-bold text-mv-fg">
                            {mode === "portable"
                              ? t.step4PortableHeading
                              : t.step4InstallingHeading}
                          </h2>
                          <p className="text-xs text-mv-secondary mt-0.5">
                            {lang === "vi" ? progressMsg.vi : progressMsg.en}
                          </p>
                        </div>
                      </div>

                      <div className="space-y-1.5">
                        <div className="h-2 rounded-full bg-mv-recessed border border-mv-subtle overflow-hidden">
                          <div
                            className="h-full mv-progress-bar rounded-full transition-all duration-300"
                            style={{ width: `${progressPct}%` }}
                          />
                        </div>
                        <div className="flex items-center justify-between text-[11px] font-mono text-mv-secondary tabular-nums">
                          <span>Zlib Payload Stream</span>
                          <span className="text-mv-accent-fg font-bold">
                            {progressPct}%
                          </span>
                        </div>
                      </div>
                    </AuroraCard>
                  )}

                  {errorMsg && !installing && (
                    <div className="p-4 rounded-2xl border border-mv-danger-border bg-mv-danger-soft space-y-2">
                      <div className="text-sm font-bold text-mv-danger-fg">
                        {lang === "vi"
                          ? "Không thể hoàn tất cài đặt"
                          : "Setup encountered an issue"}
                      </div>
                      <p className="text-xs text-mv-fg break-words">
                        {errorMsg}
                      </p>
                    </div>
                  )}

                  {completedSummary && !installing && (
                    <div className="space-y-4">
                      <div className="flex items-center gap-3">
                        <div className="w-10 h-10 rounded-2xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center text-mv-emerald-fg shrink-0 shadow-[0_0_20px_-6px_rgba(16,185,129,0.6)]">
                          <CheckCircle2 className="w-5 h-5" />
                        </div>
                        <div>
                          <h2 className="text-[15px] font-bold text-mv-fg">
                            {completedSummary.portable
                              ? t.step4PortableReadyHeading
                              : t.step4ReadyHeading}
                          </h2>
                          <p className="text-xs text-mv-secondary">
                            {t.step4ReadySub}
                          </p>
                        </div>
                      </div>

                      <AuroraCard
                        tone="emerald"
                        className="rounded-2xl p-4 grid grid-cols-2 gap-3 text-xs"
                      >
                        <div>
                          <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                            {t.summaryLabels.device}
                          </div>
                          <div className="font-bold text-mv-fg mt-0.5 truncate">
                            {deviceName}
                          </div>
                        </div>
                        <div>
                          <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                            {t.summaryLabels.appearance}
                          </div>
                          <div className="font-bold text-mv-fg mt-0.5">
                            {theme === "dark" ? "Aurora Dark" : "Frosted Light"}{" "}
                            • {lang.toUpperCase()}
                          </div>
                        </div>
                        <div className="col-span-2 pt-2 border-t border-mv-subtle">
                          <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                            {t.summaryLabels.location}
                          </div>
                          <div className="font-mono text-[11px] text-mv-secondary mt-0.5 truncate">
                            {completedSummary.installDir}
                          </div>
                        </div>
                        <div className="col-span-2 flex flex-wrap gap-1.5 pt-1">
                          <span className="px-2.5 py-0.5 rounded-full border text-[10px] font-mono font-semibold bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg">
                            {preferredCodec === "DirtyTilesJpeg"
                              ? "4:4:4 Crisp Tiles"
                              : "H.264 Low-Latency"}
                          </span>
                          {completedSummary.serviceInstalled && (
                            <span className="px-2.5 py-0.5 rounded-full border text-[10px] font-mono font-semibold bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg">
                              MinViewerService Active
                            </span>
                          )}
                          {completedSummary.firewallConfigured && (
                            <span className="px-2.5 py-0.5 rounded-full border text-[10px] font-mono font-semibold bg-mv-elevated border-mv-subtle text-mv-secondary">
                              Firewall UDP/QUIC Ready
                            </span>
                          )}
                        </div>
                      </AuroraCard>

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

                <div className="pt-3 border-t border-mv-subtle flex items-center justify-between gap-2.5 shrink-0">
                  <span className="font-mono text-[10.5px] text-mv-muted flex items-center gap-1.5">
                    <ShieldCheck className="w-3.5 h-3.5 text-mv-emerald-fg" />
                    Ed25519 • QUIC TLS 1.3
                  </span>

                  <div>
                    {errorMsg && !installing && (
                      <button
                        type="button"
                        onClick={() => setStep(mode === "portable" ? 1 : 2)}
                        className="px-4 py-2 rounded-xl mv-btn-glass text-mv-fg text-xs font-semibold cursor-pointer"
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
                        className="px-5 py-2 rounded-xl mv-btn-aurora text-xs font-bold flex items-center gap-2 cursor-pointer"
                      >
                        <span>
                          {launchOnExit ? t.finishAndLaunchBtn : t.closeBtn}
                        </span>
                        <Play className="w-3 h-3 fill-current" />
                      </button>
                    )}
                  </div>
                </div>
              </motion.div>
            )}
          </AnimatePresence>
        </main>
      </div>
    </div>
  );
};
