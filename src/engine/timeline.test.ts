import { describe, expect, it } from 'vitest';
import type { Story } from '../types';
import {
  clampToShortsSafeZone,
  computeAutoFootstepTimes,
  computeBeatBlend,
  computeStridePhase,
  evaluateStageAction,
  evaluateWeatherState,
  getActorPathLength,
  getShortsSafeZone,
  getTotalDuration,
  getTotalFrames,
  mapGlobalTimeToShot,
  sampleActorPosition,
  sampleActorTangent,
  solveTwoBoneArmIK,
} from './timeline';

const demoStory: Story = {
  schema: 'fastermilender.story.v1',
  title: 'Test Short',
  fps: 30,
  resolution: [1080, 1920],
  vram_budget_mb: 650,
  cast: { marcus: { model: 'characters/marcus_humanoid.glb', height_meters: 1.78 } },
  shots: [
    {
      id: 's1',
      duration: 2.0,
      atmosphere: { preset: 'cold_night', fog_density: 0.08, light_beams: true },
      camera: { preset: 'follow_behind_low', target: 'marcus', fov: 45, shake: 0.1 },
      actors: {
        marcus: { move: { from: [0, 0, 0], to: [0, 0, 2.5], anim: 'walk_cautious' } },
      },
      sfx: [],
    },
    {
      id: 's2',
      duration: 3.0,
      atmosphere: { preset: 'emergency_red', fog_density: 0.09, light_beams: true },
      camera: { preset: 'close_up_tension', target: 'marcus', fov: 42, shake: 0.15 },
      actors: { marcus: { pos: [0, 0, 2.5], anim: 'look_around' } },
      sfx: [],
    },
  ],
};

