/** Trust-boundary tests for IPC path redaction and safe error propagation. */

import { describe, it, expect, vi, beforeEach } from 'vitest';
import { sanitizeIpcError, safeInvoke } from './ipc';

describe('sanitizeIpcError', () => {
  it('redacts POSIX home paths', () => {
    const raw = 'Failed to read /Users/alice/Documents/notes/x.md: denied';
    expect(sanitizeIpcError(raw)).toBe('Failed to read <path>: denied');
  });

  it('redacts Windows drive paths', () => {
    const raw = 'ENOENT C:\\Users\\Bob\\notes\\x.md';
    expect(sanitizeIpcError(raw)).toContain('<path>');
    expect(sanitizeIpcError(raw)).not.toContain('Bob');
  });

  it('redacts a whole path that has spaces in it', () => {
    const raw =
      'Failed to write /Users/alice/Library/CloudStorage/Dropbox Provider/Client/Plan.md: I/O';
    expect(sanitizeIpcError(raw)).toBe('Failed to write <path>: I/O');
    expect(sanitizeIpcError("Cannot publish '/Volumes/My Disk/Forge/a b.md': full")).toBe(
      "Cannot publish '<path>': full"
    );
    expect(sanitizeIpcError('Cannot open C:\\Users\\Bob Smith\\My Notes\\x.md')).toBe(
      'Cannot open <path>'
    );
  });

  it('redacts a whole path through apostrophes and other punctuation', () => {
    expect(sanitizeIpcError('/private/O’Brien/Client/Plan.md')).toBe('<path>');
    expect(sanitizeIpcError("/private/O'Brien/Client/Plan.md")).toBe('<path>');
    expect(sanitizeIpcError("Failed to read '/Users/al/O'Brien/x.md': denied")).toBe(
      "Failed to read '<path>': denied"
    );
    expect(sanitizeIpcError("Cannot open /Users/al/Students'/Plan (v2) #1 & co.md")).toBe(
      'Cannot open <path>'
    );
    expect(sanitizeIpcError('Failed to move /Users/al/Smith, John/Plan.md: denied')).toBe(
      'Failed to move <path>: denied'
    );
    expect(sanitizeIpcError("Cannot open C:\\Users\\O'Brien\\Notes\\x.md")).toBe(
      'Cannot open <path>'
    );
    expect(sanitizeIpcError('Failed to read /Users/al/x.md, retry later')).toBe(
      'Failed to read <path>, retry later'
    );
  });

  it('leaves non-path messages untouched', () => {
    expect(sanitizeIpcError('Invalid password')).toBe('Invalid password');
  });
});

describe('safeInvoke', () => {
  beforeEach(() => {
    vi.resetModules();
  });

  it('resolves with the invoke result on success', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    (invoke as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ok: true });
    await expect(safeInvoke('get_config')).resolves.toEqual({ ok: true });
  });

  it('sanitizes thrown string errors', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    (invoke as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
      'Failed to read /Users/eve/secret.md'
    );
    await expect(safeInvoke('read_note')).rejects.toThrow(/read <path>/);
  });
});
