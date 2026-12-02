import React, { useEffect, useState } from "react";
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
  RefreshCw,
  Trash2,
  X,
} from "lucide-react";
import { mvApi } from "../../lib/tauriBridge";
import type {
  DirectoryListingDto,
  FileTransferProgressEvent,
  RemoteFileEntry,
} from "../../types/protocol";
import { MV_SPRING_SMOOTH, StatusDot } from "../ui/Primitives";

interface Props {
  open: boolean;
  sessionId: string;
  remoteHostname: string;
  onClose: () => void;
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

export const FileTransferDrawer: React.FC<Props> = ({
  open,
  sessionId,
  remoteHostname,
  onClose,
}) => {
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

  const loadLocal = async (path: string) => {
    try {
      const res = await mvApi.listLocalDir(path);
      setLocalDir(res);
      setSelectedLocal(null);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const loadRemote = async (path: string) => {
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
  };

  useEffect(() => {
    if (!open) return;
    void loadLocal(localDir.current_path);
    void loadRemote(remoteDir.current_path);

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
          return [ev, ...prev].slice(0, 12);
        });
      }
    );

    return () => {
      unsub();
    };
  }, [open, sessionId]);

  const isLocalSelectedBusy = Boolean(
    selectedLocal && activePaths[`up:${selectedLocal.full_path}`]
  );
  const isRemoteSelectedBusy = Boolean(
    selectedRemote && activePaths[`dl:${selectedRemote.full_path}`]
  );

  const handleUploadSelected = async () => {
    if (!selectedLocal || selectedLocal.is_dir) return;
    const key = `up:${selectedLocal.full_path}`;
    if (activePaths[key]) return;
    setErrorMsg(null);
    setActivePaths((prev) => ({ ...prev, [key]: true }));
    const targetRemoteDir = remoteDir.current_path;
    try {
      await mvApi.uploadFileToRemote(
        sessionId,
        selectedLocal.full_path,
        targetRemoteDir
      );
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
  };

  const handleDownloadSelected = async () => {
    if (!selectedRemote || selectedRemote.is_dir) return;
    const key = `dl:${selectedRemote.full_path}`;
    if (activePaths[key]) return;
    setErrorMsg(null);
    setActivePaths((prev) => ({ ...prev, [key]: true }));
    const targetLocalDir = localDir.current_path;
    try {
      await mvApi.downloadFileFromRemote(
        sessionId,
        selectedRemote.full_path,
        targetLocalDir
      );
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
  };

  const handleCreateRemoteFolder = async () => {
    const rawName = window.prompt("Nhập tên thư mục mới trên máy đối tác:");
    const folderName = rawName?.trim() ?? "";
    if (!folderName) return;
    if (
      folderName === "." ||
      folderName === ".." ||
      /[<>:"/\\|?*]/.test(folderName)
    ) {
      setErrorMsg(
        "Tên thư mục không được chứa các ký tự đặc biệt (\\ / : * ? \" < > |) hoặc '..'"
      );
      return;
    }
    const base = remoteDir.current_path;
    const sep =
      base.endsWith("\\") || base.endsWith("/") || base === "" ? "" : "\\";
    try {
      await mvApi.createRemoteDir(sessionId, `${base}${sep}${folderName}`);
      await loadRemote(remoteDir.current_path);
    } catch (e) {
      setErrorMsg(String(e));
    }
  };

  const handleDeleteRemote = async () => {
    if (!selectedRemote || selectedRemote.is_drive_root) return;
    const ok = window.confirm(
      `Bạn có chắc chắn muốn xóa '${selectedRemote.name}' trên máy ${remoteHostname}?`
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
    dotColor: "accent" | "emerald",
    title: string,
    fallbackPath: string,
    listing: DirectoryListingDto,
    selected: RemoteFileEntry | null,
    onSelect: (e: RemoteFileEntry) => void,
    onNavigate: (path: string) => void,
    extraActions?: React.ReactNode
  ) => (
    <div className="flex-1 flex flex-col min-w-0 bg-mv-panel/80 backdrop-blur-xl border border-mv-subtle rounded-2xl overflow-hidden shadow-[inset_0_1px_0_var(--mv-specular-top)]">
      <div className="px-3.5 py-2.5 bg-mv-elevated/75 border-b border-mv-subtle space-y-2">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <StatusDot color={dotColor} size="sm" />
            <span className="text-xs font-bold text-mv-fg truncate">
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
              className="p-1 rounded-lg hover:bg-mv-hover disabled:opacity-35 text-mv-secondary hover:text-mv-fg cursor-pointer"
              title="Lên thư mục cha"
            >
              <ArrowUp className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => onNavigate(listing.current_path)}
              className="p-1 rounded-lg hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
              title="Làm mới"
            >
              <RefreshCw className="w-3.5 h-3.5" />
            </button>
            {extraActions}
          </div>
        </div>

        <div className="px-2.5 py-1.5 rounded-lg mv-glass-recessed font-mono text-[11px] text-mv-secondary truncate">
          {listing.current_path || fallbackPath}
        </div>
      </div>

      <div className="px-3.5 py-1.5 bg-mv-recessed/70 border-b border-mv-subtle flex items-center justify-between text-[10px] font-bold uppercase tracking-wider text-mv-muted">
        <span>Tên tệp / thư mục</span>
        <span>Kích thước</span>
      </div>

      <div className="flex-1 overflow-y-auto divide-y divide-mv-subtle">
        {listing.entries.length === 0 ? (
          <div className="p-6 text-center text-xs text-mv-muted">
            Thư mục trống
          </div>
        ) : (
          listing.entries.map((entry) => {
            const isSel = selected?.full_path === entry.full_path;
            return (
              <div
                key={entry.full_path}
                onClick={() => onSelect(entry)}
                onDoubleClick={() => {
                  if (entry.is_dir) onNavigate(entry.full_path);
                }}
                className={`px-3.5 py-1.5 flex items-center justify-between gap-2 text-xs cursor-pointer transition-colors ${
                  isSel
                    ? "bg-mv-accent-soft text-mv-accent-fg font-semibold border-l-2 border-l-indigo-400"
                    : "hover:bg-mv-hover/60 text-mv-fg"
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
    </div>
  );

  const runningCount = transfers.filter((t) => t.status === "running").length;

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="file-transfer-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.18 }}
          className="fixed inset-0 z-40 bg-black/65 backdrop-blur-md flex items-center justify-center p-4"
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 12 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 10 }}
            transition={MV_SPRING_SMOOTH}
            className="w-full max-w-5xl h-[84vh] rounded-2xl mv-glass-floating flex flex-col overflow-hidden"
          >
            {/* Top Window Header */}
            <div className="px-4 py-3 bg-mv-elevated/80 border-b border-mv-subtle mv-aurora-divider flex items-center justify-between">
              <div className="flex items-center gap-2.5">
                <StatusDot color="accent" pulse size="sm" />
                <h3 className="text-xs font-bold text-mv-fg">
                  Trình Quản lý & Truyền Tệp Đa Luồng QUIC
                </h3>
                <span className="font-mono text-[10px] font-semibold px-2.5 py-0.5 rounded-full bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                  BLAKE3 Verified
                </span>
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
              <div className="mx-4 mt-3 px-3 py-2 rounded-xl bg-mv-danger-soft border border-mv-danger-border text-xs text-mv-danger-fg flex items-center justify-between gap-2">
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

            {/* Action Command Bar */}
            <div className="px-4 py-2.5 bg-mv-panel/55 border-b border-mv-subtle flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={
                    !selectedLocal || selectedLocal.is_dir || isLocalSelectedBusy
                  }
                  onClick={() => void handleUploadSelected()}
                  className="px-3.5 py-1.5 rounded-xl mv-btn-aurora disabled:opacity-35 text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
                  title={
                    remoteDir.current_path === ""
                      ? "Sẽ lưu vào thư mục Downloads mặc định của đối tác"
                      : `Gửi vào ${remoteDir.current_path}`
                  }
                >
                  <ArrowRight className="w-3.5 h-3.5" />
                  <span>
                    {isLocalSelectedBusy
                      ? "Đang gửi..."
                      : "Gửi sang máy đối tác"}
                    {selectedLocal && !selectedLocal.is_dir
                      ? ` (${selectedLocal.name})`
                      : ""}
                  </span>
                </button>

                <button
                  type="button"
                  disabled={
                    !selectedRemote ||
                    selectedRemote.is_dir ||
                    isRemoteSelectedBusy
                  }
                  onClick={() => void handleDownloadSelected()}
                  className="px-3.5 py-1.5 rounded-xl bg-gradient-to-r from-emerald-600 to-teal-500 border border-white/20 hover:brightness-110 disabled:opacity-35 text-xs font-semibold text-white flex items-center gap-1.5 transition-all shadow-[inset_0_1px_0_rgba(255,255,255,0.28),0_4px_14px_-4px_rgba(16,185,129,0.55)] cursor-pointer"
                  title={
                    localDir.current_path === ""
                      ? "Sẽ lưu vào thư mục Downloads trên máy của bạn"
                      : `Lưu vào ${localDir.current_path}`
                  }
                >
                  <Download className="w-3.5 h-3.5" />
                  <span>
                    {isRemoteSelectedBusy ? "Đang tải về..." : "Tải về máy này"}
                    {selectedRemote && !selectedRemote.is_dir
                      ? ` (${selectedRemote.name})`
                      : ""}
                  </span>
                </button>
              </div>

              <div className="text-[11px] font-mono text-mv-muted">
                {loadingRemote ? (
                  <span className="text-mv-accent-fg animate-pulse">
                    Đang đồng bộ danh sách tệp từ xa...
                  </span>
                ) : (
                  <span>Kênh truyền: 256 KB/chunk • Tự động Resume</span>
                )}
              </div>
            </div>

            {/* Dual File Explorer Panes */}
            <div className="flex-1 min-h-0 p-4 flex flex-col md:flex-row gap-3.5">
              {renderPane(
                "accent",
                "Máy tính của bạn (Cục bộ)",
                "Ổ đĩa & Thư mục nhanh (Mặc định lưu vào Downloads)",
                localDir,
                selectedLocal,
                setSelectedLocal,
                (p) => void loadLocal(p)
              )}

              {renderPane(
                "emerald",
                `Máy đối tác (${remoteHostname})`,
                "Ổ đĩa & Thư mục từ xa (Mặc định nhận vào Downloads)",
                remoteDir,
                selectedRemote,
                setSelectedRemote,
                (p) => void loadRemote(p),
                <>
                  {remoteDir.current_path !== "" && (
                    <button
                      type="button"
                      onClick={() => void handleCreateRemoteFolder()}
                      className="p-1 rounded-lg hover:bg-mv-hover text-mv-secondary hover:text-mv-fg cursor-pointer"
                      title="Tạo thư mục mới"
                    >
                      <FolderPlus className="w-3.5 h-3.5" />
                    </button>
                  )}
                  {selectedRemote && !selectedRemote.is_drive_root && (
                    <button
                      type="button"
                      onClick={() => void handleDeleteRemote()}
                      className="p-1 rounded-lg hover:bg-mv-danger-soft text-mv-danger-fg cursor-pointer"
                      title="Xóa mục đã chọn"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  )}
                </>
              )}
            </div>

            {/* BLAKE3 Transfer Queue Footer */}
            {transfers.length > 0 && (
              <div className="px-4 py-3 border-t border-mv-subtle bg-mv-panel/85 max-h-40 overflow-y-auto space-y-2">
                <div className="flex items-center justify-between text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                  <span className="flex items-center gap-1.5">
                    <StatusDot
                      color="accent"
                      pulse={runningCount > 0}
                      size="xs"
                    />
                    Hàng đợi truyền tệp ({transfers.length} tác vụ
                    {runningCount > 0 ? ` • ${runningCount} đang chạy` : ""})
                  </span>
                  <span className="font-mono">QUIC Parallel Streams</span>
                </div>

                {transfers.map((t) => {
                  const pct =
                    t.total_bytes > 0
                      ? Math.min(
                          100,
                          Math.round(
                            (t.transferred_bytes * 100) / t.total_bytes
                          )
                        )
                      : 100;
                  return (
                    <div
                      key={t.transfer_id}
                      className="mv-glass-recessed rounded-xl px-3 py-2 space-y-1.5 text-xs"
                    >
                      <div className="flex items-center justify-between gap-3">
                        <div className="flex items-center gap-2 min-w-0">
                          <span
                            className={`px-2 py-0.5 rounded-full font-mono font-bold text-[9.5px] uppercase shrink-0 ${
                              t.status === "completed"
                                ? "bg-mv-emerald-soft text-mv-emerald-fg"
                                : t.direction === "upload"
                                ? "bg-mv-accent-soft text-mv-accent-fg"
                                : "bg-mv-emerald-soft text-mv-emerald-fg"
                            }`}
                          >
                            {t.status === "completed"
                              ? "HOÀN TẤT"
                              : t.direction === "upload"
                              ? "TẢI LÊN"
                              : "TẢI VỀ"}
                          </span>
                          <span className="font-semibold text-mv-fg truncate">
                            {t.file_name}
                          </span>
                          <span className="text-[11px] font-mono text-mv-muted shrink-0">
                            ({formatBytes(t.transferred_bytes)} /{" "}
                            {formatBytes(t.total_bytes)})
                          </span>
                        </div>

                        <div className="flex items-center gap-2 shrink-0 font-mono text-[11px] tabular-nums">
                          {t.status === "completed" ? (
                            <span className="inline-flex items-center gap-1 text-mv-emerald-fg">
                              <CheckCircle2 className="w-3.5 h-3.5" /> BLAKE3 Khớp
                              100%
                            </span>
                          ) : t.status === "cancelled" ? (
                            <span className="inline-flex items-center gap-1 text-mv-amber-fg">
                              <Ban className="w-3.5 h-3.5" /> Đã hủy
                            </span>
                          ) : t.status === "error" ? (
                            <span
                              className="inline-flex items-center gap-1 text-mv-danger-fg"
                              title={t.error ?? ""}
                            >
                              <AlertCircle className="w-3.5 h-3.5" /> Lỗi
                            </span>
                          ) : (
                            <span className="text-mv-accent-fg font-semibold">
                              {pct}% • {t.speed_mbps.toFixed(1)} MB/s
                            </span>
                          )}

                          {t.status === "running" && (
                            <button
                              type="button"
                              onClick={() =>
                                void mvApi.cancelFileTransfer(
                                  sessionId,
                                  t.transfer_id
                                )
                              }
                              className="p-0.5 rounded hover:bg-mv-danger-soft text-mv-muted hover:text-mv-danger-fg cursor-pointer"
                              title="Hủy truyền tệp này"
                            >
                              <X className="w-3.5 h-3.5" />
                            </button>
                          )}
                        </div>
                      </div>

                      {t.status !== "completed" && (
                        <div className="h-1.5 bg-mv-panel rounded-full overflow-hidden">
                          <div
                            className={`h-full rounded-full transition-all ${
                              t.status === "error" || t.status === "cancelled"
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
