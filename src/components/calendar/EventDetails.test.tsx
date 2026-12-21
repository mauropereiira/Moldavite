import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { CalendarEvent } from '@/types';
import { EventBlock } from './EventBlock';

const event: CalendarEvent = {
  id: 'google:single',
  title: 'Planning',
  source: 'google',
  start: '2025-03-14T09:00:00',
  end: '2025-03-14T10:00:00',
  isAllDay: false,
  calendarId: 'google:primary',
  calendarTitle: 'Primary',
  calendarColor: 'var(--calendar-google)',
  notes: 'Review the draft',
  location: 'Studio',
  url: '',
};

it('shows linked event details outside the scrolling Agenda on hover', () => {
  const { container } = render(
    <EventBlock event={{ ...event, url: 'https://example.com' }} columnIndex={0} totalColumns={1} />
  );
  const block = screen.getByRole('button');
  vi.spyOn(block, 'getBoundingClientRect').mockReturnValue(
    new DOMRect(window.innerWidth - 200, window.innerHeight - 40, 200, 40)
  );
  fireEvent.mouseEnter(block);
  const tooltip = screen.getByRole('tooltip');
  expect(parseFloat(tooltip.style.left) + parseFloat(tooltip.style.width)).toBeLessThan(
    window.innerWidth - 200
  );
  expect(parseFloat(tooltip.style.top) + parseFloat(tooltip.style.maxHeight)).toBeLessThan(
    window.innerHeight
  );
  expect(container).not.toContainElement(screen.getByText(event.notes));
  fireEvent.mouseLeave(block);
  expect(screen.queryByText(event.notes)).toBeNull();
});

it('opens full details for a desktop event without a link', () => {
  render(<EventBlock event={event} columnIndex={0} totalColumns={1} />);
  fireEvent.keyDown(screen.getByRole('button'), { key: 'Enter' });
  expect(screen.getByRole('dialog', { name: event.title })).toHaveTextContent(event.notes);
  fireEvent.keyDown(window, { key: 'Escape' });
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('keeps Close outside the scrolling description in a short desktop window', () => {
  const notes = 'A long event description. '.repeat(200).trim();
  render(<EventBlock event={{ ...event, notes }} columnIndex={0} totalColumns={1} />);
  fireEvent.click(screen.getByRole('button'));
  const dialog = screen.getByRole('dialog', { name: event.title });
  expect(dialog.style.maxHeight).toBe('calc(var(--app-height, 100vh) - 2rem)');
  const body = screen.getByText(notes).parentElement;
  expect(body).toHaveClass('min-h-0', 'overflow-y-auto');
  const close = screen.getByRole('button', { name: 'Close event details' });
  expect(body).not.toContainElement(close);
  fireEvent.click(close);
  expect(screen.queryByRole('dialog')).toBeNull();
});
