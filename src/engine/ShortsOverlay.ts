import type { CaptionSpec } from '../types';
import { getShortsSafeZone } from './timeline';

/**
 * Draws cinematic shot transitions (`fade_black`, `flash_cut`, `glitch_cut`),
 * kinetic English hook/caption overlays, and optional YouTube Shorts Safe-Zone guides.
 */
export function drawShortsOverlay(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  caption: CaptionSpec | null | undefined,
  localTime: number,
  showSafeZones: boolean,
  transition?: string | null
): void {
  const safe = getShortsSafeZone(width, height);

  if (caption) {
    const start = caption.from ?? 0;
    const end = caption.to ?? 999;
    if (localTime >= start && localTime <= end) {
      const age = localTime - start;
      const pop = Math.min(1, age / 0.16);
      const scale = 0.88 + 0.12 * Math.sin(pop * Math.PI * 0.5);
      const alpha = Math.min(1, age / 0.12);

      ctx.save();
      ctx.globalAlpha = alpha;
      const isBanner = caption.style === 'hook_banner';
      const anchorY = isBanner ? Math.round(height * 0.23) : Math.round(height * 0.67);
      const cx = safe.centerX;

      ctx.translate(cx, anchorY);
      ctx.scale(scale, scale);

      const mainFontSize = Math.round(width * (isBanner ? 0.088 : 0.074));
      const subFontSize = Math.round(width * 0.044);

      if (caption.style === 'hook_banner') {
        ctx.fillStyle = 'rgba(8, 10, 16, 0.72)';
        const boxW = safe.width * 0.94;
        const boxH = caption.subtext ? mainFontSize * 2.55 : mainFontSize * 1.5;
        roundRect(ctx, -boxW / 2, -mainFontSize * 0.92, boxW, boxH, 24);
        ctx.fill();
        ctx.strokeStyle = 'rgba(250, 204, 21, 0.88)';
        ctx.lineWidth = Math.max(2, width * 0.004);
        ctx.stroke();
      }

      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.font = `900 ${mainFontSize}px "Inter", "Segoe UI", system-ui, sans-serif`;
      ctx.lineJoin = 'round';
      ctx.lineWidth = Math.max(4, mainFontSize * 0.16);
      ctx.strokeStyle = 'rgba(0, 0, 0, 0.92)';
      ctx.strokeText(caption.text, 0, 0, safe.width * 0.9);
      ctx.fillStyle = isBanner ? '#facc15' : '#ffffff';
      ctx.fillText(caption.text, 0, 0, safe.width * 0.9);

      if (caption.subtext) {
        ctx.font = `800 ${subFontSize}px "Inter", "Segoe UI", system-ui, sans-serif`;
        ctx.lineWidth = Math.max(3, subFontSize * 0.18);
        ctx.strokeStyle = 'rgba(0, 0, 0, 0.9)';
        const subY = mainFontSize * 0.95;
        ctx.strokeText(caption.subtext, 0, subY, safe.width * 0.88);
        ctx.fillStyle = isBanner ? '#f8fafc' : '#facc15';
        ctx.fillText(caption.subtext, 0, subY, safe.width * 0.88);
      }
      ctx.restore();
    }
  }

  // Deterministic shot-entry cut transitions (0 MB VRAM)
  if (transition === 'fade_black' && localTime < 0.35) {
    const a = 1 - localTime / 0.35;
    ctx.save();
    ctx.fillStyle = `rgba(0, 0, 0, ${(a * a).toFixed(3)})`;
    ctx.fillRect(0, 0, width, height);
    ctx.restore();
  } else if (transition === 'flash_cut' && localTime < 0.18) {
    const a = Math.exp(-localTime * 18.0) * 0.85;
    ctx.save();
    ctx.fillStyle = `rgba(224, 244, 255, ${a.toFixed(3)})`;
    ctx.fillRect(0, 0, width, height);
    ctx.restore();
  } else if (transition === 'glitch_cut' && localTime < 0.22) {
    const strength = 1 - localTime / 0.22;
    ctx.save();
    for (let i = 0; i < 6; i++) {
      const y = Math.floor(((Math.sin(i * 19.7 + localTime * 71.0) * 0.5 + 0.5) * height));
      const h = Math.max(6, Math.round(height * 0.025 * strength));
      ctx.fillStyle = i % 2 === 0
        ? `rgba(56, 189, 248, ${(0.35 * strength).toFixed(3)})`
        : `rgba(239, 68, 68, ${(0.35 * strength).toFixed(3)})`;
      ctx.fillRect(0, y, width, h);
    }
    ctx.restore();
  }

  if (showSafeZones) {
    ctx.save();
    const railX = Math.round(width * 0.85);
    ctx.fillStyle = 'rgba(239, 68, 68, 0.22)';
    ctx.fillRect(railX, Math.round(height * 0.4), width - railX, Math.round(height * 0.6));
    const botY = Math.round(height * 0.80);
    ctx.fillStyle = 'rgba(239, 68, 68, 0.25)';
    ctx.fillRect(0, botY, width, height - botY);
    ctx.fillStyle = 'rgba(239, 68, 68, 0.14)';
    ctx.fillRect(0, 0, width, Math.round(height * 0.08));

    ctx.strokeStyle = 'rgba(255, 82, 82, 0.88)';
    ctx.lineWidth = Math.max(2, width * 0.004);
    ctx.setLineDash([Math.max(8, width * 0.015), Math.max(6, width * 0.01)]);
    ctx.strokeRect(safe.left, safe.top, safe.width, safe.height);

    ctx.setLineDash([]);
    ctx.fillStyle = 'rgba(255, 110, 110, 0.95)';
    ctx.font = `700 ${Math.max(12, Math.round(width * 0.024))}px monospace`;
    ctx.fillText('SHORTS SAFE ZONE', safe.left + 12, safe.top + Math.max(18, width * 0.032));
    ctx.fillText('UI RAIL', railX + 6, Math.round(height * 0.43));
    ctx.fillText('TITLE / CAPTION BAR', 24, botY + Math.max(22, width * 0.036));
    ctx.restore();
  }
}

function roundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number
): void {
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}
