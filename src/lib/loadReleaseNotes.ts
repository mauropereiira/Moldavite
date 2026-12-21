import type { ChangelogEntry } from './changelog';

/**
 * The changelog is prose that grows every release, so it is fetched as its own
 * chunk only when notes are about to be shown, never at startup.
 */
export async function loadReleaseNotes(version: string): Promise<ChangelogEntry | null> {
  try {
    return (await import('./releaseNotes')).getReleaseNotes(version);
  } catch {
    return null;
  }
}
