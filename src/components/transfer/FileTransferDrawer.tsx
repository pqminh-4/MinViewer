import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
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
  Search,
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
const VIRTUAL_THRESHOLD = 120;
const ROW_HEIGHT = 36;
const OVERSCAN = 12;

interface DragTransferPayload {
  side: "local" | "remote";
  entries: RemoteFileEntry[];
}

type InlineDialogState =
  | { kind: "newFolder"; value: string }
  | { kind: "rename"; entry: RemoteFileEntry; value: string }
  | { kind: "delete"; entries: RemoteFileEntry[] }
  | null;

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

interface PaneProps {
  side: "local" | "remote";
  dotColor: "accent" | "emerald";
  title: string;
  fallbackPath: string;
  listing: DirectoryListingDto;
  selectedPaths: Set<string>;
  language: AppLang;
  isDropTarget: boolean;
  onSelectionChange: (paths: Set<string>, anchorPath: string | null) => void;
  anchorPath: string | null;
  onNavigate: (path: string) => void;
  onDragHover: (side: "local" | "remote" | null) => void;
  onDropEntries: (payload: DragTransferPayload) => void;
  extraActions?: React.ReactNode;
}

const FilePane: React.FC<PaneProps> = ({
  side,
  dotColor,
  title,
  fallbackPath,
  listing,
  selectedPaths,
  language,
  isDropTarget,
  onSelectionChange,
  anchorPath,
  onNavigate,
  onDragHover,
  onDropEntries,
  extraActions,
}) => {
  const t = APP_TEXT[language].fileDrawer;
  const [filterText, setFilterText] = useState("");
  const [editingAddr, setEditingAddr] = useState(false);
  const [addrDraft, setAddrDraft] = useState(listing.current_path);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(320);
  const scrollContainerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setAddrDraft(listing.current_path);
    setEditingAddr(false);
    setFilterText("");
    setScrollTop(0);
    if (scrollContainerRef.current) {
      scrollContainerRef.current.scrollTop = 0;
    }
  }, [listing.current_path]);

  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el) return;
    const sync = () => {
      if (el.clientHeight > 0) setViewportHeight(el.clientHeight);
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const displayEntryName = (entry: RemoteFileEntry): string => {
    if (entry.is_drive_root) {
      return t.localDriveLabel(entry.name);
    }
    if (listing.current_path === "") {
      const quick = t.quickFolders[entry.name as keyof typeof t.quickFolders];
      if (quick) return quick;
    }
    return entry.name;
  };

  const filteredEntries = useMemo(() => {
    const q = filterText.trim().toLowerCase();
    if (!q) return listing.entries;
    return listing.entries.filter((e) =>
      displayEntryName(e).toLowerCase().includes(q)
    );
  }, [listing.entries, filterText, language, listing.current_path]);

  const handleRowClick = (
    entry: RemoteFileEntry,
    idx: number,
    e: React.MouseEvent
  ) => {
    if (e.shiftKey && anchorPath) {
      const anchorIdx = filteredEntries.findIndex(
        (it) => it.full_path === anchorPath
      );
      if (anchorIdx >= 0) {
        const start = Math.min(anchorIdx, idx);
        const end = Math.max(anchorIdx, idx);
        const next = new Set<string>(e.ctrlKey || e.metaKey ? selectedPaths : []);
        for (let i = start; i <= end; i++) {
          if (!filteredEntries[i].is_drive_root) {
            next.add(filteredEntries[i].full_path);
          }
        }
        onSelectionChange(next, anchorPath);
        return;
      }
    }
    if (e.ctrlKey || e.metaKey) {
      const next = new Set<string>(selectedPaths);
      if (next.has(entry.full_path)) {
        next.delete(entry.full_path);
      } else {
        next.add(entry.full_path);
      }
      onSelectionChange(next, entry.full_path);
      return;
    }
    onSelectionChange(new Set([entry.full_path]), entry.full_path);
  };

  const useVirtual = filteredEntries.length > VIRTUAL_THRESHOLD;
  const totalHeight = filteredEntries.length * ROW_HEIGHT;
  const startIdx = useVirtual
    ? Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN)
    : 0;
  const visibleCount = useVirtual
    ? Math.ceil(viewportHeight / ROW_HEIGHT) + OVERSCAN * 2
    : filteredEntries.length;
  const endIdx = useVirtual
    ? Math.min(filteredEntries.length, startIdx + visibleCount)
    : filteredEntries.length;
  const sliceEntries = filteredEntries.slice(startIdx, endIdx);

  return (
    <div
      tabIndex={0}
      onKeyDown={(e) => {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
          const target = e.target as HTMLElement | null;
          if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
            return;
          }
          e.preventDefault();
          const allSelectable = new Set(
            filteredEntries
              .filter((it) => !it.is_drive_root)
              .map((it) => it.full_path)
          );
          onSelectionChange(allSelectable, filteredEntries[0]?.full_path ?? null);
        }
      }}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes(DRAG_MIME)) {
          e.preventDefault();
          onDragHover(side);
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
          onDragHover(null);
        }
      }}
      onDrop={(e) => {
        e.preventDefault();
        onDragHover(null);
        const raw = e.dataTransfer.getData(DRAG_MIME);
        if (!raw) return;
        try {
          const payload = JSON.parse(raw) as DragTransferPayload;
          onDropEntries(payload);
        } catch {
          // ignore malformed drag payload
        }
      }}
      className={`relative flex-1 flex flex-col min-w-0 bg-mv-panel border rounded-xl overflow-hidden outline-none ${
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
                if (listing.parent_path !== null) onNavigate(listing.parent_path);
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

        {/* Thanh địa chỉ gõ trực tiếp + ô lọc nhanh theo tên (P2-08) */}
        <div className="flex items-center gap-1.5">
          {editingAddr ? (
            <form
              className="flex-1 min-w-0"
              onSubmit={(e) => {
                e.preventDefault();
                setEditingAddr(false);
                onNavigate(addrDraft.trim());
              }}
            >
              <input
                autoFocus
                type="text"
                value={addrDraft}
                onChange={(e) => setAddrDraft(e.target.value)}
                onBlur={() => setEditingAddr(false)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.stopPropagation();
                    setAddrDraft(listing.current_path);
                    setEditingAddr(false);
                  }
                }}
                placeholder={t.addressPlaceholder}
                className="w-full px-2.5 py-1 rounded-lg mv-input font-mono text-[11px] text-mv-fg"
              />
            </form>
          ) : (
            <button
              type="button"
              onClick={() => {
                setAddrDraft(listing.current_path);
                setEditingAddr(true);
              }}
              title={t.addressPlaceholder}
              className="flex-1 min-w-0 text-left px-2.5 py-1.5 rounded-lg mv-surface-recessed hover:border-mv-strong font-mono text-[11px] text-mv-secondary truncate cursor-text"
            >
              {listing.current_path || fallbackPath}
            </button>
          )}

          <div className="relative w-32 sm:w-36 shrink-0">
            <Search className="w-3 h-3 text-mv-muted absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              type="text"
              value={filterText}
              onChange={(e) => setFilterText(e.target.value)}
              placeholder={t.filterPlaceholder}
              className="w-full pl-6 pr-2 py-1 rounded-lg mv-input text-[11px] text-mv-fg placeholder:text-mv-muted"
            />
          </div>
        </div>
      </div>

      <div className="px-3.5 py-1.5 bg-mv-recessed border-b border-mv-subtle flex items-center justify-between text-[11px] font-semibold text-mv-muted">
        <span>{t.colName}</span>
        <span>{t.colSize}</span>
      </div>

      <div
        ref={scrollContainerRef}
        onScroll={(e) => {
          if (useVirtual) {
            setScrollTop(e.currentTarget.scrollTop);
          }
        }}
        className="flex-1 overflow-y-auto"
      >
        {filteredEntries.length === 0 ? (
          <div className="p-6 text-center text-[12.5px] text-mv-muted">
            {t.emptyDir}
          </div>
        ) : (
          <div
            style={
              useVirtual
                ? {
                    height: `${totalHeight}px`,
                    position: "relative",
                  }
                : undefined
            }
            className={useVirtual ? undefined : "divide-y divide-mv-subtle"}
          >
            {sliceEntries.map((entry, localIdx) => {
              const absIdx = startIdx + localIdx;
              const isSel = selectedPaths.has(entry.full_path);
              const label = displayEntryName(entry);
              return (
                <div
                  key={entry.full_path}
                  draggable={!entry.is_drive_root}
                  onDragStart={(e) => {
                    if (entry.is_drive_root) return;
                    const draggedEntries = selectedPaths.has(entry.full_path)
                      ? listing.entries.filter(
                          (it) =>
                            !it.is_drive_root && selectedPaths.has(it.full_path)
                        )
                      : [entry];
                    const payload: DragTransferPayload = {
                      side,
                      entries: draggedEntries,
                    };
                    e.dataTransfer.setData(DRAG_MIME, JSON.stringify(payload));
                    e.dataTransfer.effectAllowed = "copy";
                  }}
                  onClick={(e) => handleRowClick(entry, absIdx, e)}
                  onDoubleClick={() => {
                    if (entry.is_dir) onNavigate(entry.full_path);
                  }}
                  style={
                    useVirtual
                      ? {
                          position: "absolute",
                          top: `${absIdx * ROW_HEIGHT}px`,
                          left: 0,
                          right: 0,
                          height: `${ROW_HEIGHT}px`,
                        }
                      : undefined
                  }
                  className={`px-3.5 py-2 flex items-center justify-between gap-2 text-[12.5px] cursor-pointer transition-colors border-b border-mv-subtle/60 ${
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
                    <span className="truncate">{label}</span>
                  </div>
                  <span className="text-[11px] font-mono text-mv-muted tabular-nums shrink-0">
                    {entry.is_dir ? "<DIR>" : formatBytes(entry.size_bytes)}
                  </span>
                </div>
              );
            })}
          </div>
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
  const [selectedLocalPaths, setSelectedLocalPaths] = useState<Set<string>>(
    new Set()
  );
  const [selectedRemotePaths, setSelectedRemotePaths] = useState<Set<string>>(
    new Set()
  );
  const [localAnchor, setLocalAnchor] = useState<string | null>(null);
  const [remoteAnchor, setRemoteAnchor] = useState<string | null>(null);

  const [transfers, setTransfers] = useState<FileTransferProgressEvent[]>([]);
  const [activePaths, setActivePaths] = useState<Record<string, boolean>>({});
  const activePathsRef = useRef<Set<string>>(new Set());
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [loadingRemote, setLoadingRemote] = useState(false);
  const [dropHighlight, setDropHighlight] = useState<"local" | "remote" | null>(
    null
  );
  const [dialog, setDialog] = useState<InlineDialogState>(null);

  const localDirRef = useRef(localDir.current_path);
  const remoteDirRef = useRef(remoteDir.current_path);
  localDirRef.current = localDir.current_path;
  remoteDirRef.current = remoteDir.current_path;

  const selectedLocalEntries = useMemo(
    () =>
      localDir.entries.filter(
        (e) => !e.is_drive_root && selectedLocalPaths.has(e.full_path)
      ),
    [localDir.entries, selectedLocalPaths]
  );
  const selectedRemoteEntries = useMemo(
    () =>
      remoteDir.entries.filter(
        (e) => !e.is_drive_root && selectedRemotePaths.has(e.full_path)
      ),
    [remoteDir.entries, selectedRemotePaths]
  );
  const singleSelectedRemote =
    selectedRemoteEntries.length === 1 ? selectedRemoteEntries[0] : null;

  const loadLocal = useCallback(async (path: string) => {
    try {
      const res = await mvApi.listLocalDir(path);
      setLocalDir(res);
      setSelectedLocalPaths(new Set());
      setLocalAnchor(null);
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
        setSelectedRemotePaths(new Set());
        setRemoteAnchor(null);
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
      if (activePathsRef.current.has(key)) return;
      activePathsRef.current.add(key);
      setActivePaths((prev) => ({ ...prev, [key]: true }));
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
        activePathsRef.current.delete(key);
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
      if (activePathsRef.current.has(key)) return;
      activePathsRef.current.add(key);
      setActivePaths((prev) => ({ ...prev, [key]: true }));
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
        activePathsRef.current.delete(key);
        setActivePaths((prev) => {
          const next = { ...prev };
          delete next[key];
          return next;
        });
      }
    },
    [sessionId, loadLocal]
  );

  // Phím Escape đóng hộp thoại con trước, sau đó đóng Trình Quản lý Tệp (P2-06)
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (dialog) {
          setDialog(null);
        } else {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, dialog, onClose]);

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
                const key = `up:${localFsPath}`;
                if (activePathsRef.current.has(key)) continue;
                activePathsRef.current.add(key);
                try {
                  await mvApi.uploadPathToRemote(
                    sessionId,
                    localFsPath,
                    targetDir
                  );
                } catch (err) {
                  setErrorMsg(String(err));
                } finally {
                  activePathsRef.current.delete(key);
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

  const isLocalSelectedBusy = selectedLocalEntries.some(
    (e) => activePaths[`up:${e.full_path}`]
  );
  const isRemoteSelectedBusy = selectedRemoteEntries.some(
    (e) => activePaths[`dl:${e.full_path}`]
  );

  const handleUploadSelected = async () => {
    if (selectedLocalEntries.length === 0 || isLocalSelectedBusy) return;
    for (const entry of selectedLocalEntries) {
      await uploadEntry(entry.full_path, entry.is_dir, remoteDir.current_path);
    }
  };

  const handleDownloadSelected = async () => {
    if (selectedRemoteEntries.length === 0 || isRemoteSelectedBusy) return;
    for (const entry of selectedRemoteEntries) {
      await downloadEntry(entry.full_path, entry.is_dir, localDir.current_path);
    }
  };

  const handleConfirmDialog = async (e?: React.FormEvent) => {
    e?.preventDefault();
    if (!dialog) return;
    if (dialog.kind === "newFolder") {
      const folderName = dialog.value.trim();
      if (!folderName) return;
      if (
        folderName === "." ||
        folderName === ".." ||
        /[<>:"/\\|?*]/.test(folderName)
      ) {
        setErrorMsg(t.errInvalidName);
        return;
      }
      setDialog(null);
      try {
        await mvApi.createRemoteDir(
          sessionId,
          joinFsPath(remoteDir.current_path, folderName)
        );
        await loadRemote(remoteDir.current_path);
      } catch (err) {
        setErrorMsg(String(err));
      }
    } else if (dialog.kind === "rename") {
      const nextName = dialog.value.trim();
      if (!nextName || nextName === dialog.entry.name) {
        setDialog(null);
        return;
      }
      if (
        nextName === "." ||
        nextName === ".." ||
        /[<>:"/\\|?*]/.test(nextName)
      ) {
        setErrorMsg(t.errInvalidName);
        return;
      }
      const newPath = replaceLeafName(dialog.entry.full_path, nextName);
      setDialog(null);
      try {
        await mvApi.renameRemoteEntry(
          sessionId,
          dialog.entry.full_path,
          newPath
        );
        await loadRemote(remoteDir.current_path);
      } catch (err) {
        setErrorMsg(String(err));
      }
    } else if (dialog.kind === "delete") {
      const targets = dialog.entries;
      setDialog(null);
      try {
        for (const entry of targets) {
          await mvApi.deleteRemoteEntry(sessionId, entry.full_path);
        }
        await loadRemote(remoteDir.current_path);
      } catch (err) {
        setErrorMsg(String(err));
      }
    }
  };

  const runningCount = transfers.filter((tr) => tr.status === "running").length;

  const uploadLabel =
    selectedLocalEntries.length > 1
      ? `${t.sendSelected} (${t.multiSelected(selectedLocalEntries.length)})`
      : selectedLocalEntries.length === 1
      ? `${selectedLocalEntries[0].is_dir ? t.sendFolder : t.sendSelected} (${selectedLocalEntries[0].name})`
      : t.sendSelected;

  const downloadLabel =
    selectedRemoteEntries.length > 1
      ? `${t.downloadSelected} (${t.multiSelected(selectedRemoteEntries.length)})`
      : selectedRemoteEntries.length === 1
      ? `${selectedRemoteEntries[0].is_dir ? t.downloadFolder : t.downloadSelected} (${selectedRemoteEntries[0].name})`
      : t.downloadSelected;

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
            className="relative w-full max-w-5xl h-[84vh] rounded-xl mv-surface-floating flex flex-col overflow-hidden"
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

            {/* Command Bar — chống tràn với tên tệp dài (P2-08) */}
            <div className="px-4 py-2.5 bg-mv-panel border-b border-mv-subtle flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                <button
                  type="button"
                  disabled={
                    selectedLocalEntries.length === 0 || isLocalSelectedBusy
                  }
                  onClick={() => void handleUploadSelected()}
                  className="px-3.5 py-1.5 rounded-lg mv-btn-primary disabled:opacity-35 text-[12px] font-medium flex items-center gap-1.5 cursor-pointer max-w-[260px]"
                  title={
                    remoteDir.current_path === ""
                      ? t.defaultUploadTooltip
                      : t.uploadToTooltip(remoteDir.current_path)
                  }
                >
                  <ArrowRight className="w-3.5 h-3.5 shrink-0" />
                  <span className="truncate">
                    {isLocalSelectedBusy ? t.sending : uploadLabel}
                  </span>
                </button>

                <button
                  type="button"
                  disabled={
                    selectedRemoteEntries.length === 0 || isRemoteSelectedBusy
                  }
                  onClick={() => void handleDownloadSelected()}
                  className="px-3.5 py-1.5 rounded-lg bg-mv-emerald hover:brightness-105 disabled:opacity-35 text-[12px] font-medium text-white flex items-center gap-1.5 transition-colors cursor-pointer max-w-[260px]"
                  title={
                    localDir.current_path === ""
                      ? t.defaultDownloadTooltip
                      : t.downloadToTooltip(localDir.current_path)
                  }
                >
                  <Download className="w-3.5 h-3.5 shrink-0" />
                  <span className="truncate">
                    {isRemoteSelectedBusy ? t.downloading : downloadLabel}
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
              <FilePane
                side="local"
                dotColor="accent"
                title={t.localTitle}
                fallbackPath={t.localFallback}
                listing={localDir}
                selectedPaths={selectedLocalPaths}
                anchorPath={localAnchor}
                language={language}
                isDropTarget={dropHighlight === "local"}
                onSelectionChange={(paths, anchor) => {
                  setSelectedLocalPaths(paths);
                  setLocalAnchor(anchor);
                }}
                onNavigate={(p) => void loadLocal(p)}
                onDragHover={setDropHighlight}
                onDropEntries={(payload) => {
                  if (payload.side === "remote") {
                    void (async () => {
                      for (const entry of payload.entries) {
                        await downloadEntry(
                          entry.full_path,
                          entry.is_dir,
                          localDir.current_path
                        );
                      }
                    })();
                  }
                }}
              />

              <FilePane
                side="remote"
                dotColor="emerald"
                title={t.remoteTitle(remoteHostname)}
                fallbackPath={t.remoteFallback}
                listing={remoteDir}
                selectedPaths={selectedRemotePaths}
                anchorPath={remoteAnchor}
                language={language}
                isDropTarget={dropHighlight === "remote"}
                onSelectionChange={(paths, anchor) => {
                  setSelectedRemotePaths(paths);
                  setRemoteAnchor(anchor);
                }}
                onNavigate={(p) => void loadRemote(p)}
                onDragHover={setDropHighlight}
                onDropEntries={(payload) => {
                  if (payload.side === "local") {
                    void (async () => {
                      for (const entry of payload.entries) {
                        await uploadEntry(
                          entry.full_path,
                          entry.is_dir,
                          remoteDir.current_path
                        );
                      }
                    })();
                  }
                }}
                extraActions={
                  <>
                    {remoteDir.current_path !== "" && (
                      <button
                        type="button"
                        onClick={() =>
                          setDialog({ kind: "newFolder", value: "" })
                        }
                        className="p-1 rounded-md hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                        title={t.newFolder}
                      >
                        <FolderPlus className="w-3.5 h-3.5" />
                      </button>
                    )}
                    {singleSelectedRemote && (
                      <button
                        type="button"
                        onClick={() =>
                          setDialog({
                            kind: "rename",
                            entry: singleSelectedRemote,
                            value: singleSelectedRemote.name,
                          })
                        }
                        className="p-1 rounded-md hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                        title={t.renameEntry}
                      >
                        <Pencil className="w-3.5 h-3.5" />
                      </button>
                    )}
                    {selectedRemoteEntries.length > 0 && (
                      <button
                        type="button"
                        onClick={() =>
                          setDialog({
                            kind: "delete",
                            entries: selectedRemoteEntries,
                          })
                        }
                        className="p-1 rounded-md hover:bg-mv-danger-soft text-mv-secondary hover:text-mv-danger-fg cursor-pointer"
                        title={t.deleteEntry}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    )}
                  </>
                }
              />
            </div>

            {/* Active Transfer Queue */}
            {transfers.length > 0 && (
              <div className="px-4 py-2.5 bg-mv-elevated border-t border-mv-subtle max-h-40 overflow-y-auto space-y-2">
                <div className="flex items-center justify-between text-[11px] font-semibold text-mv-muted">
                  <span>{t.queueHeader(transfers.length, runningCount)}</span>
                </div>
                {transfers.map((tr) => {
                  const pct =
                    tr.total_bytes > 0
                      ? Math.min(
                          100,
                          Math.round(
                            (tr.transferred_bytes / tr.total_bytes) * 100
                          )
                        )
                      : tr.status === "completed"
                      ? 100
                      : 0;
                  return (
                    <div
                      key={tr.transfer_id}
                      className="p-2.5 rounded-lg mv-surface-recessed flex flex-col gap-1.5"
                    >
                      <div className="flex items-center justify-between gap-2 text-[12px]">
                        <div className="flex items-center gap-2 min-w-0">
                          <StudioBadge
                            tone={
                              tr.status === "completed"
                                ? "emerald"
                                : tr.status === "error" ||
                                  tr.status === "cancelled"
                                ? "danger"
                                : "accent"
                            }
                            mono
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
                        </div>
                        <div className="flex items-center gap-2 shrink-0 text-[11px] font-mono text-mv-secondary tabular-nums">
                          {tr.status === "running" && (
                            <>
                              <span>{pct}%</span>
                              <span>•</span>
                              <span>{tr.speed_mbps.toFixed(1)} MB/s</span>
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
                                <Ban className="w-3.5 h-3.5" />
                              </button>
                            </>
                          )}
                          {tr.status === "completed" && (
                            <span className="inline-flex items-center gap-1 text-mv-emerald-fg">
                              <CheckCircle2 className="w-3.5 h-3.5" />
                              {formatBytes(tr.total_bytes)}
                            </span>
                          )}
                          {tr.status === "cancelled" && (
                            <span className="text-mv-amber-fg">
                              {t.statusCancelled}
                            </span>
                          )}
                          {tr.status === "error" && (
                            <span className="inline-flex items-center gap-1 text-mv-danger-fg">
                              <AlertCircle className="w-3.5 h-3.5" />
                              {t.statusError}
                            </span>
                          )}
                        </div>
                      </div>
                      <div className="h-1.5 rounded-full bg-mv-canvas overflow-hidden">
                        <div
                          className={`h-full transition-all ${
                            tr.status === "completed"
                              ? "bg-mv-emerald"
                              : tr.status === "error" ||
                                tr.status === "cancelled"
                              ? "bg-mv-danger"
                              : "mv-progress-bar"
                          }`}
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            {/* Modal nội bộ thay thế window.prompt / window.confirm (P2-06) */}
            {dialog && (
              <div className="absolute inset-0 z-50 mv-modal-backdrop flex items-center justify-center p-4">
                <form
                  onSubmit={(e) => void handleConfirmDialog(e)}
                  className="w-full max-w-md rounded-xl mv-surface-floating p-5 space-y-4"
                >
                  <h4 className="text-[14px] font-semibold text-mv-fg">
                    {dialog.kind === "newFolder"
                      ? t.newFolder
                      : dialog.kind === "rename"
                      ? t.renameEntry
                      : t.deleteEntry}
                  </h4>

                  {dialog.kind === "delete" ? (
                    <p className="text-[12.5px] text-mv-secondary leading-relaxed">
                      {dialog.entries.length === 1
                        ? t.confirmDelete(
                            dialog.entries[0].name,
                            remoteHostname
                          )
                        : t.confirmDelete(
                            t.multiSelected(dialog.entries.length),
                            remoteHostname
                          )}
                    </p>
                  ) : (
                    <div className="space-y-2">
                      <label className="block text-[12px] text-mv-secondary">
                        {dialog.kind === "newFolder"
                          ? t.promptNewFolder
                          : t.promptRename(dialog.entry.name)}
                      </label>
                      <input
                        autoFocus
                        type="text"
                        value={dialog.value}
                        onChange={(e) =>
                          setDialog({ ...dialog, value: e.target.value })
                        }
                        className="w-full px-3 py-2 rounded-lg mv-input text-[13px] text-mv-fg"
                      />
                    </div>
                  )}

                  <div className="flex items-center justify-end gap-2 pt-1">
                    <button
                      type="button"
                      onClick={() => setDialog(null)}
                      className="px-3.5 py-1.5 rounded-lg mv-btn-secondary text-[12.5px] font-medium cursor-pointer"
                    >
                      {t.cancelBtn}
                    </button>
                    <button
                      type="submit"
                      className={`px-3.5 py-1.5 rounded-lg text-[12.5px] font-semibold text-white cursor-pointer ${
                        dialog.kind === "delete"
                          ? "bg-mv-danger hover:bg-mv-danger-hover"
                          : "mv-btn-primary"
                      }`}
                    >
                      {t.confirmBtn}
                    </button>
                  </div>
                </form>
              </div>
            )}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
};
