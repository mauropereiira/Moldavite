/**
 * GeneralSection: the Forge, the default .md app and auto-lock. Backups and the
 * Delete all notes danger zone live in SettingsData.
 */

import { useState, useEffect } from 'react';
import { RefreshCw, ExternalLink } from 'lucide-react';
import { ForgeFolderPicker } from '../ForgeFolderPicker';
import { DotLoader } from '@/components/ui/DotLoader';
import { useSettingsStore, useNoteStore } from '@/stores';
import type { AutoLockTimeout } from '@/stores';
import { getNotesDirectory, getForgesRoot, rescanForge, openForgeInFinder, listNotes } from '@/lib';
import { CURRENT_PLATFORM } from '@/lib/shortcuts';
import { isMobilePlatform } from '@/lib/platform';
import { Group, Row, SegmentedControl, label } from '../common';
import SyncedForgeControl from '../SyncedForgeControl';
import DefaultMarkdownAppControl from '../DefaultMarkdownAppControl';

const AUTO_LOCK_OPTIONS: ReadonlyArray<{ value: AutoLockTimeout; label: string }> = [
  { value: 5, label: '5 min' },
  { value: 15, label: '15 min' },
  { value: 30, label: '30 min' },
  { value: 60, label: '1 hour' },
  { value: 0, label: 'Never' },
];

export function GeneralSection() {
  const settings = useSettingsStore();
  // A phone cannot pick a folder (the dialog plugin has no directory picker
  // on iOS) or open Finder, so those controls stay desktop-only.
  const mobile = isMobilePlatform();
  const [notesDirectory, setNotesDirectoryState] = useState('');
  const [forgesRoot, setForgesRootState] = useState('');
  const [isRescanning, setIsRescanning] = useState(false);
  const [statusMessage, setStatusMessage] = useState<{
    type: 'success' | 'error';
    text: string;
  } | null>(null);

  // Both paths on mount: the active Forge answers "where are my notes right
  // now", the root is what the Change button actually repoints.
  useEffect(() => {
    getNotesDirectory().then(setNotesDirectoryState).catch(console.error);
    getForgesRoot().then(setForgesRootState).catch(console.error);
  }, []);

  useEffect(() => {
    if (statusMessage) {
      const timeout = setTimeout(() => setStatusMessage(null), 3000);
      return () => clearTimeout(timeout);
    }
  }, [statusMessage]);

  const handleRescan = async () => {
    try {
      setIsRescanning(true);
      await rescanForge();
      const fresh = await listNotes();
      useNoteStore.getState().setNotes(fresh);
      setStatusMessage({ type: 'success', text: 'Forge re-scanned' });
    } catch (error) {
      console.error('[Settings] Failed to rescan Forge:', error);
      setStatusMessage({ type: 'error', text: String(error) });
    } finally {
      setIsRescanning(false);
    }
  };

  const handleOpenInFinder = async () => {
    try {
      await openForgeInFinder();
    } catch (error) {
      console.error('[Settings] Failed to open Forge in file browser:', error);
      setStatusMessage({ type: 'error', text: String(error) });
    }
  };

  return (
    <div className="settings-tab">
      {statusMessage && (
        <p
          className={statusMessage.type === 'success' ? 'settings-ok' : 'settings-error'}
          role="status"
        >
          {statusMessage.text}
        </p>
      )}

      <Group id="forge">
        {!mobile && (
          <Row
            id="forges-folder"
            note={
              <>
                <span className="block truncate max-w-full font-mono" title={forgesRoot}>
                  {forgesRoot}
                </span>
                To sync, quit Moldavite and copy each Forge into a folder in Dropbox, OneDrive,
                Google Drive, Syncthing or iCloud Drive. Choose that parent folder on each computer.
                Keep files available offline. Avoid editing the same note on two devices at once.
                Deletions sync too.
              </>
            }
          >
            <ForgeFolderPicker label="Change" />
          </Row>
        )}
        <Row
          id="this-forge"
          detail={
            !mobile &&
            notesDirectory && (
              <span className="settings-path-block">This Forge is at {notesDirectory}</span>
            )
          }
        >
          {!mobile && (
            <button onClick={handleOpenInFinder} className="settings-btn">
              <ExternalLink aria-hidden="true" className="w-4 h-4" />
              {
                {
                  windows: 'Open in File Explorer',
                  macos: 'Open in Finder',
                  linux: 'Open in file manager',
                }[CURRENT_PLATFORM]
              }
            </button>
          )}
          <button onClick={handleRescan} disabled={isRescanning} className="settings-btn">
            {isRescanning ? (
              <DotLoader label="Rescanning Forge" />
            ) : (
              <RefreshCw aria-hidden="true" className="w-4 h-4" />
            )}
            {isRescanning ? 'Rescanning...' : 'Rescan'}
          </button>
        </Row>
        <SyncedForgeControl />
        <DefaultMarkdownAppControl />
      </Group>

      <Group id="lock">
        <Row id="auto-lock" stack>
          <SegmentedControl
            ariaLabel={label('auto-lock')}
            value={settings.autoLockTimeout}
            onChange={settings.setAutoLockTimeout}
            options={AUTO_LOCK_OPTIONS}
          />
        </Row>
      </Group>
    </div>
  );
}
