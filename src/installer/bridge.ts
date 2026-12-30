import type { InstallerLang } from "./i18n";
import type { PerformanceMode } from "../types/protocol";

export type SetupPresetMode = "personal" | "office247" | "portable";
export type InstallScope = "currentUser" | "perMachine";
export type PreferredCodecChoice =
  | "DirtyTilesJpeg"
  | "DirtyTilesLz4"
  | "H264AnnexB";

export interface BootEnvironmentInfo {
  appMode: "setup" | "uninstall";
  version: string;
  defaultDeviceName: string;
  osVersion: string;
  osLang: InstallerLang;
  isElevated: boolean;
  userInstallDir: string;
  machineInstallDir: string;
  existingInstallDir: string | null;
  existingVersion: string | null;
  existingScope?: InstallScope | null;
  existingSettings: {
    deviceName?: string;
    theme?: "dark" | "light";
    language?: InstallerLang;
    preferredCodec?: PreferredCodecChoice;
    performanceMode?: PerformanceMode;
  } | null;
  serviceState: "Running" | "Stopped" | "NotInstalled";
  firewallConfigured?: boolean;
  autostartEnabled?: boolean;
  freeSpaceBytes: number;
  estimatedRequiredBytes: number;
}

export interface SetupPlanPayload {
  mode: SetupPresetMode;
  installDir: string;
  scope: InstallScope;
  deviceName: string;
  theme: "dark" | "light";
  language: InstallerLang;
  preferredCodec: PreferredCodecChoice;
  performanceMode?: PerformanceMode;
  installService: boolean;
  configureFirewall: boolean;
  launchAtStartup: boolean;
  createDesktopShortcut: boolean;
  createStartMenuShortcut: boolean;
}

export interface ExecutionSummary {
  exePath: string;
  installDir: string;
  portable: boolean;
  portableDataDir?: string | null;
  serviceInstalled: boolean;
  firewallConfigured: boolean;
}

export type HostEvent =
  | {
      event: "folderPicked";
      path: string;
      freeSpaceBytes: number;
    }
  | {
      event: "diskSpaceUpdated";
      path: string;
      freeSpaceBytes: number;
    }
  | {
      event: "progress";
      stepIndex: number;
      percent: number;
      messageVi: string;
      messageEn: string;
    }
  | {
      event: "completed";
      summary: ExecutionSummary;
    }
  | {
      event: "maintenanceCompleted";
      action: "repair" | "uninstall";
      exePath?: string | null;
    }
  | {
      event: "error";
      message: string;
    };

declare global {
  interface Window {
    __MV_INSTALLER_BOOT__?: BootEnvironmentInfo;
    __MV_INSTALLER_BACKDROP__?: string;
    __mvDispatch?: (ev: HostEvent) => void;
    ipc?: {
      postMessage: (msg: string) => void;
    };
  }
}

type Listener = (ev: HostEvent) => void;
const listeners = new Set<Listener>();

window.__mvDispatch = (ev: HostEvent) => {
  listeners.forEach((fn) => fn(ev));
};

function sendIpc(payload: Record<string, unknown>): boolean {
  if (window.ipc && typeof window.ipc.postMessage === "function") {
    window.ipc.postMessage(JSON.stringify(payload));
    return true;
  }
  return false;
}

export function getBootInfo(): BootEnvironmentInfo {
  if (window.__MV_INSTALLER_BOOT__) {
    return window.__MV_INSTALLER_BOOT__;
  }
  const params = new URLSearchParams(window.location.search);
  const modeParam = params.get("mode") === "uninstall" ? "uninstall" : "setup";
  return {
    appMode: modeParam,
    version: typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.6.1",
    defaultDeviceName: "DESKTOP-MINVIEWER",
    osVersion: "Windows 11 (24H2)",
    osLang: "vi",
    isElevated: false,
    userInstallDir: "C:\\Users\\User\\AppData\\Local\\Programs\\MinViewer",
    machineInstallDir: "C:\\Program Files\\MinViewer",
    existingInstallDir:
      modeParam === "uninstall"
        ? "C:\\Users\\User\\AppData\\Local\\Programs\\MinViewer"
        : null,
    existingVersion: modeParam === "uninstall" ? "0.2.1" : null,
    existingScope: modeParam === "uninstall" ? "currentUser" : null,
    existingSettings: null,
    serviceState: modeParam === "uninstall" ? "Running" : "NotInstalled",
    firewallConfigured: false,
    autostartEnabled: false,
    freeSpaceBytes: 128 * 1024 * 1024 * 1024,
    estimatedRequiredBytes: 28 * 1024 * 1024,
  };
}

