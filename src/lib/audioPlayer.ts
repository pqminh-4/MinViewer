/**
 * Bộ phát âm thanh hệ thống thời gian thực độ trễ cực thấp (< 35ms) dựa trên WebAudio API.
 * Nhận các khung nhị phân PCM16 Stereo đã giải nén từ kênh nhị phân của Tauri.
 */
export class RemoteAudioPlayer {
  private ctx: AudioContext | null = null;
  private gainNode: GainNode | null = null;
  private nextPlayTime = 0;
  private muted = false;
  private volume = 0.9;

  private ensureContext(sampleRate: number): AudioContext {
    if (!this.ctx) {
      this.ctx = new AudioContext({
        latencyHint: "interactive",
        sampleRate,
      });
      this.gainNode = this.ctx.createGain();
      this.gainNode.gain.value = this.muted ? 0 : this.volume;
      this.gainNode.connect(this.ctx.destination);
    }
    if (this.ctx.state === "suspended") {
      void this.ctx.resume().catch(() => {});
    }
    return this.ctx;
  }

  /**
   * Mở khóa WebAudio API ngay khi người dùng tương tác chuột/phím trên cửa sổ phiên
   */
  public unlockFromUserGesture(): void {
    if (this.muted) return;
    const ctx = this.ensureContext(48_000);
    if (ctx.state === "suspended") {
      void ctx.resume().catch(() => {});
    }
  }

  public setMuted(muted: boolean): void {
    this.muted = muted;
    if (this.gainNode) {
      this.gainNode.gain.value = muted ? 0 : this.volume;
    }
    if (!muted && this.ctx?.state === "suspended") {
      void this.ctx.resume().catch(() => {});
    }
  }

  public setVolume(vol: number): void {
    this.volume = Math.max(0, Math.min(1, vol));
    if (this.gainNode && !this.muted) {
      this.gainNode.gain.value = this.volume;
    }
  }

  public feedRawPacket(raw: Uint8Array): void {
    if (this.muted || raw.byteLength < 10) return;

    const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    const sampleRate = view.getUint32(0, true);
    const channels = Math.max(1, view.getUint16(4, true));
    const frameCount = view.getUint16(6, true);
    if (frameCount === 0 || raw.byteLength < 8 + frameCount * channels * 2) {
      return;
    }

    const ctx = this.ensureContext(sampleRate);
    if (!this.gainNode || ctx.state !== "running") return;

    const audioBuf = ctx.createBuffer(channels, frameCount, sampleRate);
    let offset = 8;

    if (channels === 2) {
      const left = audioBuf.getChannelData(0);
      const right = audioBuf.getChannelData(1);
      for (let i = 0; i < frameCount; i++) {
        left[i] = view.getInt16(offset, true) / 32768;
        right[i] = view.getInt16(offset + 2, true) / 32768;
        offset += 4;
      }
    } else {
      const ch0 = audioBuf.getChannelData(0);
      for (let i = 0; i < frameCount; i++) {
        ch0[i] = view.getInt16(offset, true) / 32768;
        offset += 2;
      }
    }

    const src = ctx.createBufferSource();
    src.buffer = audioBuf;
    src.connect(this.gainNode);

    const now = ctx.currentTime;
    if (this.nextPlayTime < now || this.nextPlayTime - now > 0.075) {
      this.nextPlayTime = now + 0.015;
    }
    src.start(this.nextPlayTime);
    this.nextPlayTime += audioBuf.duration;
  }

  public dispose(): void {
    if (this.ctx) {
      void this.ctx.close().catch(() => {});
      this.ctx = null;
      this.gainNode = null;
    }
  }
}
