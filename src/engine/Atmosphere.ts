import * as THREE from 'three';
import type { AtmosphereSpec } from '../types';
import { evaluateWeatherState } from './timeline';

export interface AtmospherePalette {
  bg: number;
  fogColor: number;
  hemiSky: number;
  hemiGround: number;
  keyColor: number;
  keyIntensity: number;
  rimColor: number;
  rimIntensity: number;
  beamColor: number;
}

const PALETTES: Record<string, AtmospherePalette> = {
  cold_night: {
    bg: 0x070b14,
    fogColor: 0x0a101f,
    hemiSky: 0x45608a,
    hemiGround: 0x101318,
    keyColor: 0x9ec5ff,
    keyIntensity: 2.3,
    rimColor: 0x3b82f6,
    rimIntensity: 2.8,
    beamColor: 0x7cb3ff,
  },
  warm_noir: {
    bg: 0x120d09,
    fogColor: 0x1a120c,
    hemiSky: 0x8a6b4e,
    hemiGround: 0x1c140e,
    keyColor: 0xffd29d,
    keyIntensity: 2.6,
    rimColor: 0xf59e0b,
    rimIntensity: 2.2,
    beamColor: 0xffc670,
  },
  fluorescent_liminal: {
    bg: 0x0d1512,
    fogColor: 0x121d19,
    hemiSky: 0x8ec4b0,
    hemiGround: 0x19211d,
    keyColor: 0xdcf7e8,
    keyIntensity: 2.4,
    rimColor: 0x34d399,
    rimIntensity: 1.5,
    beamColor: 0xb6f5d8,
  },
  moonlit_fog: {
    bg: 0x090f18,
    fogColor: 0x162233,
    hemiSky: 0x7a96bd,
    hemiGround: 0x181f29,
    keyColor: 0xd8e7ff,
    keyIntensity: 2.1,
    rimColor: 0x93c5fd,
    rimIntensity: 2.4,
    beamColor: 0xc2ddff,
  },
  emergency_red: {
    bg: 0x140507,
    fogColor: 0x22080a,
    hemiSky: 0x7f1d1d,
    hemiGround: 0x1a0909,
    keyColor: 0xff6b6b,
    keyIntensity: 2.6,
    rimColor: 0xef4444,
    rimIntensity: 3.4,
    beamColor: 0xff4444,
  },
};

export interface AtmosphereHandle {
  hemiLight: THREE.HemisphereLight;
  keyLight: THREE.DirectionalLight;
  rimLight: THREE.DirectionalLight;
  beamsGroup: THREE.Group;
  particles: THREE.Points;
  apply: (scene: THREE.Scene, spec: AtmosphereSpec, localTime: number) => void;
  dispose: () => void;
}

const PARTICLE_COUNT = 280;

function seeded(i: number, salt: number): number {
  const x = Math.sin(i * 127.1 + salt * 311.7) * 43758.5453123;
  return x - Math.floor(x);
}

/**
 * Zero-VRAM volumetric light beam cone using an additive Fresnel GLSL ShaderMaterial.
 */
function createLightBeamMesh(colorHex: number): THREE.Mesh {
  const geo = new THREE.ConeGeometry(1.15, 3.3, 24, 1, true);
  geo.translate(0, -1.65, 0);
  const mat = new THREE.ShaderMaterial({
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    side: THREE.DoubleSide,
    uniforms: {
      uColor: { value: new THREE.Color(colorHex) },
      uIntensity: { value: 0.2 },
    },
    vertexShader: `
      varying vec2 vUv;
      varying vec3 vNormalView;
      varying vec3 vViewPos;
      void main() {
        vUv = uv;
        vec4 mvPos = modelViewMatrix * vec4(position, 1.0);
        vViewPos = -mvPos.xyz;
        vNormalView = normalize(normalMatrix * normal);
        gl_Position = projectionMatrix * mvPos;
      }
    `,
    fragmentShader: `
      uniform vec3 uColor;
      uniform float uIntensity;
      varying vec2 vUv;
      varying vec3 vNormalView;
      varying vec3 vViewPos;
      void main() {
        float verticalFade = smoothstep(0.0, 0.85, vUv.y) * smoothstep(1.0, 0.88, vUv.y);
        float fresnel = pow(abs(dot(normalize(vNormalView), normalize(vViewPos))), 1.85);
        float alpha = verticalFade * fresnel * uIntensity;
        gl_FragColor = vec4(uColor, alpha);
      }
    `,
  });
  return new THREE.Mesh(geo, mat);
}

