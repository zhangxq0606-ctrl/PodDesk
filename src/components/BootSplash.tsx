import { useEffect, useRef } from "react";
import { BrandMark } from "./Illustrations";

type BootSplashProps = {
  ready: boolean;
  exiting: boolean;
  onSkip: () => void;
};

const TARGET_RATIO = 0.63;
const MAX_SECONDS = 38;
const REVEAL_START_MS = 340;
const REVEAL_DUR_MS = 620;
const SWEEP_START_MS = 520;
const SWEEP_DUR_MS = 1420;

const easeOutQuint = (t: number) => 1 - Math.pow(1 - Math.min(1, Math.max(0, t)), 5);
const easeInOutCubic = (t: number) =>
  t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;

type CachedBar = {
  u: number;
  x: number;
  centerX: number;
  envelope: number;
};

type RenderCache = {
  w: number;
  h: number;
  mid: number;
  maxBar: number;
  beamH: number;
  topY: number;
  fgColor: string;
  accentColor: string;
  vGrad: CanvasGradient | null;
  bars: CachedBar[];
};

function fillPill(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  if (typeof ctx.roundRect === "function") {
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, r);
    ctx.fill();
    return;
  }
  const rad = Math.min(r, w * 0.5, h * 0.5);
  ctx.beginPath();
  ctx.moveTo(x + rad, y);
  ctx.lineTo(x + w - rad, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + rad);
  ctx.lineTo(x + w, y + h - rad);
  ctx.quadraticCurveTo(x + w, y + h, x + w - rad, y + h);
  ctx.lineTo(x + rad, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - rad);
  ctx.lineTo(x, y + rad);
  ctx.quadraticCurveTo(x, y, x + rad, y);
  ctx.closePath();
  ctx.fill();
}

function buildRenderCache(
  canvas: HTMLCanvasElement,
  host: HTMLElement,
  ctx: CanvasRenderingContext2D,
): RenderCache {
  const rect = canvas.getBoundingClientRect();
  const w = Math.max(240, Math.round(rect.width));
  const h = Math.max(48, Math.round(rect.height));
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
    canvas.width = w * dpr;
    canvas.height = h * dpr;
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

  const rootStyle = getComputedStyle(document.documentElement);
  const fgColor = getComputedStyle(host).color || rootStyle.getPropertyValue("--text").trim() || "#171a20";
  const accentColor = rootStyle.getPropertyValue("--accent").trim() || fgColor;
  const mid = h * 0.5;
  const beamH = h * 0.94;
  const topY = mid - beamH * 0.5;
  const botY = mid + beamH * 0.5;

  const vGrad = ctx.createLinearGradient(0, topY, 0, botY);
  vGrad.addColorStop(0, "transparent");
  vGrad.addColorStop(0.18, accentColor);
  vGrad.addColorStop(0.82, accentColor);
  vGrad.addColorStop(1, "transparent");

  const step = 6.6;
  const bw = 2.6;
  const n = Math.max(1, Math.floor(w / step));
  const bars: CachedBar[] = new Array(n);

  for (let i = 0; i < n; i++) {
    const u = i / n;
    const c1 = 0.44 * Math.exp(-Math.pow((u - 0.19) / 0.065, 2));
    const c2 = 0.62 * Math.exp(-Math.pow((u - 0.31) / 0.055, 2));
    const main = 1.0 * Math.exp(-Math.pow((u - 0.5) / 0.085, 2));
    const c3 = 0.52 * Math.exp(-Math.pow((u - 0.72) / 0.06, 2));
    const c4 = 0.34 * Math.exp(-Math.pow((u - 0.85) / 0.05, 2));
    const env = 0.1 + Math.min(1, c1 + c2 + main + c3 + c4);
    const edgeFade = Math.pow(Math.sin(u * Math.PI), 0.58);
    bars[i] = {
      u,
      x: i * step + 1,
      centerX: i * step + 1 + bw * 0.5,
      envelope: env * edgeFade,
    };
  }

  return {
    w,
    h,
    mid,
    maxBar: h * 0.82,
    beamH,
    topY,
    fgColor,
    accentColor,
    vGrad,
    bars,
  };
}

