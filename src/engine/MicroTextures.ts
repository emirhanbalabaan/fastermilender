import * as THREE from 'three';

type TextureKind = 'wood' | 'asphalt' | 'plaster' | 'fabric';

interface TexturePair {
  normalMap: THREE.DataTexture;
  roughnessMap: THREE.DataTexture;
}

const cache = new Map<TextureKind, TexturePair>();

function hash2d(x: number, y: number, seed: number): number {
  const n = Math.sin(x * 127.1 + y * 311.7 + seed * 74.7) * 43758.5453123;
  return n - Math.floor(n);
}

function sampleHeight(kind: TextureKind, x: number, y: number, size: number): number {
  const u = x / size;
  const v = y / size;
  if (kind === 'wood') {
    const plank = Math.floor(u * 4);
    const edge = Math.min((u * 4) % 1, 1 - ((u * 4) % 1));
    const groove = edge < 0.03 ? -0.45 : 0;
    const grain = Math.sin(v * Math.PI * 10 + Math.sin(u * Math.PI * 22 + plank) * 0.6) * 0.18;
    return 0.55 + groove + grain + (hash2d(x, y, 11) - 0.5) * 0.08;
  }
  if (kind === 'asphalt') {
    const speck = hash2d(x, y, 23);
    const coarse = Math.sin(u * Math.PI * 8) * Math.cos(v * Math.PI * 6) * 0.14;
    return 0.45 + coarse + (speck - 0.5) * 0.32;
  }
  if (kind === 'fabric') {
    const weave = Math.sin(u * Math.PI * 64) * 0.16 + Math.sin(v * Math.PI * 64) * 0.16;
    return 0.5 + weave + (hash2d(x, y, 37) - 0.5) * 0.08;
  }
  // plaster / brick wall micro-grain
  const stucco =
    Math.sin(u * Math.PI * 6 + v * 2.1) * 0.08 +
    Math.cos(v * Math.PI * 8 - u * 1.9) * 0.08;
  return 0.52 + stucco + (hash2d(x, y, 53) - 0.5) * 0.16;
}

function getOrBuildPair(kind: TextureKind): TexturePair {
  const existing = cache.get(kind);
  if (existing) return existing;

  const size = 256;
  const heights = new Float32Array(size * size);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      heights[y * size + x] = Math.max(0, Math.min(1, sampleHeight(kind, x, y, size)));
    }
  }

  const normalData = new Uint8Array(size * size * 4);
  const roughData = new Uint8Array(size * size * 4);
  const strength = kind === 'asphalt' ? 2.4 : kind === 'wood' ? 1.8 : kind === 'fabric' ? 1.4 : 1.2;

  for (let y = 0; y < size; y++) {
    const ym = (y - 1 + size) % size;
    const yp = (y + 1) % size;
    for (let x = 0; x < size; x++) {
      const xm = (x - 1 + size) % size;
      const xp = (x + 1) % size;
      const dx = (heights[y * size + xp] - heights[y * size + xm]) * strength;
      const dy = (heights[yp * size + x] - heights[ym * size + x]) * strength;
      const len = Math.hypot(dx, dy, 1.0);
      const idx = (y * size + x) * 4;
      normalData[idx] = Math.round((-dx / len * 0.5 + 0.5) * 255);
      normalData[idx + 1] = Math.round((-dy / len * 0.5 + 0.5) * 255);
      normalData[idx + 2] = Math.round((1.0 / len * 0.5 + 0.5) * 255);
      normalData[idx + 3] = 255;

      const hVal = heights[y * size + x];
      const rVal =
        kind === 'asphalt'
          ? Math.round((0.18 + hVal * 0.55) * 255) // wet glossy puddles + rough aggregate
          : kind === 'wood'
            ? Math.round((0.35 + hVal * 0.42) * 255)
            : Math.round((0.60 + hVal * 0.35) * 255);
      roughData[idx] = rVal;
      roughData[idx + 1] = rVal;
      roughData[idx + 2] = rVal;
      roughData[idx + 3] = 255;
    }
  }

  const normalMap = new THREE.DataTexture(normalData, size, size, THREE.RGBAFormat);
  normalMap.wrapS = THREE.RepeatWrapping;
  normalMap.wrapT = THREE.RepeatWrapping;
  normalMap.repeat.set(3, 3);
  normalMap.userData.sharedCache = true;
  normalMap.needsUpdate = true;

  const roughnessMap = new THREE.DataTexture(roughData, size, size, THREE.RGBAFormat);
  roughnessMap.wrapS = THREE.RepeatWrapping;
  roughnessMap.wrapT = THREE.RepeatWrapping;
  roughnessMap.repeat.set(3, 3);
  roughnessMap.userData.sharedCache = true;
  roughnessMap.needsUpdate = true;

  const pair = { normalMap, roughnessMap };
  cache.set(kind, pair);
  return pair;
}

function classifyMaterial(name: string): TextureKind | null {
  const n = name.toLowerCase();
  if (n.includes('wood') || n.includes('floor') || n.includes('door')) return 'wood';
  if (n.includes('asphalt') || n.includes('road')) return 'asphalt';
  if (n.includes('wall') || n.includes('brick') || n.includes('plaster')) return 'plaster';
  if (n.includes('jacket') || n.includes('cloth') || n.includes('trousers')) return 'fabric';
  return null;
}

/**
 * Applies cached procedural PBR normal/roughness micro-detail maps (~2 MB total VRAM across all surfaces)
 * only to materials lacking authored textures, preserving imported 3D assets faithfully.
 */
export function applyMicroTexturesToObject(root: THREE.Object3D): void {
  root.traverse((child) => {
    if (!(child instanceof THREE.Mesh)) return;
    const mats = Array.isArray(child.material) ? child.material : [child.material];
    for (const m of mats) {
      if (!(m instanceof THREE.MeshStandardMaterial)) continue;
      if (m.normalMap || m.roughnessMap) continue;
      const kind = classifyMaterial(m.name);
      if (!kind) continue;
      const pair = getOrBuildPair(kind);
      m.normalMap = pair.normalMap;
      m.normalScale = new THREE.Vector2(
        kind === 'asphalt' ? 0.55 : 0.35,
        kind === 'asphalt' ? 0.55 : 0.35
      );
      m.roughnessMap = pair.roughnessMap;
      m.needsUpdate = true;
    }
  });
}

export function disposeMicroTextures(): void {
  for (const pair of cache.values()) {
    pair.normalMap.dispose();
    pair.roughnessMap.dispose();
  }
  cache.clear();
}
