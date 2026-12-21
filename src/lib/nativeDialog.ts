import {
  open as openPanel,
  save as savePanel,
  type OpenDialogOptions,
  type OpenDialogReturn,
  type SaveDialogOptions,
} from '@tauri-apps/plugin-dialog';

function refocus(opener: HTMLElement) {
  const lost = () => !document.activeElement || document.activeElement === document.body;
  if (!opener.isConnected || !lost()) return;
  opener.focus();
  if (!lost()) return;
  const enabled = new MutationObserver(() => {
    enabled.disconnect();
    if (opener.isConnected && lost()) opener.focus();
  });
  enabled.observe(opener, { attributes: true, attributeFilter: ['disabled'] });
}

// A button is disabled while its panel is up, which drops the focus to the
// page. Once the panel is gone the focus goes back to the button, unless the
// app has moved it somewhere else in the meantime.
async function keepingFocus<T>(panel: () => Promise<T>): Promise<T> {
  const opener = document.activeElement;
  try {
    return await panel();
  } finally {
    if (opener instanceof HTMLElement && opener !== document.body) {
      requestAnimationFrame(() => refocus(opener));
    }
  }
}

export function open<T extends OpenDialogOptions>(options?: T): Promise<OpenDialogReturn<T>> {
  return keepingFocus(() => openPanel(options));
}

export function save(options?: SaveDialogOptions): Promise<string | null> {
  return keepingFocus(() => savePanel(options));
}
