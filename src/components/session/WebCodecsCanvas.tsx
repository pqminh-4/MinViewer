import React, { useEffect, useRef, useState } from "react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import { mvApi } from "../../lib/tauriBridge";
import { mapDomCodeToWinScancode } from "../../lib/scancodes";
import { RemoteAudioPlayer } from "../../lib/audioPlayer";
import type {
  InputEvent,
  MouseBtn,
  PerformanceMode,
  VideoCodec,
} from "../../types/protocol";

interface CursorBitmapEntry {
  bitmap: ImageBitmap;
  hotspotX: number;
  hotspotY: number;
  width: number;
  height: number;
}

interface Props {
  sessionId: string;
  viewOnly: boolean;
  scaleMode: "fit" | "original";
  selectedMonitor: number | null;
  audioMuted: boolean;
  audioVolume?: number;
  performanceMode?: PerformanceMode;
  language?: AppLang;
  onResolutionChange?: (w: number, h: number) => void;
  onCodecFallback?: (fallback: VideoCodec) => void;
}

/**
 * Quét luồng H.264 Annex-B tìm NAL Unit SPS (type = 7) và trích xuất chuỗi `avc1.PPCCLL` thực tế.
 * Dự phòng mặc định sang `avc1.42E033` (Constrained Baseline Level 5.1 hỗ trợ tới 4K@60fps).
 */
function extractAvcCodecStringFromAnnexB(annexB: Uint8Array): string {
  const len = annexB.byteLength;
  let i = 0;
  while (i + 6 < len) {
    let startCodeLen = 0;
    if (annexB[i] === 0 && annexB[i + 1] === 0 && annexB[i + 2] === 1) {
      startCodeLen = 3;
    } else if (
      i + 7 < len &&
      annexB[i] === 0 &&
      annexB[i + 1] === 0 &&
      annexB[i + 2] === 0 &&
      annexB[i + 3] === 1
    ) {
      startCodeLen = 4;
    }

    if (startCodeLen > 0) {
      const nalStart = i + startCodeLen;
      const nalType = annexB[nalStart] & 0x1f;
      if (nalType === 7 && nalStart + 3 < len) {
        const profile = annexB[nalStart + 1].toString(16).padStart(2, "0").toUpperCase();
        const constraints = annexB[nalStart + 2].toString(16).padStart(2, "0").toUpperCase();
        const level = annexB[nalStart + 3].toString(16).padStart(2, "0").toUpperCase();
        return `avc1.${profile}${constraints}${level}`;
      }
      i = nalStart + 1;
    } else {
      i++;
    }
  }
  return "avc1.42E033";
}

