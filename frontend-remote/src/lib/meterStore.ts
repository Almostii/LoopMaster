import type { MeterEntry } from "./protocol";

export type MeterOrientation = "vertical" | "horizontal";

type MeterLevel = "" | "hot" | "clip";

interface MeterTarget {
  norm: number;
  peakDb: number;
}

interface MeterSubscriber {
  sendId: string;
  el: HTMLElement;
  orientation: MeterOrientation;
  current: number;
  lastWritten: number;
  lastLevel: MeterLevel;
}

const MIN_DBFS = -60;
const HOT_DBFS = -6;
const CLIP_DBFS = -1;
const ATTACK = 0.6;
const RELEASE = 0.14;
const SETTLE_EPS = 0.0015;
const REDUCED_MOTION_MIN_INTERVAL_MS = 250;

function dbfsToNorm(db: number): number {
  if (!Number.isFinite(db) || db <= MIN_DBFS) return 0;
  if (db >= 0) return 1;
  return (db - MIN_DBFS) / -MIN_DBFS;
}

function classifyLevel(peakDb: number, active: boolean): MeterLevel {
  if (!active || !Number.isFinite(peakDb)) return "";
  if (peakDb >= CLIP_DBFS) return "clip";
  if (peakDb >= HOT_DBFS) return "hot";
  return "";
}

function writeElement(sub: MeterSubscriber, norm: number, level: MeterLevel): void {
  const clamped = norm <= SETTLE_EPS ? 0 : norm >= 0.999 ? 1 : norm;
  if (Math.abs(clamped - sub.lastWritten) > 0.001 || (clamped === 0 && sub.lastWritten !== 0)) {
    sub.lastWritten = clamped;
    const rounded = clamped === 0 ? "0" : clamped.toFixed(4);
    sub.el.style.transform =
      sub.orientation === "vertical" ? `scaleY(${rounded})` : `scaleX(${rounded})`;
  }
  if (level !== sub.lastLevel) {
    sub.lastLevel = level;
    if (level === "") {
      sub.el.removeAttribute("data-level");
    } else {
      sub.el.setAttribute("data-level", level);
    }
  }
}

/**
 * 30 Hz 二进制电平直驱存储：
 * 绕过 React state，单一共享 requestAnimationFrame 循环直接写 DOM transform，
 * 并在无订阅者、页面不可见或电平完全回落至 0 时自动休眠。
 */
class MeterStore {
  private targets = new Map<string, MeterTarget>();
  private subscribers = new Set<MeterSubscriber>();
  private rafId: number | null = null;
  private lastReducedFlushAt = 0;
  private reducedMotionQuery: MediaQueryList | null = null;
  private listening = false;

  private ensureEnvListeners(): void {
    if (this.listening || typeof window === "undefined") return;
    this.listening = true;
    this.reducedMotionQuery = window.matchMedia?.("(prefers-reduced-motion: reduce)") ?? null;
    document.addEventListener("visibilitychange", this.handleVisibilityChange);
  }

  private handleVisibilityChange = (): void => {
    if (document.hidden) {
      this.stopLoop();
    } else if (this.subscribers.size > 0 && !this.isReducedMotion()) {
      this.startLoop();
    }
  };

  private isReducedMotion(): boolean {
    return this.reducedMotionQuery?.matches ?? false;
  }

  private startLoop(): void {
    if (this.rafId !== null || typeof window === "undefined") return;
    if (document.hidden || this.subscribers.size === 0 || this.isReducedMotion()) return;
    this.rafId = window.requestAnimationFrame(this.tick);
  }

  private stopLoop(): void {
    if (this.rafId !== null) {
      window.cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
  }

  private flushReducedMotion(force = false): void {
    const now = performance.now();
    if (!force && now - this.lastReducedFlushAt < REDUCED_MOTION_MIN_INTERVAL_MS) return;
    this.lastReducedFlushAt = now;
    for (const sub of this.subscribers) {
      const target = this.targets.get(sub.sendId);
      const norm = target?.norm ?? 0;
      const level = classifyLevel(target?.peakDb ?? -120, norm > 0);
      sub.current = norm;
      writeElement(sub, norm, level);
    }
  }

  private tick = (): void => {
    this.rafId = null;
    if (document.hidden || this.subscribers.size === 0 || this.isReducedMotion()) {
      return;
    }

    let keepRunning = false;
    for (const sub of this.subscribers) {
      const target = this.targets.get(sub.sendId);
      const desired = target?.norm ?? 0;
      const coeff = desired > sub.current ? ATTACK : RELEASE;
      const next = sub.current + (desired - sub.current) * coeff;
      const settled = next <= SETTLE_EPS && desired === 0 ? 0 : Math.abs(desired - next) <= SETTLE_EPS ? desired : next;
      sub.current = settled;

      const level = classifyLevel(target?.peakDb ?? -120, settled > SETTLE_EPS && desired > 0);
      writeElement(sub, settled, level);

      if (settled > SETTLE_EPS || desired > SETTLE_EPS) {
        keepRunning = true;
      }
    }

    if (keepRunning) {
      this.rafId = window.requestAnimationFrame(this.tick);
    }
  };

  update(entries: MeterEntry[]): void {
    this.ensureEnvListeners();
    if (entries.length === 0) {
      this.targets.clear();
    } else {
      const seen = new Set<string>();
      for (const entry of entries) {
        seen.add(entry.id);
        const peakDb = Number.isFinite(entry.peak_db) ? entry.peak_db : -120;
        const norm = dbfsToNorm(peakDb);
        this.targets.set(entry.id, { norm, peakDb });
      }
      for (const key of this.targets.keys()) {
        if (!seen.has(key)) {
          this.targets.delete(key);
        }
      }
    }

    if (this.subscribers.size === 0 || document.hidden) return;
    if (this.isReducedMotion()) {
      this.flushReducedMotion(false);
    } else {
      this.startLoop();
    }
  }

  clear(): void {
    this.targets.clear();
    this.stopLoop();
    for (const sub of this.subscribers) {
      sub.current = 0;
      writeElement(sub, 0, "");
    }
  }

  subscribe(
    sendId: string,
    el: HTMLElement,
    orientation: MeterOrientation,
    suppressed = false,
  ): () => void {
    this.ensureEnvListeners();
    if (suppressed) {
      el.style.transform = orientation === "vertical" ? "scaleY(0)" : "scaleX(0)";
      el.removeAttribute("data-level");
      return () => undefined;
    }

    const sub: MeterSubscriber = {
      sendId,
      el,
      orientation,
      current: 0,
      lastWritten: -1,
      lastLevel: "",
    };
    writeElement(sub, 0, "");
    this.subscribers.add(sub);

    const target = this.targets.get(sendId);
    if (this.isReducedMotion()) {
      const norm = target?.norm ?? 0;
      sub.current = norm;
      writeElement(sub, norm, classifyLevel(target?.peakDb ?? -120, norm > 0));
    } else if (target && target.norm > 0 && !document.hidden) {
      this.startLoop();
    }

    return () => {
      this.subscribers.delete(sub);
      sub.current = 0;
      writeElement(sub, 0, "");
      if (this.subscribers.size === 0) {
        this.stopLoop();
      }
    };
  }
}

export const meterStore = new MeterStore();
