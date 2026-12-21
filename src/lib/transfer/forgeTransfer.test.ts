import { describe, expect, it } from 'vitest';
import { summary, type Counts } from './forgeTransfer';

const counts = (over: Partial<Counts> = {}): Counts => ({
  standaloneNotes: 0,
  dailyNotes: 0,
  weeklyNotes: 0,
  images: 0,
  templates: 0,
  skipped: 0,
  bytes: 0,
  ...over,
});

describe('summary', () => {
  it('counts one of each in the singular', () => {
    expect(
      summary(
        counts({
          standaloneNotes: 1,
          dailyNotes: 1,
          weeklyNotes: 1,
          images: 1,
          templates: 1,
          bytes: 1,
        })
      )
    ).toBe('1 note, 1 daily note, 1 weekly note, 1 image, 1 template · 1 byte');
  });

  it('counts several in the plural', () => {
    expect(
      summary(
        counts({
          standaloneNotes: 8,
          dailyNotes: 2,
          weeklyNotes: 3,
          images: 4,
          templates: 5,
          bytes: 85962,
        })
      )
    ).toBe(
      `8 notes, 2 daily notes, 3 weekly notes, 4 images, 5 templates · ${(85962).toLocaleString()} bytes`
    );
  });

  it('leaves out what the archive has none of', () => {
    expect(summary(counts({ standaloneNotes: 8, images: 1, bytes: 42 }))).toBe(
      '8 notes, 1 image · 42 bytes'
    );
  });

  it('says so when the archive holds nothing', () => {
    expect(summary(counts())).toBe('Nothing to import');
  });
});