export const WebCodecsCanvas: React.FC<Props> = ({
  sessionId,
  viewOnly,
  scaleMode,
  selectedMonitor,
  audioMuted,
  audioVolume = 0.9,
  performanceMode = "balanced",
  language = "vi",
  onResolutionChange,
  onCodecFallback,
}) => {
  const videoCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const cursorCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);

  const [frameSize, setFrameSize] = useState<{ w: number; h: number }>({
    w: 1920,
    h: 1080,
  });
  const [containerSize, setContainerSize] = useState<{ w: number; h: number }>({
    w: 1280,
    h: 720,
  });
  const [hasFirstFrame, setHasFirstFrame] = useState(false);

  const audioPlayerRef = useRef<RemoteAudioPlayer | null>(null);
  const onCodecFallbackRef = useRef(onCodecFallback);
  onCodecFallbackRef.current = onCodecFallback;
  const cursorShapesRef = useRef<Map<string, CursorBitmapEntry>>(new Map());
  const cursorPosRef = useRef<{
    x: number;
    y: number;
    visible: boolean;
    shapeHash: string;
  }>({ x: 0.5, y: 0.5, visible: true, shapeHash: "" });

  const viewOnlyRef = useRef(viewOnly);
  const prevViewOnlyRef = useRef(viewOnly);
  const monitorRef = useRef(selectedMonitor);
  const perfModeRef = useRef<PerformanceMode>(performanceMode);
  const cursorRafPendingRef = useRef(false);
  viewOnlyRef.current = viewOnly;
  monitorRef.current = selectedMonitor;
  perfModeRef.current = performanceMode;

  // Khi chuyển sang chế độ Chỉ xem (hoặc Host thu hồi quyền điều khiển), nhả toàn bộ phím đang nhấn tránh kẹt phím
  useEffect(() => {
    if (!prevViewOnlyRef.current && viewOnly) {
      mvApi.sendRemoteInput(sessionId, "ReleaseAllModifiers");
    }
    prevViewOnlyRef.current = viewOnly;
  }, [sessionId, viewOnly]);

  useEffect(() => {
    audioPlayerRef.current?.setMuted(audioMuted);
  }, [audioMuted]);

  useEffect(() => {
    audioPlayerRef.current?.setVolume(audioVolume);
  }, [audioVolume]);

  // Theo dõi chính xác kích thước vùng chứa cho chế độ `fit` (không méo tỷ lệ trên màn Ultrawide/dọc — P2-02)
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const syncSize = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setContainerSize({ w: rect.width, h: rect.height });
      }
    };
    syncSize();
    const ro = new ResizeObserver(syncSize);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const audioPlayer = new RemoteAudioPlayer();
    audioPlayer.setMuted(audioMuted);
    audioPlayer.setVolume(audioVolume);
    audioPlayerRef.current = audioPlayer;

    let h264Decoder: VideoDecoder | null = null;
    let configuredCodec = "";
    let configuredDims = "";
    let awaitingKeyframe = true;
    let h264ErrorCount = 0;
    let h264FallbackTriggered = false;
    let pendingTileJobs = 0;
    let disposed = false;

    const closeH264Decoder = () => {
      if (h264Decoder) {
        try {
          if (h264Decoder.state !== "closed") {
            h264Decoder.close();
          }
        } catch {
          // ignore
        }
        h264Decoder = null;
        configuredCodec = "";
        configuredDims = "";
      }
    };

    const triggerH264Fallback = () => {
      if (h264FallbackTriggered || disposed) return;
      h264FallbackTriggered = true;
      closeH264Decoder();
      void mvApi.setCodec(sessionId, "DirtyTilesJpeg");
      onCodecFallbackRef.current?.("DirtyTilesJpeg");
    };

    // Hàng đợi tuần tự đảm bảo các khung DirtyTilesJpeg luôn vẽ đúng thứ tự `seq`
    let tileRenderChain: Promise<void> = Promise.resolve();

    const ensureCanvasDimensions = (w: number, h: number) => {
      const vc = videoCanvasRef.current;
      const cc = cursorCanvasRef.current;
      if (vc && (vc.width !== w || vc.height !== h)) {
        vc.width = w;
        vc.height = h;
        setFrameSize({ w, h });
        onResolutionChange?.(w, h);
      }
      if (cc && (cc.width !== w || cc.height !== h)) {
        cc.width = w;
        cc.height = h;
      }
    };

    const redrawRemoteCursor = () => {
      const cc = cursorCanvasRef.current;
      if (!cc) return;
      const ctx = cc.getContext("2d");
      if (!ctx) return;
      ctx.clearRect(0, 0, cc.width, cc.height);
      const cur = cursorPosRef.current;
      if (!cur.visible) return;

      const px = Math.round(cur.x * cc.width);
      const py = Math.round(cur.y * cc.height);
      const shape = cursorShapesRef.current.get(cur.shapeHash);

      if (shape) {
        ctx.drawImage(shape.bitmap, px - shape.hotspotX, py - shape.hotspotY);
      } else {
        ctx.save();
        ctx.translate(px, py);
        ctx.beginPath();
        ctx.moveTo(0, 0);
        ctx.lineTo(0, 17);
        ctx.lineTo(4.5, 13);
        ctx.lineTo(8, 20);
        ctx.lineTo(10.5, 19);
        ctx.lineTo(7, 12);
        ctx.lineTo(12.5, 12);
        ctx.closePath();
        ctx.fillStyle = "#ffffff";
        ctx.fill();
        ctx.lineWidth = 1.5;
        ctx.strokeStyle = "#0f172a";
        ctx.stroke();
        ctx.restore();
      }
    };

    const scheduleCursorRedraw = () => {
      if (cursorRafPendingRef.current) return;
      cursorRafPendingRef.current = true;
      requestAnimationFrame(() => {
        cursorRafPendingRef.current = false;
        if (!disposed) {
          redrawRemoteCursor();
        }
      });
    };

    const handleVideoBinary = (bytes: Uint8Array) => {
      if (disposed || bytes.byteLength < 12) return;
      const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
      const codecId = view.getUint8(0);
      const isKeyframe = (view.getUint8(1) & 1) !== 0;
      const frameW = view.getUint16(2, true);
      const frameH = view.getUint16(4, true);
      const tileCount = view.getUint16(6, true);
      const seq = view.getUint32(8, true);

      if (codecId === 0x01) {
        ensureCanvasDimensions(frameW, frameH);
        if (!("VideoDecoder" in window)) {
          triggerH264Fallback();
          return;
        }
        if ("VideoDecoder" in window) {
          const nalSlice = bytes.subarray(12);
          const dimKey = `${frameW}x${frameH}`;
          const detectedCodec = isKeyframe
            ? extractAvcCodecStringFromAnnexB(nalSlice)
            : configuredCodec || "avc1.42E033";

          const needsReconfig =
            !h264Decoder ||
            h264Decoder.state === "closed" ||
            (isKeyframe && (configuredCodec !== detectedCodec || configuredDims !== dimKey));

          if (needsReconfig) {
            if (!isKeyframe) {
              awaitingKeyframe = true;
              void mvApi.requestKeyframe(sessionId);
              return;
            }
            if (!h264Decoder || h264Decoder.state === "closed") {
              h264Decoder = new VideoDecoder({
                output: (videoFrame) => {
                  if (disposed) {
                    videoFrame.close();
                    return;
                  }
                  h264ErrorCount = 0;
                  const vc = videoCanvasRef.current;
                  const ctx = vc?.getContext("2d", { alpha: false });
                  if (ctx && vc) {
                    ctx.imageSmoothingQuality =
                      perfModeRef.current === "low_spec" ? "low" : "high";
                    ctx.drawImage(videoFrame, 0, 0, vc.width, vc.height);
                    setHasFirstFrame(true);
                  }
                  videoFrame.close();
                },
                error: () => {
                  awaitingKeyframe = true;
                  configuredCodec = "";
                  h264ErrorCount += 1;
                  if (h264ErrorCount >= 2) {
                    triggerH264Fallback();
                  } else {
                    void mvApi.requestKeyframe(sessionId);
                  }
                },
              });
            }
            try {
              h264Decoder.configure({
                codec: detectedCodec,
                codedWidth: frameW,
                codedHeight: frameH,
                optimizeForLatency: true,
              });
              configuredCodec = detectedCodec;
              configuredDims = dimKey;
              awaitingKeyframe = false;
            } catch {
              try {
                h264Decoder.configure({
                  codec: "avc1.42E033",
                  optimizeForLatency: true,
                });
                configuredCodec = "avc1.42E033";
                configuredDims = dimKey;
                awaitingKeyframe = false;
              } catch {
                awaitingKeyframe = true;
                h264ErrorCount += 1;
                if (h264ErrorCount >= 2) {
                  triggerH264Fallback();
                }
                return;
              }
            }
          }

          if (awaitingKeyframe && !isKeyframe) {
            return;
          }

          if (h264Decoder && h264Decoder.state === "configured") {
            try {
              const chunk = new EncodedVideoChunk({
                type: isKeyframe ? "key" : "delta",
                timestamp: seq * 16_666,
                data: nalSlice,
              });
              h264Decoder.decode(chunk);
              awaitingKeyframe = false;
            } catch {
              awaitingKeyframe = true;
              h264ErrorCount += 1;
              if (h264ErrorCount >= 2) {
                triggerH264Fallback();
              } else {
                void mvApi.requestKeyframe(sessionId);
              }
            }
          }
        }
      } else if (codecId === 0x02) {
        // Giải phóng H.264 VideoDecoder ngay khi đã chuyển sang Tiles (P1-09)
        closeH264Decoder();
        // Giới hạn tối đa 2 khung delta chờ giải mã để chống tích tụ độ trễ & RAM ImageBitmap trên máy yếu (P1-09)
        if (!isKeyframe && pendingTileJobs >= 2) {
          return;
        }
        let offset = 12;
        const jobs: Array<Promise<{ x: number; y: number; bmp: ImageBitmap } | null>> = [];

        for (let i = 0; i < tileCount; i++) {
          if (offset + 12 > bytes.byteLength) break;
          const tx = view.getUint16(offset, true);
          const ty = view.getUint16(offset + 2, true);
          const payloadLen = view.getUint32(offset + 8, true);
          offset += 12;
          if (offset + payloadLen > bytes.byteLength) break;

          const jpegSlice = bytes.subarray(offset, offset + payloadLen);
          offset += payloadLen;

          const copyBuf = new Uint8Array(jpegSlice);
          const blob = new Blob([copyBuf], { type: "image/jpeg" });
          jobs.push(
            createImageBitmap(blob)
              .then((bmp) => ({ x: tx, y: ty, bmp }))
              .catch(() => null)
          );
        }

        if (jobs.length > 0) {
          pendingTileJobs += 1;
          const decodeAll = Promise.all(jobs);
          tileRenderChain = tileRenderChain
            .then(async () => {
              const decodedTiles = await decodeAll;
              if (disposed) {
                for (const item of decodedTiles) {
                  item?.bmp.close();
                }
                return;
              }
              ensureCanvasDimensions(frameW, frameH);
              const vc = videoCanvasRef.current;
              const ctx = vc?.getContext("2d", { alpha: false });
              if (ctx) {
                ctx.imageSmoothingQuality =
                  perfModeRef.current === "low_spec" ? "low" : "high";
              }
              for (const item of decodedTiles) {
                if (item) {
                  if (ctx) {
                    ctx.drawImage(item.bmp, item.x, item.y);
                  }
                  item.bmp.close();
                }
              }
              if (ctx) {
                setHasFirstFrame(true);
              }
            })
            .catch(() => {})
            .finally(() => {
              pendingTileJobs = Math.max(0, pendingTileJobs - 1);
            });
        }
      } else if (codecId === 0x03) {
        closeH264Decoder();
        if (!isKeyframe && pendingTileJobs >= 2) {
          return;
        }
        // Opcode 0x03: DirtyTilesLz4 đã được giải nén sẵn sang RGBA8 nguyên gốc ở Rust
        let offset = 12;
        const rgbaTiles: Array<{ x: number; y: number; imageData: ImageData }> = [];

        for (let i = 0; i < tileCount; i++) {
          if (offset + 12 > bytes.byteLength) break;
          const tx = view.getUint16(offset, true);
          const ty = view.getUint16(offset + 2, true);
          const tw = view.getUint16(offset + 4, true);
          const th = view.getUint16(offset + 6, true);
          const payloadLen = view.getUint32(offset + 8, true);
          offset += 12;
          if (offset + payloadLen > bytes.byteLength) break;

          const expectedLen = tw * th * 4;
          if (tw > 0 && th > 0 && payloadLen === expectedLen) {
            const rgbaCopy = new Uint8ClampedArray(
              bytes.subarray(offset, offset + payloadLen)
            );
            rgbaTiles.push({
              x: tx,
              y: ty,
              imageData: new ImageData(rgbaCopy, tw, th),
            });
          }
          offset += payloadLen;
        }

        if (rgbaTiles.length > 0) {
          pendingTileJobs += 1;
          tileRenderChain = tileRenderChain
            .then(() => {
              if (disposed) return;
              ensureCanvasDimensions(frameW, frameH);
              const vc = videoCanvasRef.current;
              const ctx = vc?.getContext("2d", { alpha: false });
              if (!ctx) return;
              for (const tile of rgbaTiles) {
                ctx.putImageData(tile.imageData, tile.x, tile.y);
              }
              setHasFirstFrame(true);
            })
            .catch(() => {})
            .finally(() => {
              pendingTileJobs = Math.max(0, pendingTileJobs - 1);
            });
        }
      }
    };

    const handleAudioBinary = (bytes: Uint8Array) => {
      audioPlayer.feedRawPacket(bytes);
    };

    const unsubCursorPos = mvApi.subscribeEvent<{
      sessionId: string;
      x: number;
      y: number;
      visible: boolean;
      shapeHash: string;
    }>("viewer:cursor-pos", (ev) => {
      if (ev.sessionId !== sessionId) return;
      cursorPosRef.current = {
        x: ev.x,
        y: ev.y,
        visible: ev.visible,
        shapeHash: ev.shapeHash,
      };
      scheduleCursorRedraw();
    });

    const unsubCursorShape = mvApi.subscribeEvent<{
      sessionId: string;
      shapeHash: string;
      width: number;
      height: number;
      hotspotX: number;
      hotspotY: number;
      rgbaBase64: string;
    }>("viewer:cursor-shape", (ev) => {
      if (ev.sessionId !== sessionId) return;
      const bin = atob(ev.rgbaBase64);
      const arr = new Uint8ClampedArray(bin.length);
      for (let i = 0; i < bin.length; i++) {
        arr[i] = bin.charCodeAt(i);
      }
      if (arr.length === ev.width * ev.height * 4 && ev.width > 0 && ev.height > 0) {
        const imgData = new ImageData(arr, ev.width, ev.height);
        void createImageBitmap(imgData).then((bmp) => {
          if (disposed) {
            bmp.close();
            return;
          }
          const cache = cursorShapesRef.current;
          const prev = cache.get(ev.shapeHash);
          if (prev) {
            prev.bitmap.close();
            cache.delete(ev.shapeHash);
          } else if (cache.size >= 16) {
            const oldestKey = cache.keys().next().value;
            if (oldestKey !== undefined) {
              cache.get(oldestKey)?.bitmap.close();
              cache.delete(oldestKey);
            }
          }
          cache.set(ev.shapeHash, {
            bitmap: bmp,
            hotspotX: ev.hotspotX,
            hotspotY: ev.hotspotY,
            width: ev.width,
            height: ev.height,
          });
          scheduleCursorRedraw();
        });
      }
    });

    void mvApi.attachSessionStreams(sessionId, handleVideoBinary, handleAudioBinary);

    const onWindowBlur = () => {
      if (!viewOnlyRef.current) {
        mvApi.sendRemoteInput(sessionId, "ReleaseAllModifiers");
      }
    };
    window.addEventListener("blur", onWindowBlur);

    return () => {
      disposed = true;
      window.removeEventListener("blur", onWindowBlur);
      unsubCursorPos();
      unsubCursorShape();
      for (const entry of cursorShapesRef.current.values()) {
        entry.bitmap.close();
      }
      cursorShapesRef.current.clear();
      if (h264Decoder && h264Decoder.state !== "closed") {
        h264Decoder.close();
      }
      audioPlayer.dispose();
    };
  }, [sessionId]);

  const computeNormalizedPoint = (
    clientX: number,
    clientY: number
  ): { x: number; y: number } | null => {
    const vc = videoCanvasRef.current;
    if (!vc) return null;
    const rect = vc.getBoundingClientRect();
    if (rect.width <= 1 || rect.height <= 1) return null;
    const x = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    const y = Math.max(0, Math.min(1, (clientY - rect.top) / rect.height));
    return { x, y };
  };

  const mapMouseButton = (btn: number): MouseBtn | null => {
    switch (btn) {
      case 0:
        return "Left";
      case 1:
        return "Middle";
      case 2:
        return "Right";
      case 3:
        return "Back";
      case 4:
        return "Forward";
      default:
        return null;
    }
  };

  const lastMoveSentRef = useRef<number>(0);

  const handleMouseMove = (e: React.MouseEvent) => {
    if (viewOnly) return;
    const now = performance.now();
    const minIntervalMs =
      perfModeRef.current === "low_spec"
        ? 16
        : perfModeRef.current === "balanced"
        ? 10
        : 8;
    if (now - lastMoveSentRef.current < minIntervalMs) return;
    lastMoveSentRef.current = now;

    const pt = computeNormalizedPoint(e.clientX, e.clientY);
    if (!pt) return;
    const ev: InputEvent = {
      MouseMove: {
        x_norm: pt.x,
        y_norm: pt.y,
        monitor_index: selectedMonitor,
      },
    };
    mvApi.sendRemoteInput(sessionId, ev);
  };

  const handleMouseDown = (e: React.MouseEvent) => {
    containerRef.current?.focus();
    audioPlayerRef.current?.unlockFromUserGesture();
    if (viewOnly) return;
    const btn = mapMouseButton(e.button);
    const pt = computeNormalizedPoint(e.clientX, e.clientY);
    if (!btn || !pt) return;
    e.preventDefault();
    mvApi.sendRemoteInput(sessionId, {
      MouseButton: {
        button: btn,
        pressed: true,
        x_norm: pt.x,
        y_norm: pt.y,
        monitor_index: selectedMonitor,
      },
    });
  };

  const handleMouseUp = (e: React.MouseEvent) => {
    if (viewOnly) return;
    const btn = mapMouseButton(e.button);
    const pt = computeNormalizedPoint(e.clientX, e.clientY);
    if (!btn || !pt) return;
    e.preventDefault();
    mvApi.sendRemoteInput(sessionId, {
      MouseButton: {
        button: btn,
        pressed: false,
        x_norm: pt.x,
        y_norm: pt.y,
        monitor_index: selectedMonitor,
      },
    });
  };

  const handleWheel = (e: React.WheelEvent) => {
    if (viewOnly) return;
    const dy = Math.round(-e.deltaY * 1.2);
    const dx = Math.round(e.deltaX * 1.2);
    if (dx === 0 && dy === 0) return;
    mvApi.sendRemoteInput(sessionId, {
      MouseWheel: {
        delta_x: Math.max(-1200, Math.min(1200, dx)),
        delta_y: Math.max(-1200, Math.min(1200, dy)),
      },
    });
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    audioPlayerRef.current?.unlockFromUserGesture();
    if (viewOnly) return;

    // Nếu bộ gõ IME / Unikey phía máy Viewer đang can thiệp ghép chữ (`Process` / `isComposing`),
    // chờ kết quả ký tự Unicode hoàn chỉnh thay vì bắn mã phím thô gây biến dạng dấu kép
    if (e.nativeEvent.isComposing || e.key === "Process") {
      return;
    }

    // Nếu sự kiện mang trực tiếp ký tự tiếng Việt có dấu / ký tự Unicode ngoài bảng ASCII từ bộ gõ máy Viewer
    const isNonAsciiPrintable =
      !e.ctrlKey &&
      !e.altKey &&
      !e.metaKey &&
      e.key !== "Dead" &&
      e.key !== "Unidentified" &&
      Array.from(e.key).length === 1 &&
      e.key.codePointAt(0)! > 127;

    if (isNonAsciiPrintable) {
      e.preventDefault();
      e.stopPropagation();
      mvApi.sendRemoteInput(sessionId, {
        UnicodeText: { text: e.key },
      });
      return;
    }

    const sc = mapDomCodeToWinScancode(e.code);
    if (sc) {
      e.preventDefault();
      e.stopPropagation();
      mvApi.sendRemoteInput(sessionId, {
        KeyScancode: {
          scancode: sc.scancode,
          extended: sc.extended,
          pressed: true,
        },
      });
    } else if (
      Array.from(e.key).length === 1 &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.metaKey
    ) {
      e.preventDefault();
      mvApi.sendRemoteInput(sessionId, {
        UnicodeText: { text: e.key },
      });
    }
  };

  const handleKeyUp = (e: React.KeyboardEvent) => {
    if (viewOnly || e.nativeEvent.isComposing || e.key === "Process") return;
    const sc = mapDomCodeToWinScancode(e.code);
    if (sc) {
      e.preventDefault();
      e.stopPropagation();
      mvApi.sendRemoteInput(sessionId, {
        KeyScancode: {
          scancode: sc.scancode,
          extended: sc.extended,
          pressed: false,
        },
      });
    }
  };

  const handleCompositionEnd = (e: React.CompositionEvent) => {
    if (viewOnly || !e.data) return;
    mvApi.sendRemoteInput(sessionId, {
      UnicodeText: { text: e.data },
    });
  };

  const ar = frameSize.w / Math.max(1, frameSize.h);
  const fitW = Math.max(1, Math.floor(Math.min(containerSize.w, containerSize.h * ar)));
  const fitH = Math.max(1, Math.floor(fitW / ar));

  return (
    <div
      ref={containerRef}
      tabIndex={0}
      onMouseMove={handleMouseMove}
      onMouseDown={handleMouseDown}
      onMouseUp={handleMouseUp}
      onWheel={handleWheel}
      onKeyDown={handleKeyDown}
      onKeyUp={handleKeyUp}
      onCompositionEnd={handleCompositionEnd}
      onContextMenu={(e) => e.preventDefault()}
      className={`relative flex-1 w-full h-full bg-slate-950 outline-none flex ${
        scaleMode === "original"
          ? "overflow-auto"
          : "items-center justify-center overflow-hidden"
      } ${viewOnly ? "cursor-default" : "cursor-none"}`}
    >
      {!hasFirstFrame && (
        <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-3 bg-mv-canvas">
          <div className="w-9 h-9 rounded-full border-2 border-mv-strong border-t-mv-accent animate-spin mv-spin-essential" />
          <p className="text-[12.5px] text-mv-secondary font-medium">
            {APP_TEXT[language].session.loadingStream}
          </p>
        </div>
      )}

      <div
        className="relative shrink-0 m-auto"
        style={
          scaleMode === "fit"
            ? {
                width: `${fitW}px`,
                height: `${fitH}px`,
              }
            : {
                width: `${frameSize.w}px`,
                height: `${frameSize.h}px`,
              }
        }
      >
        <canvas
          ref={videoCanvasRef}
          width={1920}
          height={1080}
          className="block w-full h-full bg-black"
        />
        <canvas
          ref={cursorCanvasRef}
          width={1920}
          height={1080}
          className="pointer-events-none absolute inset-0 w-full h-full"
        />
      </div>
    </div>
  );
};
