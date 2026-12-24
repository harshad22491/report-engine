// The frame around the four screens. The same file runs in the local app and in the try-it page.
import { Http, type Backend } from './api.ts';
import { app, link, reload } from './app.ts';
import { ask, button, fill, h, icon } from './dom.ts';
import { dailyScreen } from './daily.ts';
import { historyScreen } from './history.ts';
import { mistakesScreen } from './mistakes.ts';
import { proofScreen } from './proof.ts';
import { settingsScreen, signIn } from './admin.ts';
import { setupScreen } from './setup.ts';
import { dateFrom } from './format.ts';
import { day, style } from './app.ts';

const tabs: [string, string, string][] = [['setup', 'Set up', 'setup'], ['proof', 'Proof', 'proof'], ['mistakes', 'Mistakes', 'mistakes'], ['daily', 'Daily work', 'daily']];
const screens: Record<string, (root: HTMLElement, path: string[]) => Promise<void> | void> = {
  setup: setupScreen, proof: proofScreen, mistakes: mistakesScreen, daily: dailyScreen, history: historyScreen, settings: settingsScreen,
};
const root = h('main', { id: 'main', tabindex: '-1' });
const top = h('header', { class: 'top' });
let drawn = 0;
let shown = '';

function path(): string[] {
  try {
    return location.hash.replace(/^#\/?/, '').split('/').map(decodeURIComponent);
  } catch {
    return [];
  }
}
function home() {
  const s = app.status!;
  return !s.reports.length ? 'setup' : s.user.admin && app.back.mode === 'app' ? 'daily' : app.back.mode === 'try' ? 'proof' : 'daily';
}
function frame(at: string) {
  const s = app.status!;
  const http = app.back.http;
  const visible = tabs.filter(([id]) => s.user.admin || id !== 'setup');
  const nav = (cls: string) => h('nav', { class: cls, 'aria-label': 'Screens' }, visible.map(([id, name, sign]) =>
    h('a', { href: link(id), class: id === at ? 'on' : '', 'aria-current': id === at ? 'page' : null }, icon(sign, 18), h('span', null, name))));
  const menu = h('details', { class: 'menu' }, h('summary', { 'aria-label': 'More' }, http ? h('span', { class: 'who' }, s.user.name) : null, icon('more', 18)),
    h('div', { class: 'menu-list', onclick: () => { menu.open = false; } }, h('a', { href: link('history') }, 'History'), h('a', { href: link('settings') }, http && s.user.admin ? 'People and settings' : 'Settings'),
      http ? button('Sign out', async () => { await http.post('logout').catch(() => {}); app.unsaved = 0; location.hash = ''; await begin(); }) : null));
  fill(top, h('a', { class: 'skip', href: '#main', onclick: (e: Event) => { e.preventDefault(); root.focus(); } }, 'To the content'),
    h('div', { class: 'name' }, h('b', null, s.company.name || 'Report engine'), app.back.mode === 'try' ? clock() : null), nav('tabs'), menu);
  document.querySelector('nav.bottom')?.remove();
  document.body.append(nav('bottom'));
}
/** In the page the visitor can choose which day it is, because made-up data ends somewhere. */
function clock() {
  if (!app.status!.reports.length) return null;
  return button(['Today is ', day(app.status!.today)], async () => {
    const v = await ask({ title: 'Which day is it?', text: 'Late entry and locks follow the day. Here you can choose it, to see how they work.', ok: 'Set', fields: [{ name: 'd', label: 'Today', value: day(app.status!.today) }],
      act: async (v) => { if (!dateFrom(v.d!, style())) throw new Error(`“${v.d}” is not a date.`); } });
    if (v) { app.back.setToday!(dateFrom(v.d!, style())!); await reload(); app.redraw(); }
  }, { class: 'clock' });
}
async function draw() {
  const mine = ++drawn;
  const p = path();
  const at = screens[p[0] ?? ''] ? p[0]! : home();
  const spot = h('div', { class: `screen ${at}` });
  frame(at);
  const slow = setTimeout(() => { if (mine === drawn) root.classList.add('waiting'); }, 250);
  try {
    await screens[at]!(spot, p.slice(1));
  } catch (e) {
    fill(spot, h('div', { class: 'empty' }, icon('alert', 32), h('h2', null, 'This screen could not be shown'), h('p', null, (e as Error).message), button('Try again', () => void draw())));
  } finally {
    clearTimeout(slow);
  }
  if (mine !== drawn || !app.status) return;
  root.classList.remove('waiting');
  const place = [at, p[1]].join('/');
  const keep = place === shown ? scrollY : 0;
  fill(root, spot);
  scrollTo(0, keep);
  shown = place;
  document.title = `${tabs.find((t) => t[0] === at)?.[1] ?? 'Report engine'} · ${app.status.company.name || 'Report engine'}`;
}
let from = location.hash;
async function moved() {
  if (app.unsaved && location.hash !== from) {
    const to = location.hash;
    history.replaceState(null, '', from);
    const leave = await ask({ title: 'Leave without saving?', text: `What you typed (${app.unsaved}) is not saved yet.`, ok: 'Leave', danger: true });
    if (!leave) return;
    app.unsaved = 0;
    history.replaceState(null, '', to);
  }
  app.unsaved = 0;
  from = location.hash;
  await draw();
}
app.redraw = () => void draw();
addEventListener('hashchange', () => void moved());
addEventListener('beforeunload', (e) => { if (app.unsaved) e.preventDefault(); });

async function begin() {
  const http = app.back.http;
  if (http) {
    const s = await http.post<{ signed_in: boolean; first: boolean; company: string }>('session');
    if (!s.signed_in) {
      app.status = null;
      document.querySelector('nav.bottom')?.remove();
      fill(top, h('div', { class: 'name' }, h('b', null, s.company || 'Report engine')));
      return signIn(root, http, s.first, s.company, () => void begin());
    }
  }
  await reload();
  await draw();
}
export async function run(back: Backend, banner?: HTMLElement) {
  app.back = back;
  document.body.append(...(banner ? [banner] : []), top, root);
  if (back.http) back.http.onSignedOut = () => { if (app.status) void begin(); };
  try {
    await begin();
  } catch (e) {
    fill(root, h('div', { class: 'empty' }, icon('alert', 32), h('h2', null, 'The app does not answer'), h('p', null, (e as Error).message), button('Try again', () => location.reload())));
  }
}
if (!(globalThis as any).TRY_PAGE) void run(new Http());
