import { useEffect, useRef, useState } from 'react';

interface HistogramProps {
  imageUrl?: string;
}

interface HistogramStats {
  shadowClipPct: number;
  highlightClipPct: number;
}

const LOGICAL_W = 280;
const LOGICAL_H = 84;

function readHistogramScale(): 'lin' | 'log' {
  try {
    return window.localStorage.getItem('eridani.histogram.scale') === 'log' ? 'log' : 'lin';
  } catch {
    return 'lin';
  }
}

export function Histogram({ imageUrl }: HistogramProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [stats, setStats] = useState<HistogramStats | null>(null);
  const [scale, setScale] = useState<'lin' | 'log'>(() => readHistogramScale());

  useEffect(() => {
    try {
      window.localStorage.setItem('eridani.histogram.scale', scale);
    } catch {
      // ignore storage errors
    }
  }, [scale]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(LOGICAL_W * dpr);
    canvas.height = Math.round(LOGICAL_H * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, LOGICAL_W, LOGICAL_H);

    if (!imageUrl) {
      setStats(null);
      return;
    }

    let cancelled = false;
    let rafId: number | null = null;
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      if (cancelled) return;
      rafId = window.requestAnimationFrame(() => {
        if (cancelled) return;
        try {
          const sampleW = Math.min(256, img.naturalWidth || 256);
          const aspect =
            img.naturalWidth > 0 && img.naturalHeight > 0
              ? img.naturalHeight / img.naturalWidth
              : 0.67;
          const sampleH = Math.max(1, Math.round(sampleW * aspect));
          const off = document.createElement('canvas');
          off.width = sampleW;
          off.height = sampleH;
          const offCtx = off.getContext('2d', { willReadFrequently: true });
          if (!offCtx) return;
          offCtx.drawImage(img, 0, 0, sampleW, sampleH);
          const { data } = offCtx.getImageData(0, 0, sampleW, sampleH);

          const rBins = new Uint32Array(256);
          const gBins = new Uint32Array(256);
          const bBins = new Uint32Array(256);
          const lBins = new Uint32Array(256);

          const totalPixels = sampleW * sampleH;
          if (totalPixels === 0) return;

          for (let i = 0; i < data.length; i += 4) {
            const r = data[i];
            const g = data[i + 1];
            const b = data[i + 2];
            const l = Math.min(255, Math.max(0, Math.round(0.2126 * r + 0.7152 * g + 0.0722 * b)));
            rBins[r] += 1;
            gBins[g] += 1;
            bBins[b] += 1;
            lBins[l] += 1;
          }

          const shadowClipPct = ((lBins[0] + lBins[1]) / totalPixels) * 100;
          const highlightClipPct = ((lBins[254] + lBins[255]) / totalPixels) * 100;
          setStats({ shadowClipPct, highlightClipPct });

          let maxBin = 0;
          for (let i = 2; i <= 253; i += 1) {
            if (rBins[i] > maxBin) maxBin = rBins[i];
            if (gBins[i] > maxBin) maxBin = gBins[i];
            if (bBins[i] > maxBin) maxBin = bBins[i];
            if (lBins[i] > maxBin) maxBin = lBins[i];
          }
          if (maxBin === 0) {
            for (let i = 0; i < 256; i += 1) {
              if (rBins[i] > maxBin) maxBin = rBins[i];
              if (gBins[i] > maxBin) maxBin = gBins[i];
              if (bBins[i] > maxBin) maxBin = bBins[i];
              if (lBins[i] > maxBin) maxBin = lBins[i];
            }
          }
          if (maxBin === 0) return;

          ctx.clearRect(0, 0, LOGICAL_W, LOGICAL_H);

          // Subtle 5-stop vertical guide lines
          ctx.strokeStyle = 'rgba(255, 255, 255, 0.07)';
          ctx.lineWidth = 1;
          for (let s = 1; s <= 4; s += 1) {
            const x = Math.round((LOGICAL_W * s) / 5) + 0.5;
            ctx.beginPath();
            ctx.moveTo(x, 0);
            ctx.lineTo(x, LOGICAL_H);
            ctx.stroke();
          }

          const useLog = scale === 'log';
          const denom = useLog ? Math.log1p(maxBin) : maxBin;

          const drawChannel = (bins: Uint32Array, fill: string, stroke?: string) => {
            ctx.beginPath();
            ctx.moveTo(0, LOGICAL_H);
            for (let i = 0; i < 256; i += 1) {
              const x = (i / 255) * LOGICAL_W;
              const raw = useLog ? Math.log1p(bins[i]) : bins[i];
              const norm = Math.min(1, raw / denom);
              const y = LOGICAL_H - norm * (LOGICAL_H - 4);
              ctx.lineTo(x, y);
            }
            ctx.lineTo(LOGICAL_W, LOGICAL_H);
            ctx.closePath();
            if (fill) {
              ctx.fillStyle = fill;
              ctx.fill();
            }
            if (stroke) {
              ctx.strokeStyle = stroke;
              ctx.lineWidth = 1.25;
              ctx.stroke();
            }
          };

          ctx.globalCompositeOperation = 'screen';
          drawChannel(rBins, 'rgba(224, 93, 93, 0.42)');
          drawChannel(gBins, 'rgba(79, 184, 135, 0.42)');
          drawChannel(bBins, 'rgba(90, 158, 224, 0.42)');
          ctx.globalCompositeOperation = 'source-over';
          drawChannel(lBins, '', 'rgba(235, 238, 245, 0.78)');
        } catch {
          if (!cancelled) setStats(null);
        }
      });
    };
    img.onerror = () => {
      if (!cancelled) setStats(null);
    };
    img.src = imageUrl;

    return () => {
      cancelled = true;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
    };
  }, [imageUrl, scale]);

  const shadowWarn = stats !== null && stats.shadowClipPct >= 0.5;
  const highlightWarn = stats !== null && stats.highlightClipPct >= 0.5;

  return (
    <div className="histogram-card">
      <div className="histogram-header-row">
        <span className="histogram-label">Histogram</span>
        <div className="histogram-scale-toggle" role="group" aria-label="Histogram scale">
          <button
            type="button"
            className={`histogram-scale-btn ${scale === 'lin' ? 'active' : ''}`}
            onClick={() => setScale('lin')}
          >
            Lin
          </button>
          <button
            type="button"
            className={`histogram-scale-btn ${scale === 'log' ? 'active' : ''}`}
            onClick={() => setScale('log')}
          >
            Log
          </button>
        </div>
      </div>
      <canvas ref={canvasRef} className="histogram-canvas" aria-label="RGB and luminance histogram" />
      {stats && (
        <div className="histogram-meta">
          {shadowWarn ? (
            <span className="histogram-clip-warn">Shadow clip {stats.shadowClipPct.toFixed(1)}%</span>
          ) : highlightWarn ? (
            <span style={{ color: 'var(--text-muted)' }}>Shadows ok</span>
          ) : (
            <span style={{ color: 'var(--text-muted)' }}>Balanced exposure</span>
          )}
          {highlightWarn && (
            <span className="histogram-clip-warn">
              Highlight clip {stats.highlightClipPct.toFixed(1)}%
            </span>
          )}
        </div>
      )}
    </div>
  );
}
