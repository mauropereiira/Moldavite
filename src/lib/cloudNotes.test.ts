import { afterEach, describe, expect, it } from 'vitest';
import { rememberActiveForge } from './forgeStorage';
import { folderLocationOf, isFolderForgeId } from './forgeReadiness';
import { isNotDownloadedError, notDownloadedLabel } from './cloudNotes';

afterEach(() => rememberActiveForge(null));

describe('notes not yet downloaded', () => {
  it('knows both the iCloud and the picked-folder message', () => {
    expect(
      isNotDownloadedError(
        new Error("This note is in iCloud and hasn't downloaded to this device yet.")
      )
    ).toBe(true);
    expect(isNotDownloadedError("This note hasn't downloaded to this device yet.")).toBe(true);
    expect(isNotDownloadedError('No such file')).toBe(false);
  });

  it('labels them by where the Forge lives', () => {
    rememberActiveForge('icloud://moldavite');
    expect(notDownloadedLabel()).toBe('In iCloud, not downloaded');
    rememberActiveForge('folder:0123456789abcdef/Work');
    expect(notDownloadedLabel()).toBe('Not downloaded to this device');
  });
});

describe('folder Forge ids', () => {
  it('names the picked folder', () => {
    expect(isFolderForgeId('folder:0123456789abcdef/Work')).toBe(true);
    expect(isFolderForgeId('Work')).toBe(false);
    expect(isFolderForgeId(null)).toBe(false);
    expect(folderLocationOf('folder:0123456789abcdef/Work')).toBe('0123456789abcdef');
    expect(folderLocationOf('folder:0123456789abcdef')).toBe('0123456789abcdef');
    expect(folderLocationOf('icloud://moldavite')).toBeNull();
  });
});
