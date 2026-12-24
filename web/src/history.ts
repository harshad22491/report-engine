// Every change, newest first.
import { app, day, link, moment, style } from './app.ts';
import { busy, button, fill, h } from './dom.ts';
import { eventText } from './format.ts';
import type { HistoryEvent } from './types.ts';

interface Page { events: HistoryEvent[]; more: boolean }
function items(events: HistoryEvent[], withPlace: boolean) {
  const title = (id?: string) => app.status!.reports.find((r) => r.id === id)?.title;
  return events.map((e) => h('li', null, h('div', { class: 'what' }, eventText(e, style())),
    e.detail?.reason ? h('div', { class: 'reason' }, `“${e.detail.reason}”`) : null,
    h('div', { class: 'faint small' }, `${e.by} · ${moment(e.at)}`,
      withPlace && e.report ? [' · ', e.day ? h('a', { href: link('daily', e.report, e.day) }, `${title(e.report) ?? 'Report'}, ${day(e.day)}`) : title(e.report)] : null)));
}
/** A folded list, filled when it is opened. */
export function history(find: object, title: string) {
  const list = h('div');
  const box = h('details', { class: 'card history', ontoggle: async () => {
    if (!box.open || list.firstChild) return;
    const p = await busy(null, () => app.back.call<Page>('history', find));
    if (p) fill(list, p.events.length ? h('ul', { class: 'events' }, items(p.events, false)) : h('p', { class: 'faint' }, 'No changes yet.'));
  } }, h('summary', null, title), list);
  return box;
}
export async function historyScreen(root: HTMLElement) {
  const list = h('ul', { class: 'events' });
  let last = 0;
  const load = async () => {
    const p = await app.back.call<Page>('history', last ? { before: last } : {});
    list.append(...items(p.events, true));
    last = p.events.at(-1)?.id ?? 0;
    more.hidden = !p.more;
  };
  const more = button('Show older', (e) => busy(e.currentTarget as HTMLButtonElement, load));
  fill(root, h('header', { class: 'page-head' }, h('h1', null, 'History'), h('p', { class: 'faint' }, 'Everything people entered, corrected and decided. Nothing here can be changed.')),
    h('section', { class: 'card' }, list, more));
  await load();
  if (!list.firstChild) fill(list, h('li', { class: 'faint' }, 'No changes yet.'));
}