function drawCachedWave(
  ctx: CanvasRenderingContext2D,
  cache: RenderCache,
  ratio: number,
  reveal: number,
  phase: number,
) {
  const { w, h, mid, maxBar, beamH, topY, fgColor, accentColor, vGrad, bars } = cache;
  const bw = 2.6;
  const phX = ratio * w;

  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = fgColor;
  ctx.globalAlpha = 0.075 * reveal;
  ctx.fillRect(0, mid - 0.5, w, 1);

  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i];
    const barAppear = Math.min(1, Math.max(0, reveal * 1.25 - bar.u * 0.25));
    if (barAppear <= 0.01) continue;
    if (ratio > 0.01 && Math.abs(bar.centerX - phX) < 5.2) continue;

    const dist = bar.u - ratio;
    const nearPh = ratio > 0.01 ? Math.exp(-dist * dist * 225) : 0;
    const trail = dist <= 0 && ratio > 0.01 ? Math.exp(dist * 5.5) : 0;

    const syllabic =
      0.56 +
      0.44 *
        Math.pow(
          Math.abs(
            Math.sin(i * 0.53 + 0.3) * 0.55 +
              Math.cos(i * 1.18 - phase * 1.1) * 0.27 +
              Math.sin(i * 0.24 + phase * 1.8) * 0.18,
          ),
          0.78,
        );
    const speakBoost = 1 + nearPh * 0.28 * (0.85 + 0.15 * Math.sin(phase * 3.5 + i * 0.5));
    let barH = (3 + bar.envelope * syllabic * h * 0.78) * speakBoost * easeOutQuint(barAppear);
    if (barH > maxBar) barH = maxBar;

    const y = mid - barH * 0.5;
    const rad = Math.min(1.3, barH * 0.5);

    if (ratio > 0.005 && bar.u <= ratio) {
      ctx.fillStyle = accentColor;
      ctx.globalAlpha = 0.7 + trail * 0.24 + nearPh * 0.06;
    } else {
      ctx.fillStyle = fgColor;
      ctx.globalAlpha = 0.16 + bar.envelope * syllabic * 0.14 + nearPh * 0.12;
    }
    fillPill(ctx, bar.x, y, bw, barH, rad);
  }

  if (ratio > 0.01 && vGrad) {
    ctx.globalAlpha = 0.92;
    ctx.fillStyle = vGrad;
    fillPill(ctx, phX - 0.85, topY, 1.7, beamH, 0.85);

    ctx.globalAlpha = 0.95;
    ctx.fillStyle = accentColor;
    ctx.beginPath();
    ctx.arc(phX, mid, 2.4, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.globalAlpha = 1;
}

/** Layered editorial waveform splash shown on each cold launch until the workspace fades in. */
export function BootSplash({ ready, exiting, onSkip }: BootSplashProps) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const tcRef = useRef<HTMLSpanElement | null>(null);

  useEffect(() => {
    if (!ready || exiting) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        e.stopPropagation();
        onSkip();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [ready, exiting, onSkip]);

  useEffect(() => {
    const host = hostRef.current;
    const canvas = canvasRef.current;
    if (!host || !canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    let cache = buildRenderCache(canvas, host, ctx);
    const rebuild = () => {
      cache = buildRenderCache(canvas, host, ctx);
    };

    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(rebuild) : null;
    ro?.observe(canvas);
    const mo =
      typeof MutationObserver === "function"
        ? new MutationObserver(rebuild)
        : null;
    mo?.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme", "data-palette"],
    });

    const reduced = Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
    if (reduced) {
      drawCachedWave(ctx, cache, TARGET_RATIO, 1, 0.8);
      if (tcRef.current) tcRef.current.textContent = `00:${String(MAX_SECONDS).padStart(2, "0")}`;
      return () => {
        ro?.disconnect();
        mo?.disconnect();
      };
    }

    let raf = 0;
    const start = performance.now();
    let lastTs = start;
    let phase = 0.8;
    let lastSec = -1;

    const tick = (now: number) => {
      const dt = Math.min(0.05, (now - lastTs) / 1000);
      lastTs = now;
      phase += dt * 0.95;

      const elapsed = now - start;
      const revealP = easeOutQuint((elapsed - REVEAL_START_MS) / REVEAL_DUR_MS);
      const sweepP = easeInOutCubic(
        Math.min(1, Math.max(0, (elapsed - SWEEP_START_MS) / SWEEP_DUR_MS)),
      );
      const ratio = sweepP * TARGET_RATIO;

      const sec = Math.round(sweepP * MAX_SECONDS);
      if (sec !== lastSec && tcRef.current) {
        lastSec = sec;
        tcRef.current.textContent = `00:${String(sec).padStart(2, "0")}`;
      }

      drawCachedWave(ctx, cache, ratio, revealP, phase);
      raf = requestAnimationFrame(tick);
    };

    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      ro?.disconnect();
      mo?.disconnect();
    };
  }, []);

  return (
    <div
      ref={hostRef}
      className={`boot-splash${exiting ? " is-exiting" : ""}`}
      role="status"
      aria-live="polite"
      aria-label="PodDesk 正在进入工作台"
      onClick={ready && !exiting ? onSkip : undefined}
    >
      <div className="boot-stage">
        <div className="boot-brand">
          <BrandMark className="boot-mark" />
          <div className="boot-title">PodDesk</div>
        </div>
        <div className="boot-wave-wrap">
          <canvas ref={canvasRef} className="boot-wave-canvas" aria-hidden />
        </div>
        <div className="boot-foot">
          <span ref={tcRef} className="boot-tc">
            00:00
          </span>
          <span className="boot-quote">让 AI 陪你，慢慢理解长内容</span>
        </div>
      </div>
      <div className="boot-sig-wrap" aria-label="by 比特海盗">
        <div className="boot-sig-inner">
          <div className="boot-sig-line" aria-hidden />
          <div className="boot-sig-row">
            <span className="boot-sig-by">by</span>
            <span className="boot-sig-name">比特海盗</span>
          </div>
        </div>
      </div>
      {!ready && <p className="boot-status">正在连接工作台…</p>}
    </div>
  );
}
