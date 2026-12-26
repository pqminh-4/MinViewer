import React, { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { AnimatePresence, motion } from "motion/react";
import {
  AlertCircle,
  ArrowRight,
  ArrowUp,
  Ban,
  CheckCircle2,
  Download,
  File,
  Folder,
  FolderPlus,
  HardDrive,
  Pencil,
  RefreshCw,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import { isTauriRuntime, mvApi } from "../../lib/tauriBridge";
import type {
  DirectoryListingDto,
  FileTransferProgressEvent,
  RemoteFileEntry,
} from "../../types/protocol";
import { MV_TRANSITION_MODAL, StatusDot, StudioBadge } from "../ui/Primitives";

interface Props {
  open: boolean;
  sessionId: string;
  remoteHostname: string;
  language?: AppLang;
  onClose: () => void;
}

const DRAG_MIME = "application/x-mv-transfer";

interface DragTransferPayload {
  side: "local" | "remote";
  entry: RemoteFileEntry;
}

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(
    units.length - 1,
    Math.floor(Math.log(bytes) / Math.log(1024))
  );
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 10 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

function joinFsPath(base: string, leaf: string): string {
  const trimmed = base.trim();
  if (!trimmed) return leaf;
  const sep = trimmed.includes("/") && !trimmed.includes("\\") ? "/" : "\\";
  return trimmed.endsWith("\\") || trimmed.endsWith("/")
    ? `${trimmed}${leaf}`
    : `${trimmed}${sep}${leaf}`;
}

function replaceLeafName(fullPath: string, newLeaf: string): string {
  const clean = fullPath.replace(/[\\/]+$/, "");
  const lastSep = Math.max(clean.lastIndexOf("\\"), clean.lastIndexOf("/"));
  if (lastSep < 0) return newLeaf;
  return `${clean.slice(0, lastSep + 1)}${newLeaf}`;
}

export const FileTransferDrawer: React.FC<Props> = ({
  open,
  sessionId,
  remoteHostname,
  language = "vi",
  onClose,
}) => {
  const t = APP_TEXT[language].fileDrawer;

  const [localDir, setLocalDir] = useState<DirectoryListingDto>({
    current_path: "",
    parent_path: null,
    entries: [],
  });
  const [remoteDir, setRemoteDir] = useState<DirectoryListingDto>({
    current_path: "",
    parent_path: null,
    entries: [],
  });
  const [selectedLocal, setSelectedLocal] = useState<RemoteFileEntry | null>(
    null
  );
  const [selectedRemote, setSelectedRemote] = useState<RemoteFileEntry | null>(
    null
  );
  const [transfers, setTransfers] = useState<FileTransferProgressEvent[]>([]);
  const [activePaths, setActivePaths] = useState<Record<string, boolean>>({});
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loadingRemote, setLoadingRemote] = useState(false);
  const [dropHighlight, setDropHighlight] = useState<"local" | "remote" | null>(
    null
  );

  const localDirRef = useRef(localDir.current_path);
  const remoteDirRef = useRef(remoteDir.current_path);
  localDirRef.current = localDir.current_path;
  remoteDirRef.current = remoteDir.current_path;

  const loadLocal = useCallback(async (path: string) => {
    try {
      const res = await mvApi.listLocalDir(path);
      setLocalDir(res);
      setSelectedLocal(null);
    } catch (e) {
      setErrorMsg(String(e));
    }
  }, []);

  const loadRemote = useCallback(
    async (path: string) => {
      setLoadingRemote(true);
      try {
        const res = await mvApi.listRemoteDir(sessionId, path);
        setRemoteDir(res);
        setSelectedRemote(null);
        setErrorMsg(null);
      } catch (e) {
        setErrorMsg(String(e));
      } finally {
        setLoadingRemote(false);
      }
    },
    [sessionId]
  );

  const uploadEntry = useCallback(
    async (entryPath: string, isDir: boolean, targetRemoteDir: string) => {
      const key = `up:${entryPath}`;
      setActivePaths((prev) => {
        if (prev[key]) return prev;
        return { ...prev, [key]: true };
      });
      setErrorMsg(null);
      try {
        if (isDir) {
          await mvApi.uploadPathToRemote(sessionId, entryPath, targetRemoteDir);
        } else {
          await mvApi.uploadFileToRemote(sessionId, entryPath, targetRemoteDir);
        }
        await loadRemote(targetRemoteDir);
      } catch (e) {
        setErrorMsg(String(e));
      } finally {
        setActivePaths((prev) => {
          const next = { ...prev };
          delete next[key];
          return next;
        });
      }
    },
    [sessionId, loadRemote]
  );

  const downloadEntry = useCallback(
    async (entryPath: string, isDir: boolean, targetLocalDir: string) => {
      const key = `dl:${entryPath}`;
      setActivePaths((prev) => {
        if (prev[key]) return prev;
        return { ...prev, [key]: true };
      });
      setErrorMsg(null);
      try {
        if (isDir) {
          await mvApi.downloadDirFromRemote(
            sessionId,
            entryPath,
            targetLocalDir
          );
        } else {
          await mvApi.downloadFileFromRemote(
            sessionId,
            entryPath,
            targetLocalDir
          );
        }
        await loadLocal(targetLocalDir);
      } catch (e) {
        setErrorMsg(String(e));
      } finally {
        setActivePaths((prev) => {
          const next = { ...prev };
          delete next[key];
          return next;
        });
      }
    },
    [sessionId, loadLocal]
  );

  useEffect(() => {
    if (!open) return;
    void loadLocal(localDirRef.current);
    void loadRemote(remoteDirRef.current);

    const unsub = mvApi.subscribeEvent<FileTransferProgressEvent>(
      "transfer:progress",
      (ev) => {
        if (ev.session_id !== sessionId) return;
        setTransfers((prev) => {
          const idx = prev.findIndex((p) => p.transfer_id === ev.transfer_id);
          if (idx >= 0) {
            const copy = [...prev];
            copy[idx] = ev;
            return copy;
          }
          return [ev, ...prev].slice(0, 16);
        });
      }
    );

    // Kéo-thả trực tiếp tệp/thư mục từ Windows Explorer vào Trình Quản lý Tệp (Tauri v2 native drag-drop)
    let disposed = false;
    let unlistenOsDrop: (() => void) | null = null;
    if (isTauriRuntime()) {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (disposed) return;
          const p = event.payload;
          if (p.type === "enter" || p.type === "over") {
            setDropHighlight("remote");
          } else if (p.type === "leave") {
            setDropHighlight(null);
          } else if (p.type === "drop") {
            setDropHighlight(null);
            const targetDir = remoteDirRef.current;
            void (async () => {
              for (const localFsPath of p.paths) {
                try {
                  await mvApi.uploadPathToRemote(
                    sessionId,
                    localFsPath,
                    targetDir
                  );
                } catch (err) {
                  setErrorMsg(String(err));
                }
              }
              await loadRemote(targetDir);
            })();
          }
        })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlistenOsDrop = fn;
          }
        })
        .catch(() => {});
    }

    return () => {
      disposed = true;
      unsub();
      unlistenOsDrop?.();
      setDropHighlight(null);
    };
  }, [open, sessionId, loadLocal, loadRemote]);

  const isLocalSelectedBusy = Boolean(
    selectedLocal && activePaths[`up:${selectedLocal.full_path}`]
  );
  const isRemoteSelectedBusy = Boolean(
    selectedRemote && activePaths[`dl:${selectedRemote.full_path}`]
  );

  const handleUploadSelected = async () => {
    if (!selectedLocal || selectedLocal.is_drive_root || isLocalSelectedBusy) {
      return;
    }
    await uploadEntry(
      selectedLocal.full_path,
      selectedLocal.is_dir,
      remoteDir.current_path
    );
  };

  const handleDownloadSelected = async () => {
    if (
      !selectedRemote ||
      selectedRemote.is_drive_root ||
      isRemoteSelectedBusy
    ) {
      return;
    }
    await downloadEntry(
      selectedRemote.full_path,
      selectedRemote.is_dir,
      localDir.current_path
    );
  };

  const handleCreateRemoteFolder = async () => {
    const rawName = window.prompt(t.promptNewFolder);
    const folderName = rawName?.trim() ?? "";
    if (!folderName) return;
    if (
      folderName === "." ||
      folderName === ".." ||
      /[<>:"/\\|?*]/.test(folderName)
    ) {
      setErrorMsg(t.errInvalidName);
      return;
    }
    try {
      await mvApi.createRemoteDir(
        sessionId,
        joinFsPath(remoteDir.current_path, folderName)
      );
      await loadRemote(remoteDir.current_path);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleRenameRemote = async () => {
    if (!selectedRemote || selectedRemote.is_drive_root) return;
    const rawName = window.prompt(
      t.promptRename(selectedRemote.name),
      selectedRemote.name
    );
    const nextName = rawName?.trim() ?? "";
    if (!nextName || nextName === selectedRemote.name) return;
    if (
      nextName === "." ||
      nextName === ".." ||
      /[<>:"/\\|?*]/.test(nextName)
    ) {
      setErrorMsg(t.errInvalidName);
      return;
    }
    const newPath = replaceLeafName(selectedRemote.full_path, nextName);
    try {
      await mvApi.renameRemoteEntry(
        sessionId,
        selectedRemote.full_path,
        newPath
      );
      await loadRemote(remoteDir.current_path);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleDeleteRemote = async () => {
    if (!selectedRemote || selectedRemote.is_drive_root) return;
    const ok = window.confirm(
      t.confirmDelete(selectedRemote.name, remoteHostname)
    );
    if (!ok) return;
    try {
      await mvApi.deleteRemoteEntry(sessionId, selectedRemote.full_path);
      await loadRemote(remoteDir.current_path);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const renderPane = (
    side: "local" | "remote",
    dotColor: "accent" | "emerald",
    title: string,
    fallbackPath: string,
    listing: DirectoryListingDto,
    selected: RemoteFileEntry | null,
    onSelect: (e: RemoteFileEntry) => void,
    onNavigate: (path: string) => void,
    extraActions?: React.ReactNode
  ) => {
    const isDropTarget = dropHighlight === side;
    return (
      <div
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes(DRAG_MIME)) {
            e.preventDefault();
            setDropHighlight(side);
          }
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
            setDropHighlight((cur) => (cur === side ? null : cur));
          }
        }}
        onDrop={(e) => {
          e.preventDefault();
          setDropHighlight(null);
          const raw = e.dataTransfer.getData(DRAG_MIME);
          if (!raw) return;
          try {
            const payload = JSON.parse(raw) as DragTransferPayload;
            if (payload.side === "local" && side === "remote") {
              void uploadEntry(
                payload.entry.full_path,
                payload.entry.is_dir,
                remoteDir.current_path
              );
            } else if (payload.side === "remote" && side === "local") {
              void downloadEntry(
                payload.entry.full_path,
                payload.entry.is_dir,
                localDir.current_path
              );
            }
          } catch {
            // ignore malformed drag payload
          }
        }}
        className={`relative flex-1 flex flex-col min-w-0 bg-mv-panel border rounded-xl overflow-hidden ${
          isDropTarget
            ? side === "remote"
              ? "border-mv-accent ring-2 ring-mv-accent/35"
              : "border-mv-emerald ring-2 ring-mv-emerald/35"
            : "border-mv-subtle"
        }`}
      >
        <div className="px-3.5 py-2.5 bg-mv-elevated border-b border-mv-subtle space-y-2">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <StatusDot color={dotColor} size="sm" />
              <span className="text-[12.5px] font-semibold text-mv-fg truncate">
                {title}
              </span>
            </div>
            <div className="flex items-center gap-0.5 shrink-0">
              <button
                type="button"
                disabled={listing.parent_path === null}
                onClick={() => {
                  if (listing.parent_path !== null)
                    onNavigate(listing.parent_path);
                }}
                className="p-1 rounded-md hover:bg-mv-hover disabled:opacity-35 text-mv-secondary hover:text-mv-fg cursor-pointer"
                title={t.upFolder}
              >
                <ArrowUp className="w-3.5 h-3.5" />
              </button>
              <button
                type="button"
                onClick={() => onNavigate(listing.current_path)}
                className="p-1 rounded-md hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                title={t.refresh}
              >
                <RefreshCw className="w-3.5 h-3.5" />
              </button>
              {extraActions}
            </div>
          </div>

          <div className="px-2.5 py-1.5 rounded-lg mv-surface-recessed font-mono text-[11px] text-mv-secondary truncate">
            {listing.current_path || fallbackPath}
          </div>
        </div>

        <div className="px-3.5 py-1.5 bg-mv-recessed border-b border-mv-subtle flex items-center justify-between text-[11px] font-semibold text-mv-muted">
          <span>{t.colName}</span>
          <span>{t.colSize}</span>
        </div>

        <div className="flex-1 overflow-y-auto divide-y divide-mv-subtle">
          {listing.entries.length === 0 ? (
            <div className="p-6 text-center text-[12.5px] text-mv-muted">
              {t.emptyDir}
            </div>
          ) : (
            listing.entries.map((entry) => {
              const isSel = selected?.full_path === entry.full_path;
              return (
                <div
                  key={entry.full_path}
                  draggable={!entry.is_drive_root}
                  onDragStart={(e) => {
                    if (entry.is_drive_root) return;
                    const payload: DragTransferPayload = { side, entry };
                    e.dataTransfer.setData(DRAG_MIME, JSON.stringify(payload));
                    e.dataTransfer.effectAllowed = "copy";
                  }}
                  onClick={() => onSelect(entry)}
                  onDoubleClick={() => {
                    if (entry.is_dir) onNavigate(entry.full_path);
                  }}
                  className={`px-3.5 py-2 flex items-center justify-between gap-2 text-[12.5px] cursor-pointer transition-colors ${
                    isSel
                      ? "bg-mv-accent-soft text-mv-accent-fg font-medium border-l-2 border-l-mv-accent"
                      : "hover:bg-mv-hover text-mv-fg"
                  }`}
                >
                  <div className="flex items-center gap-2 min-w-0">
                    {entry.is_drive_root ? (
                      <HardDrive className="w-3.5 h-3.5 text-mv-accent-fg shrink-0" />
                    ) : entry.is_dir ? (
                      <Folder className="w-3.5 h-3.5 text-mv-amber-fg shrink-0" />
                    ) : (
                      <File className="w-3.5 h-3.5 text-mv-secondary shrink-0" />
                    )}
                    <span className="truncate">{entry.name}</span>
                  </div>
                  <span className="text-[11px] font-mono text-mv-muted tabular-nums shrink-0">
                    {entry.is_dir ? "<DIR>" : formatBytes(entry.size_bytes)}
                  </span>
                </div>
              );
            })
          )}
        </div>

        {isDropTarget && (
          <div className="pointer-events-none absolute inset-0 bg-mv-canvas/85 flex flex-col items-center justify-center gap-2 border-2 border-dashed border-mv-accent rounded-xl">
            {side === "remote" ? (
              <Upload className="w-6 h-6 text-mv-accent-fg" />
            ) : (
              <Download className="w-6 h-6 text-mv-emerald-fg" />
            )}
            <span className="text-[12.5px] font-semibold text-mv-fg text-center px-4">
              {side === "remote" ? t.dropToUpload : t.dropToDownload}
            </span>
          </div>
        )}
      </div>
    );
  };

  const runningCount = transfers.filter((tr) => tr.status === "running").length;

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="file-transfer-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.14 }}
          className="fixed inset-0 z-40 mv-modal-backdrop flex items-center justify-center p-4"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.98, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.98 }}
            transition={MV_TRANSITION_MODAL}
            className="w-full max-w-5xl h-[84vh] rounded-xl mv-surface-floating flex flex-col overflow-hidden"
          >
            {/* Header */}
            <div className="px-4 py-3 bg-mv-elevated border-b border-mv-subtle flex items-center justify-between">
              <div className="flex items-center gap-2.5">
                <StatusDot color="accent" size="sm" />
                <h3 className="text-[13.5px] font-semibold text-mv-fg">
                  {t.title}
                </h3>
                <StudioBadge tone="emerald" mono>
                  BLAKE3 Verified
                </StudioBadge>
              </div>
              <button
                type="button"
                onClick={onClose}
                className="p-1.5 rounded-lg text-mv-secondary hover:text-white hover:bg-mv-danger transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            {errorMsg && (
              <div className="mx-4 mt-3 px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg flex items-center justify-between gap-2">
                <span>{errorMsg}</span>
                <button
                  type="button"
                  onClick={() => setErrorMsg(null)}
                  className="hover:opacity-75 cursor-pointer"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            )}

            {/* Command Bar */}
            <div className="px-4 py-2.5 bg-mv-panel border-b border-mv-subtle flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={
                    !selectedLocal ||
                    selectedLocal.is_drive_root ||
                    isLocalSelectedBusy
                  }
                  onClick={() => void handleUploadSelected()}
                  className="px-3.5 py-1.5 rounded-lg mv-btn-primary disabled:opacity-35 text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
                  title={
                    remoteDir.current_path === ""
                      ? t.defaultUploadTooltip
                      : t.uploadToTooltip(remoteDir.current_path)
                  }
                >
                  <ArrowRight className="w-3.5 h-3.5" />
                  <span>
                    {isLocalSelectedBusy
                      ? t.sending
                      : selectedLocal?.is_dir
                      ? t.sendFolder
                      : t.sendSelected}
                    {selectedLocal && !selectedLocal.is_drive_root
                      ? ` (${selectedLocal.name})`
                      : ""}
                  </span>
                </button>

                <button
                  type="button"
                  disabled={
                    !selectedRemote ||
                    selectedRemote.is_drive_root ||
                    isRemoteSelectedBusy
                  }
                  onClick={() => void handleDownloadSelected()}
                  className="px-3.5 py-1.5 rounded-lg bg-mv-emerald hover:brightness-105 disabled:opacity-35 text-[12px] font-medium text-white flex items-center gap-1.5 transition-colors cursor-pointer"
                  title={
                    localDir.current_path === ""
                      ? t.defaultDownloadTooltip
                      : t.downloadToTooltip(localDir.current_path)
                  }
                >
                  <Download className="w-3.5 h-3.5" />
                  <span>
                    {isRemoteSelectedBusy
                      ? t.downloading
                      : selectedRemote?.is_dir
                      ? t.downloadFolder
                      : t.downloadSelected}
                    {selectedRemote && !selectedRemote.is_drive_root
                      ? ` (${selectedRemote.name})`
                      : ""}
                  </span>
                </button>
              </div>

              <div className="text-[11.5px] font-mono text-mv-muted">
                {loadingRemote ? (
                  <span className="text-mv-accent-fg">{t.syncingRemote}</span>
                ) : (
                  <span>{t.hintBar}</span>
                )}
              </div>
            </div>

            {/* Dual Panes */}
            <div className="flex-1 min-h-0 p-4 flex flex-col md:flex-row gap-3.5 bg-mv-canvas">
              {renderPane(
                "local",
                "accent",
                t.localTitle,
                t.localFallback,
                localDir,
                selectedLocal,
                setSelectedLocal,
                (p) => void loadLocal(p)
              )}

              {renderPane(
                "remote",
                "emerald",
                t.remoteTitle(remoteHostname),
                t.remoteFallback,
                remoteDir,
                selectedRemote,
                setSelectedRemote,
                (p) => void loadRemote(p),
                <>
                  {remoteDir.current_path !== "" && (
                    <button
                      type="button"
                      onClick={() => void handleCreateRemoteFolder()}
                      className="p-1 rounded-md hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                      title={t.newFolder}
                    >
                      <FolderPlus className="w-3.5 h-3.5" />
                    </button>
                  )}
                  {selectedRemote && !selectedRemote.is_drive_root && (
                    <>
                      <button
                        type="button"
                        onClick={() => void handleRenameRemote()}
                        className="p-1 rounded-md hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                        title={t.renameEntry}
                      >
                        <Pencil className="w-3.5 h-3.5" />
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleDeleteRemote()}
                        className="p-1 rounded-md hover:bg-mv-danger-soft text-mv-danger-fg cursor-pointer"
                        title={t.deleteEntry}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </>
                  )}
                </>
              )}
            </div>

            {/* Transfer Queue Footer */}
            {transfers.length > 0 && (
              <div className="px-4 py-3 border-t border-mv-subtle bg-mv-panel max-h-40 overflow-y-auto space-y-2">
                <div className="flex items-center justify-between text-[11px] font-semibold text-mv-secondary">
                  <span className="flex items-center gap-1.5">
                    <StatusDot color="accent" size="xs" />
                    {t.queueHeader(transfers.length, runningCount)}
                  </span>
                  <span className="font-mono text-mv-muted">QUIC Parallel</span>
                </div>

                {transfers.map((tr) => {
                  const pct =
                    tr.total_bytes > 0
                      ? Math.min(
                          100,
                          Math.round(
                            (tr.transferred_bytes * 100) / tr.total_bytes
                          )
                        )
                      : 100;
                  return (
                    <div
                      key={tr.transfer_id}
                      className="mv-surface-recessed rounded-lg px-3 py-2 space-y-1.5 text-[12px]"
                    >
                      <div className="flex items-center justify-between gap-3">
                        <div className="flex items-center gap-2 min-w-0">
                          <StudioBadge
                            mono
                            tone={
                              tr.status === "completed"
                                ? "emerald"
                                : tr.direction === "upload"
                                ? "accent"
                                : "emerald"
                            }
                          >
                            {tr.status === "completed"
                              ? t.statusDone
                              : tr.direction === "upload"
                              ? t.statusUp
                              : t.statusDown}
                          </StudioBadge>
                          <span className="font-medium text-mv-fg truncate">
                            {tr.file_name}
                          </span>
                          <span className="text-[11px] font-mono text-mv-muted shrink-0">
                            ({formatBytes(tr.transferred_bytes)} /{" "}
                            {formatBytes(tr.total_bytes)})
                          </span>
                        </div>

                        <div className="flex items-center gap-2 shrink-0 font-mono text-[11px] tabular-nums">
                          {tr.status === "completed" ? (
                            <span className="inline-flex items-center gap-1 text-mv-emerald-fg">
                              <CheckCircle2 className="w-3.5 h-3.5" /> BLAKE3
                              100%
                            </span>
                          ) : tr.status === "cancelled" ? (
                            <span className="inline-flex items-center gap-1 text-mv-amber-fg">
                              <Ban className="w-3.5 h-3.5" /> {t.statusCancelled}
                            </span>
                          ) : tr.status === "error" ? (
                            <span
                              className="inline-flex items-center gap-1 text-mv-danger-fg"
                              title={tr.error ?? ""}
                            >
                              <AlertCircle className="w-3.5 h-3.5" />{" "}
                              {t.statusError}
                            </span>
                          ) : (
                            <span className="text-mv-accent-fg font-semibold">
                              {pct}% • {tr.speed_mbps.toFixed(1)} MB/s
                            </span>
                          )}

                          {tr.status === "running" && (
                            <button
                              type="button"
                              onClick={() =>
                                void mvApi.cancelFileTransfer(
                                  sessionId,
                                  tr.transfer_id
                                )
                              }
                              className="p-0.5 rounded hover:bg-mv-danger-soft text-mv-muted hover:text-mv-danger-fg cursor-pointer"
                              title={t.cancelTooltip}
                            >
                              <X className="w-3.5 h-3.5" />
                            </button>
                          )}
                        </div>
                      </div>

                      {tr.status !== "completed" && (
                        <div className="h-1.5 bg-mv-panel rounded-full overflow-hidden">
                          <div
                            className={`h-full rounded-full ${
                              tr.status === "error" || tr.status === "cancelled"
                                ? "bg-mv-danger"
                                : "mv-progress-bar"
                            }`}
                            style={{ width: `${pct}%` }}
                          />
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
};