describe('deterministic 9:16 timeline', () => {
  it('computes total duration and frame count', () => {
    expect(getTotalDuration(demoStory)).toBeCloseTo(5.0);
    expect(getTotalFrames(demoStory)).toBe(150);
  });

  it('maps global time across shots deterministically', () => {
    const a = mapGlobalTimeToShot(demoStory, 1.0);
    expect(a.shotIndex).toBe(0);
    expect(a.localTime).toBeCloseTo(1.0);
    expect(a.u).toBeCloseTo(0.5);

    const b = mapGlobalTimeToShot(demoStory, 3.5);
    expect(b.shotIndex).toBe(1);
    expect(b.shotStart).toBeCloseTo(2.0);
    expect(b.localTime).toBeCloseTo(1.5);
    expect(b.u).toBeCloseTo(0.5);
  });

  it('locks stride cycle phase to world distance (zero foot-sliding)', () => {
    const action = demoStory.shots[0].actors.marcus;
    const mid = computeStridePhase(action, 0.5, 1.25);
    expect(mid.distanceTraveled).toBeCloseTo(1.25);
    expect(mid.phaseRad).toBeCloseTo(Math.PI * 2);

    const end = computeStridePhase(action, 1.0, 1.25);
    expect(end.distanceTraveled).toBeCloseTo(2.5);
    expect(end.phaseRad).toBeCloseTo(Math.PI * 4);
  });

  it('clamps overlays inside YouTube Shorts 9:16 safe zone', () => {
    const safe = getShortsSafeZone(1080, 1920);
    const [cx, cy] = clampToShortsSafeZone(1050, 1850, 1080, 1920);
    expect(cx).toBe(safe.right);
    expect(cy).toBe(safe.bottom);
    expect(cx).toBeLessThan(1080 * 0.85);
    expect(cy).toBeLessThan(1920 * 0.80);
  });

  it('evaluates stage actions across easings deterministically', () => {
    const doorOpen = evaluateStageAction(
      {
        node: 'BasementDoorHinge',
        rotate_deg: [[0, 0, 0], [0, -90, 0]],
        from: 0.5,
        to: 2.5,
        easing: 'linear',
      },
      1.5,
      3.0
    );
    expect(doorOpen.active).toBe(true);
    expect(doorOpen.rotRad?.[1]).toBeCloseTo(-Math.PI / 4);

    const before = evaluateStageAction(
      {
        node: 'BasementDoorHinge',
        rotate_deg: [[0, 0, 0], [0, -90, 0]],
        from: 1.0,
        to: 2.0,
        easing: 'ease_in_out',
      },
      0.2,
      3.0
    );
    expect(before.active).toBe(false);

    const lamp = evaluateStageAction(
      {
        node: 'CeilingLamp',
        emissive_pulse: [0.2, 1.8],
        from: 0,
        to: 2.0,
        easing: 'flicker',
      },
      0.7,
      2.0
    );
    expect(lamp.active).toBe(true);
    expect(lamp.emissiveMult).toBeGreaterThanOrEqual(0.2);
    expect(lamp.emissiveMult).toBeLessThanOrEqual(1.8);

    const overshoot = evaluateStageAction(
      {
        node: 'DoorHandle',
        translate: [[0, 0, 0], [0, 1, 0]],
        from: 0,
        to: 1.0,
        easing: 'ease_out_back',
      },
      0.65,
      1.0
    );
    expect(overshoot.transOffset?.[1]).toBeGreaterThan(1.0);
  });

  it('computes smooth sub-shot beat crossfade weights', () => {
    const action = {
      pos: [0, 0, 0] as [number, number, number],
      anim: 'idle_tense',
      beats: [
        { at: 1.0, anim: 'look_around', look_at: [0, 1.5, 2] as [number, number, number] },
        { at: 2.0, anim: 'step_back_shock' },
      ],
    };

    const early = computeBeatBlend(action, 0.5, 0.28);
    expect(early.nextAnim).toBe('idle_tense');
    expect(early.blendWeight).toBeCloseTo(1.0);

    const mid = computeBeatBlend(action, 1.14, 0.28);
    expect(mid.prevAnim).toBe('idle_tense');
    expect(mid.nextAnim).toBe('look_around');
    expect(mid.blendWeight).toBeCloseTo(0.5);
    expect(mid.lookAt).toEqual([0, 1.5, 2]);

    const second = computeBeatBlend(action, 2.5, 0.28);
    expect(second.prevAnim).toBe('look_around');
    expect(second.nextAnim).toBe('step_back_shock');
    expect(second.blendWeight).toBeCloseTo(1.0);
  });

  it('generates stride-locked auto footstep events for moving actors', () => {
    const shot = {
      ...demoStory.shots[0],
      duration: 2.0,
      actors: {
        marcus: {
          move: { from: [0, 0, 0] as [number, number, number], to: [0, 0, 2.3] as [number, number, number], anim: 'walk_cautious' },
          auto_footsteps: 'wood',
        },
      },
    };
    const steps = computeAutoFootstepTimes(shot);
    // stride = 1.15, halfStride = 0.575 -> k = 0,1,2,3 (0.201, 0.776, 1.351, 1.926 < 2.3)
    expect(steps.length).toBe(4);
    expect(steps[0].file).toBe('sfx/step_wood_single.wav');
    expect(steps[0].at).toBeCloseTo((0.35 * 0.575 / 2.3) * 2.0);
    expect(steps[3].at).toBeLessThan(2.0);
  });

  it('interpolates curved Catmull-Rom waypoints by arc length with unit tangents', () => {
    const action = {
      move: {
        from: [0, 0, -2] as [number, number, number],
        waypoints: [[1.2, 0, 0] as [number, number, number]],
        to: [0, 0, 2] as [number, number, number],
        anim: 'walk_cautious',
      },
    };
    expect(getActorPathLength(action)).toBeGreaterThan(4.0);
    const p0 = sampleActorPosition(action, 0);
    const pMid = sampleActorPosition(action, 0.5);
    const p1 = sampleActorPosition(action, 1);
    expect(p0[0]).toBeCloseTo(0, 2);
    expect(p0[2]).toBeCloseTo(-2, 2);
    expect(pMid[0]).toBeGreaterThan(0.8);
    expect(p1[0]).toBeCloseTo(0, 2);
    expect(p1[2]).toBeCloseTo(2, 2);

    const tan = sampleActorTangent(action, 0.25);
    expect(tan).not.toBeNull();
    expect(Math.hypot(tan![0], tan![2])).toBeCloseTo(1.0, 3);
  });

  it('blends facial expressions and 2-bone IK reach weights across beats', () => {
    const action = {
      pos: [0, 0, 0] as [number, number, number],
      anim: 'idle_tense',
      expression: 'suspicious_squint',
      beats: [
        {
          at: 1.0,
          anim: 'reach_out',
          expression: 'shock_gasp',
          reach_target: 'DoorHandle',
        },
      ],
    };
    const before = computeBeatBlend(action, 0.4, 0.28);
    expect(before.nextExpression).toBe('suspicious_squint');
    expect(before.reachWeight).toBeCloseTo(0.0);

    const mid = computeBeatBlend(action, 1.14, 0.28);
    expect(mid.prevExpression).toBe('suspicious_squint');
    expect(mid.nextExpression).toBe('shock_gasp');
    expect(mid.reachTarget).toBe('DoorHandle');
    expect(mid.reachWeight).toBeCloseTo(0.5);

    const after = computeBeatBlend(action, 1.5, 0.28);
    expect(after.nextExpression).toBe('shock_gasp');
    expect(after.reachWeight).toBeCloseTo(1.0);
  });

  it('evaluates deterministic lightning_flash and power_cut weather events', () => {
    const events = [
      { kind: 'lightning_flash', at: 0.5, duration: 0.5, intensity: 1.0 },
      { kind: 'power_cut', at: 1.2, duration: 1.0, intensity: 1.0 },
    ];
    const before = evaluateWeatherState(events, 0.2);
    expect(before.lightningFlash).toBeCloseTo(0.0);
    expect(before.powerCutFactor).toBeCloseTo(1.0);

    const flash = evaluateWeatherState(events, 0.57);
    expect(flash.lightningFlash).toBeGreaterThan(0.8);

    const blackout = evaluateWeatherState(events, 1.5);
    expect(blackout.powerCutFactor).toBeLessThan(0.2);
  });

  it('solves analytical 2-bone arm IK accurately and clamps beyond max reach', () => {
    const reach = solveTwoBoneArmIK([0, -0.1, 0.42], 0.27, 0.28);
    expect(reach.armRotX).toBeLessThan(0);
    expect(reach.forearmRotX).toBeLessThan(0);

    const clamped = solveTwoBoneArmIK([0, 0, 5.0], 0.27, 0.28);
    expect(Number.isNaN(clamped.armRotX)).toBe(false);
    expect(Number.isNaN(clamped.armRotY)).toBe(false);
    expect(Number.isNaN(clamped.armRotZ)).toBe(false);
    expect(Number.isNaN(clamped.forearmRotX)).toBe(false);
    expect(clamped.forearmRotX).toBeLessThanOrEqual(0);
  });
});
