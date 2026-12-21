import { afterEach, describe, expect, it } from 'vitest';
import { applyLineHeight, useSettingsStore, type LineHeight } from './settingsStore';

const root = document.documentElement;
const VARS = ['--editor-line-height', '--editor-task-line-height', '--editor-block-gap'];
const spacing = (step: LineHeight) => {
  applyLineHeight(step);
  return VARS.map((name) => Number(root.style.getPropertyValue(name)));
};

afterEach(() => VARS.forEach((name) => root.style.removeProperty(name)));

describe('line spacing', () => {
  it("defaults to today's spacing, and Compact keeps the spacing it shipped with", () => {
    useSettingsStore.getState().resetToDefaults();
    expect(useSettingsStore.getState().lineHeight).toBe('comfortable');
    expect(spacing('comfortable')).toEqual([1.75, 1.5, 1]);
    expect(spacing('compact')).toEqual([1.4, 1.5, 1]);
  });

  it('runs from Tight to Relaxed in lines, task rows and the gaps between blocks', () => {
    const steps = (['tight', 'compact', 'comfortable', 'relaxed'] as const).map(spacing);
    for (let i = 1; i < steps.length; i++) {
      expect(steps[i][0]).toBeGreaterThan(steps[i - 1][0]);
      expect(steps[i][1]).toBeGreaterThanOrEqual(steps[i - 1][1]);
      expect(steps[i][2]).toBeGreaterThanOrEqual(steps[i - 1][2]);
    }
    expect(steps[0][2]).toBeLessThan(1);
    expect(steps[3][2]).toBeGreaterThan(1);
  });

  it('falls back to the default for a value it does not know', () => {
    expect(spacing('roomy' as LineHeight)).toEqual([1.75, 1.5, 1]);
  });
});