function createParticleSystem(): THREE.Points {
  const geo = new THREE.BufferGeometry();
  const positions = new Float32Array(PARTICLE_COUNT * 3);
  geo.setAttribute('position', new THREE.BufferAttribute(positions, 3));
  const mat = new THREE.PointsMaterial({
    color: 0xdbeafe,
    size: 0.04,
    transparent: true,
    opacity: 0.45,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  return new THREE.Points(geo, mat);
}

function updateParticles(points: THREE.Points, mode: string, localTime: number): void {
  if (mode === 'none') {
    points.visible = false;
    return;
  }
  points.visible = true;
  const mat = points.material as THREE.PointsMaterial;
  const pos = points.geometry.getAttribute('position') as THREE.BufferAttribute;
  const arr = pos.array as Float32Array;

  if (mode === 'rain') {
    mat.color.setHex(0xb8d4f5);
    mat.size = 0.032;
    mat.opacity = 0.55;
    for (let i = 0; i < PARTICLE_COUNT; i++) {
      const bx = (seeded(i, 1) - 0.5) * 6.5;
      const bz = (seeded(i, 2) - 0.5) * 10.0;
      const speed = 4.6 + seeded(i, 3) * 2.2;
      const y0 = seeded(i, 4) * 5.0;
      const y = ((y0 - localTime * speed) % 5.0 + 5.0) % 5.0;
      arr[i * 3] = bx + Math.sin(i) * 0.05;
      arr[i * 3 + 1] = y;
      arr[i * 3 + 2] = bz;
    }
  } else if (mode === 'embers') {
    mat.color.setHex(0xff8c42);
    mat.size = 0.048;
    mat.opacity = 0.72;
    for (let i = 0; i < PARTICLE_COUNT; i++) {
      const bx = (seeded(i, 5) - 0.5) * 4.5;
      const bz = (seeded(i, 6) - 0.5) * 7.0;
      const speed = 0.45 + seeded(i, 7) * 0.65;
      const y = (seeded(i, 8) * 3.6 + localTime * speed) % 3.6;
      const sway = Math.sin(localTime * 2.0 + i * 0.7) * 0.18;
      arr[i * 3] = bx + sway;
      arr[i * 3 + 1] = y;
      arr[i * 3 + 2] = bz;
    }
  } else {
    // dust_motes
    mat.color.setHex(0xe2e8f0);
    mat.size = 0.036;
    mat.opacity = 0.36;
    for (let i = 0; i < PARTICLE_COUNT; i++) {
      const bx = (seeded(i, 9) - 0.5) * 4.0;
      const by = 0.25 + seeded(i, 10) * 2.7;
      const bz = (seeded(i, 11) - 0.5) * 7.5;
      arr[i * 3] = bx + Math.sin(localTime * 0.55 + i) * 0.14;
      arr[i * 3 + 1] = by + Math.cos(localTime * 0.42 + i * 1.3) * 0.1;
      arr[i * 3 + 2] = bz + Math.sin(localTime * 0.33 + i * 0.9) * 0.12;
    }
  }
  pos.needsUpdate = true;
}

export function createAtmosphere(scene: THREE.Scene): AtmosphereHandle {
  const hemiLight = new THREE.HemisphereLight(0x45608a, 0x101318, 1.1);
  scene.add(hemiLight);

  const keyLight = new THREE.DirectionalLight(0x9ec5ff, 2.3);
  keyLight.position.set(2.2, 4.4, -1.8);
  keyLight.castShadow = true;
  keyLight.shadow.mapSize.set(1024, 1024);
  keyLight.shadow.bias = -0.0005;
  keyLight.shadow.normalBias = 0.025;
  keyLight.shadow.radius = 3;
  scene.add(keyLight);
  scene.add(keyLight.target);

  const rimLight = new THREE.DirectionalLight(0x3b82f6, 2.8);
  rimLight.position.set(-1.6, 2.9, 3.2);
  scene.add(rimLight);

  const beamsGroup = new THREE.Group();
  const beam1 = createLightBeamMesh(0x7cb3ff);
  beam1.position.set(0, 2.86, 1.1);
  const beam2 = createLightBeamMesh(0x7cb3ff);
  beam2.position.set(0, 2.86, -1.1);
  beamsGroup.add(beam1, beam2);
  scene.add(beamsGroup);

  const particles = createParticleSystem();
  scene.add(particles);

  let currentFogColor = -1;

  const apply = (targetScene: THREE.Scene, spec: AtmosphereSpec, localTime: number) => {
    const pal = PALETTES[spec.preset] ?? PALETTES.cold_night;
    targetScene.background = new THREE.Color(pal.bg);
    const density = Math.max(0.0, Math.min(0.45, spec.fog_density ?? 0.075));
    if (!targetScene.fog || currentFogColor !== pal.fogColor) {
      targetScene.fog = new THREE.FogExp2(pal.fogColor, density);
      currentFogColor = pal.fogColor;
    } else if (targetScene.fog instanceof THREE.FogExp2) {
      targetScene.fog.density = density;
    }

    hemiLight.color.setHex(pal.hemiSky);
    hemiLight.groundColor.setHex(pal.hemiGround);
    keyLight.color.setHex(pal.keyColor);
    keyLight.intensity = pal.keyIntensity;
    rimLight.color.setHex(pal.rimColor);
    rimLight.intensity = pal.rimIntensity;

    const weather = evaluateWeatherState(spec.weather_events, localTime);
    const flicker =
      spec.preset === 'emergency_red'
        ? 0.72 + 0.28 * Math.sin(localTime * 11.0)
        : spec.preset === 'fluorescent_liminal'
          ? 0.94 + 0.06 * Math.sin(localTime * 27.0)
          : 1.0;

    hemiLight.intensity = 1.1 * weather.powerCutFactor + weather.lightningFlash * 1.8;
    keyLight.intensity =
      pal.keyIntensity * flicker * weather.powerCutFactor + weather.lightningFlash * 5.5;
    rimLight.intensity = pal.rimIntensity * flicker * weather.powerCutFactor;

    if (weather.emergencyPulse > 0.01) {
      rimLight.color.setHex(0xef4444);
      rimLight.intensity += weather.emergencyPulse * 3.8;
    }

    if (weather.lightningFlash > 0.02) {
      const bgColor = new THREE.Color(pal.bg);
      bgColor.lerp(new THREE.Color(0x9ec5ff), Math.min(0.55, weather.lightningFlash * 0.35));
      targetScene.background = bgColor;
    }

    beamsGroup.visible = Boolean(spec.light_beams) && weather.powerCutFactor > 0.16;
    for (const child of beamsGroup.children) {
      if (child instanceof THREE.Mesh && child.material instanceof THREE.ShaderMaterial) {
        child.material.uniforms.uColor.value.setHex(pal.beamColor);
        child.material.uniforms.uIntensity.value = 0.22 * flicker * weather.powerCutFactor;
      }
    }

    updateParticles(particles, spec.particles ?? 'dust_motes', localTime);
  };

  const dispose = () => {
    for (const child of beamsGroup.children) {
      if (child instanceof THREE.Mesh) {
        child.geometry.dispose();
        if (child.material instanceof THREE.Material) child.material.dispose();
      }
    }
    particles.geometry.dispose();
    (particles.material as THREE.Material).dispose();
  };

  return { hemiLight, keyLight, rimLight, beamsGroup, particles, apply, dispose };
}

export function buildProceduralFallbackEnv(): THREE.Group {
  const g = new THREE.Group();
  const floor = new THREE.Mesh(
    new THREE.PlaneGeometry(8, 12),
    new THREE.MeshStandardMaterial({ color: 0x1e1916, roughness: 0.75, metalness: 0.08 })
  );
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  g.add(floor);

  const wallMat = new THREE.MeshStandardMaterial({ color: 0x262930, roughness: 0.92 });
  const back = new THREE.Mesh(new THREE.BoxGeometry(8, 3.2, 0.2), wallMat);
  back.position.set(0, 1.6, 3.2);
  back.receiveShadow = true;
  g.add(back);
  return g;
}
