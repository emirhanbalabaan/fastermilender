import type { VoiceTrack, WordTiming } from '../types';

const FONT = 'Fastermilender Caption';
let fontReady: Promise<void> | null = null;

/** Loads the caption font once; rendering must wait for it or the first frames fall back to a system font. */
export function loadCaptionFont(): Promise<void> {
  fontReady ??= new FontFace(FONT, 'url(/fonts/Montserrat.ttf)', { weight: '100 900' }).load().then(
    (face) => void document.fonts.add(face),
    (err) => console.warn('Caption font did not load, a system font is used:', err)
  );
  return fontReady;
}

const clean = (s: string): string => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');

/** The word on screen at `t` seconds of the voice, or null in a pause. */
export function activeWord(words: WordTiming[], t: number): WordTiming | null {
  let i = -1;
  for (let k = 0; k < words.length && words[k].s - 0.03 <= t; k++) i = k;
  if (i < 0) return null;
  const word = words[i];
  const next = words[i + 1];
  const end = next && next.s - word.e < 0.5 ? next.s - 0.03 : word.e + 0.25;
  return t > end ? null : word;
}

/** One big word at a time, in the balaban-shorts style. */
export function drawWordCaptions(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  voice: VoiceTrack | null | undefined,
  globalTime: number
): void {
  if (!voice?.words?.length || voice.captions === false) return;
  const t = globalTime - (voice.at ?? 0);
  const word = activeWord(voice.words, t);
  if (!word) return;
  const text = word.w.replace(/[.,!?;:"“”]/g, '').toUpperCase();
  const age = Math.min(1, Math.max(0, (t - word.s) / 0.1));
  const pop = 1 + 0.18 * Math.pow(1 - age, 3);
  const k = width / 1080;

  ctx.save();
  ctx.translate(width / 2, height * 0.67);
  ctx.scale(pop, pop);
  let size = 104 * k;
  ctx.font = `900 ${size}px "${FONT}", "Segoe UI", sans-serif`;
  const widest = ctx.measureText(text).width * 1.18;
  if (widest > width * 0.78) {
    size *= (width * 0.78) / widest;
    ctx.font = `900 ${size}px "${FONT}", "Segoe UI", sans-serif`;
  }
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.lineJoin = 'round';
  ctx.lineWidth = 20 * k;
  ctx.strokeStyle = '#000';
  ctx.strokeText(text, 0, 0);
  const emphasised = voice.emphasis?.some((e) => clean(e) === clean(word.w));
  ctx.fillStyle = emphasised ? '#ffd23f' : '#fff';
  ctx.fillText(text, 0, 0);
  ctx.restore();
}
