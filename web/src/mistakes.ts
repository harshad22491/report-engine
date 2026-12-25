// Mistakes: the cells of the old files that look wrong.
import { app, link, show } from './app.ts';
import { busy, button, fill, h, icon, save } from './dom.ts';
import { kindOfMistake, plural } from './format.ts';
import type { Mistake } from './types.ts';
import { nothing } from './proof.ts';

const PAGE = 100;
export async function mistakesScreen(root: HTMLElement, path: string[]) {
  if (!app.status!.reports.length) return fill(root, nothing());
  const { mistakes, held } = await app.back.call<{ mistakes: Mistake[]; held: number }>('mistakes');
  const reports = [...new Map(mistakes.map((m) => [m.report, m.title]))];
  const kinds = [...new Set(mistakes.map((m) => m.kind))];
  let report = path[0] && reports.some((r) => r[0] === path[0]) ? path[0] : '';
  let kind = '';
  let limit = PAGE;
  const body = h('div');
  const draw = () => {
    const hit = mistakes.filter((m) => (!report || m.report === report) && (!kind || m.kind === kind));
    fill(body,
      hit.length ? h('div', { class: 'card flush' }, h('table', { class: 'mistakes stack' },
        h('thead', null, h('tr', null, ['Cell', 'Column', 'In the file', 'The database says', 'Why'].map((t) => h('th', null, t)))),
        h('tbody', null, hit.slice(0, limit).map(row)))) : h('div', { class: 'empty small' }, h('p', null, 'No cell looks wrong.')),
      hit.length > limit ? button(`Show ${Math.min(PAGE, hit.length - limit)} more`, () => { limit += PAGE; draw(); }) : null);
  };
  const row = (m: Mistake) => h('tr', null,
    h('td', { 'data-label': 'Cell' }, h('code', null, m.at || '–'), h('div', { class: 'faint small' }, m.workbook)),
    h('td', { 'data-label': 'Column' }, m.heading || '–'),
    h('td', { 'data-label': 'In the file' }, h('span', { class: 'was' }, show(m.in_book) || 'blank')),
    h('td', { 'data-label': 'The database says' }, h('b', null, show(m.expected) || 'blank')),
    h('td', { 'data-label': 'Why', class: 'why' }, h('b', null, kindOfMistake[m.kind] ?? m.kind), h('div', null, m.explain),
      h('div', { class: 'faint small' }, `${Math.floor(m.confidence * 100)}% sure`)));
  const pick = (id: string, label: string, all: [string, string][], now: string, set: (v: string) => void) =>
    all.length < 2 ? null : h('div', { class: 'picker' }, h('label', { for: id }, label), h('select', { id, onchange: (e: Event) => { set((e.target as HTMLSelectElement).value); limit = PAGE; draw(); } },
      h('option', { value: '' }, 'All'), all.map(([v, t]) => h('option', { value: v, selected: v === now }, t))));
  fill(root, h('header', { class: 'page-head' }, h('h1', null, 'Mistakes in the old files'),
    h('p', { class: 'faint' }, mistakes.length ? `${plural(mistakes.length, 'cell does', 'cells do')} not agree with what the rules and the database say. Look at each one: the database can be the one that is wrong.` : 'Every cell with a trusted rule agrees with the database.')),
    held ? h('p', { class: 'warn-box' }, `${plural(held, 'difference is', 'differences are')} not in this list, because nobody has said yet that the database is right there. `, h('a', { href: link('proof') }, 'See the open questions')) : null,
    mistakes.length ? h('div', { class: 'row bar' }, pick('m-report', 'Report', reports as [string, string][], report, (v) => { report = v; }),
      pick('m-kind', 'Kind', kinds.map((k) => [k, kindOfMistake[k] ?? k]), kind, (v) => { kind = v; }),
      button([icon('down', 16), 'Download the list'], (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
        const f = await app.back.file('mistakes_file');
        save(f.blob, f.name);
      }))) : null,
    mistakes.length ? body : h('p', null, h('a', { href: link('proof') }, 'See the proof for each column')));
  if (mistakes.length) draw();
}