export function getNativeBackdrop(): string {
  return window.__MV_INSTALLER_BACKDROP__ || "fallback";
}

export const installerBridge = {
  subscribe(fn: Listener): () => void {
    listeners.add(fn);
    return () => {
      listeners.delete(fn);
    };
  },

  setTheme(dark: boolean) {
    sendIpc({ type: "setTheme", dark });
  },

  dragWindow() {
    sendIpc({ type: "windowDrag" });
  },

  minimizeWindow() {
    sendIpc({ type: "windowMinimize" });
  },

  closeWindow() {
    if (!sendIpc({ type: "windowClose" })) {
      window.close();
    }
  },

  pickFolder(currentDir: string) {
    if (!sendIpc({ type: "pickFolder", currentDir })) {
      window.__mvDispatch?.({
        event: "folderPicked",
        path: currentDir,
        freeSpaceBytes: 128 * 1024 * 1024 * 1024,
      });
    }
  },

  queryDiskSpace(path: string) {
    sendIpc({ type: "queryDiskSpace", path });
  },

  startSetup(plan: SetupPlanPayload) {
    if (sendIpc({ type: "startSetup", plan })) {
      return;
    }
    // Browser preview simulation fallback
    const steps = [
      [18, "Kiểm tra môi trường & phiên bản cũ...", "Checking environment & existing install..."],
      [48, "Giải nén tệp thực thi MinViewer...", "Extracting MinViewer core binary..."],
      [74, "Khởi tạo hồ sơ cá nhân hóa settings.json...", "Writing personalized settings.json..."],
      [92, "Đăng ký tích hợp hệ thống & lối tắt...", "Registering shortcuts & system hooks..."],
      [100, "Hoàn tất thiết lập!", "Setup completed!"],
    ] as const;
    steps.forEach(([pct, vi, en], idx) => {
      window.setTimeout(() => {
        window.__mvDispatch?.({
          event: "progress",
          stepIndex: idx,
          percent: pct,
          messageVi: vi,
          messageEn: en,
        });
        if (idx === steps.length - 1) {
          window.setTimeout(() => {
            window.__mvDispatch?.({
              event: "completed",
              summary: {
                exePath: `${plan.installDir}\\minviewer.exe`,
                installDir: plan.installDir,
                portable: plan.mode === "portable",
                portableDataDir: null,
                serviceInstalled: plan.installService,
                firewallConfigured: plan.configureFirewall,
              },
            });
          }, 250);
        }
      }, (idx + 1) * 320);
    });
  },

  launchInstalledApp(
    exePath: string,
    portable: boolean,
    portableDataDir?: string | null
  ) {
    sendIpc({
      type: "launchInstalledApp",
      exePath,
      portable,
      portableDataDir: portableDataDir ?? null,
    });
  },

  startRepair(installService: boolean, configureFirewall: boolean) {
    if (sendIpc({ type: "startRepair", installService, configureFirewall })) {
      return;
    }
    window.setTimeout(() => {
      window.__mvDispatch?.({
        event: "progress",
        stepIndex: 1,
        percent: 65,
        messageVi: "Đang khôi phục lối tắt & quy tắc kết nối P2P...",
        messageEn: "Restoring shortcuts & P2P rules...",
      });
    }, 280);
    window.setTimeout(() => {
      window.__mvDispatch?.({
        event: "maintenanceCompleted",
        action: "repair",
        exePath: "C:\\Program Files\\MinViewer\\minviewer.exe",
      });
    }, 750);
  },

  startUninstall(removeUserData: boolean) {
    if (sendIpc({ type: "startUninstall", removeUserData })) {
      return;
    }
    window.setTimeout(() => {
      window.__mvDispatch?.({
        event: "progress",
        stepIndex: 1,
        percent: 60,
        messageVi: "Đang gỡ dịch vụ nền và dọn tệp cài đặt...",
        messageEn: "Removing background service and program files...",
      });
    }, 300);
    window.setTimeout(() => {
      window.__mvDispatch?.({
        event: "maintenanceCompleted",
        action: "uninstall",
        exePath: null,
      });
    }, 800);
  },
};
