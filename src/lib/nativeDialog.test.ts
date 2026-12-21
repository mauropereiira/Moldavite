import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { open, save } from './nativeDialog';

const plugin = vi.hoisted(() => ({ open: vi.fn(), save: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => plugin);

const frames = async (count = 3) => {
  for (let i = 0; i < count; i++) await new Promise((r) => requestAnimationFrame(() => r(null)));
};

describe('native file panels', () => {
  let button: HTMLButtonElement;

  beforeEach(() => {
    button = document.createElement('button');
    document.body.appendChild(button);
    button.focus();
  });

  afterEach(() => {
    document.body.innerHTML = '';
    vi.clearAllMocks();
  });

  it('passes the options through and returns what the panel returns', async () => {
    plugin.open.mockResolvedValue('/tmp/a.zip');
    plugin.save.mockResolvedValue('/tmp/b.zip');

    expect(await open({ title: 'Pick' })).toBe('/tmp/a.zip');
    expect(await save({ title: 'Save' })).toBe('/tmp/b.zip');
    expect(plugin.open).toHaveBeenCalledWith({ title: 'Pick' });
    expect(plugin.save).toHaveBeenCalledWith({ title: 'Save' });
  });

  // The button that opens a panel is disabled while it is up, and a disabled
  // button drops the focus to the page.
  it.each([
    ['open', open, plugin.open],
    ['save', save, plugin.save],
  ] as const)(
    'returns focus to the button once a cancelled %s panel is gone',
    async (_n, call, mock) => {
      let cancel: (value: null) => void = () => undefined;
      mock.mockReturnValue(new Promise((resolve) => (cancel = resolve)));
      const pending = call({});
      button.blur();
      button.disabled = true;
      expect(document.activeElement).toBe(document.body);

      cancel(null);
      await pending;
      await frames(1);
      button.disabled = false;
      await frames();

      expect(document.activeElement).toBe(button);
    }
  );

  it('leaves the focus where the app has since put it', async () => {
    const field = document.createElement('input');
    document.body.appendChild(field);
    plugin.open.mockImplementation(async () => {
      field.focus();
      return '/tmp/a.zip';
    });

    await open({});
    await frames();

    expect(document.activeElement).toBe(field);
  });

  it('does nothing when the button is gone', async () => {
    plugin.save.mockImplementation(async () => {
      button.remove();
      return null;
    });

    await save({});
    await frames();

    expect(document.activeElement).toBe(document.body);
  });
});
