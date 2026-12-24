// Signing in, people and settings. Only in the local app.
import type { Http } from './api.ts';
import { app, isAdmin, moment, reload } from './app.ts';
import { ask, busy, button, fill, h, note } from './dom.ts';
import type { DateStyle } from './types.ts';
import { sizeText } from './format.ts';

export function signIn(root: HTMLElement, http: Http, first: boolean, company: string, done: () => void) {
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });
  const name = h('input', { id: 'name', name: 'username', type: 'text', autocomplete: 'username', required: true, autocapitalize: 'off', spellcheck: false });
  const pass = h('input', { id: 'pass', name: 'password', type: 'password', autocomplete: first ? 'new-password' : 'current-password', required: true });
  const comp = h('input', { id: 'comp', type: 'text', required: first, autocomplete: 'organization' });
  const go = h('button', { type: 'submit', class: 'main wide' }, first ? 'Start' : 'Sign in');
  const form = h('form', { class: 'card sign-in', onsubmit: async (e: Event) => {
    e.preventDefault();
    problem.hidden = true;
    go.setAttribute('aria-busy', 'true');
    try {
      await http.post(first ? 'first' : 'login', first ? { company: comp.value, name: name.value, password: pass.value } : { name: name.value, password: pass.value });
      done();
    } catch (err) {
      problem.textContent = (err as Error).message;
      problem.hidden = false;
      pass.value = '';
      pass.focus();
    } finally {
      go.removeAttribute('aria-busy');
    }
  } }, h('h1', null, first ? 'Welcome' : company || 'Sign in'),
  h('p', { class: 'faint' }, first ? 'You are the first here, so you become the administrator. This app is for one company; another company gets its own.' : 'Sign in to fill in the reports.'),
  first ? h('div', { class: 'field' }, h('label', { for: 'comp' }, 'Company'), comp) : null,
  h('div', { class: 'field' }, h('label', { for: 'name' }, 'Your name'), name),
  h('div', { class: 'field' }, h('label', { for: 'pass' }, 'Password'), pass, first ? h('p', { class: 'hint' }, 'At least 10 characters.') : null),
  problem, go);
  fill(root, form);
  (first ? comp : name).focus();
}

interface Person { name: string; admin: boolean; active: boolean; last: string | null }
interface Backup { name: string; size: number; at: string }
export async function settingsScreen(root: HTMLElement) {
  const c = app.status!.company;
  const http = app.back.http;
  const own = h('section', { class: 'card' }, h('h2', null, 'Your password'), h('div', { class: 'row' }, button('Change it', changeOwn)));
  if (!isAdmin()) return fill(root, h('header', { class: 'page-head' }, h('h1', null, 'Settings')), http ? own : null);
  const name = h('input', { id: 's-name', type: 'text', value: c.name });
  const dates = h('select', { id: 's-dates' }, ([['dd/mm/yyyy', '31/12/2026 (day first)'], ['mm/dd/yyyy', '12/31/2026 (month first)'], ['yyyy-mm-dd', '2026-12-31']] as [DateStyle, string][]).map(([v, t]) => h('option', { value: v, selected: v === c.dates }, t)));
  const late = h('input', { id: 's-late', type: 'number', min: 0, max: 366, value: String(c.late_days) });
  const days = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'].map((d, i) => h('label', { class: 'tick' }, h('input', { type: 'checkbox', checked: c.days_off.includes(i), value: String(i) }), d));
  const form = h('section', { class: 'card' }, h('h2', null, 'Company'),
    h('div', { class: 'field' }, h('label', { for: 's-name' }, 'Name'), name),
    h('div', { class: 'field' }, h('label', { for: 's-dates' }, 'Dates are shown as'), dates),
    h('div', { class: 'field' }, h('label', { for: 's-late' }, 'Late entry, in days'), late, h('p', { class: 'hint' }, 'Blanks of a date can be filled for this many days after it. Then only an administrator can, with a reason.')),
    h('fieldset', { class: 'field' }, h('legend', null, 'Days nobody works'), h('div', { class: 'row' }, days), h('p', { class: 'hint' }, 'For reports that show the work of the previous working day.')),
    h('div', { class: 'row' }, button('Save', (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
      await app.back.call('settings', { name: name.value, dates: dates.value, late_days: Number(late.value), days_off: days.map((d) => d.querySelector('input')!).filter((x) => x.checked).map((x) => Number(x.value)) });
      await reload();
      app.redraw();
      note('Settings saved.', 'good');
    }), { class: 'main' })));
  const more: (Node | null)[] = [];
  if (http) {
    const { people, backups } = await http.post<{ people: Person[]; backups: Backup[] }>('people');
    more.push(peopleCard(http, people), h('section', { class: 'card' }, h('h2', null, 'Backups'),
      h('p', { class: 'faint' }, 'Everything typed here is copied every night into the backups folder of this company. The last 30 copies stay.'),
      backups.length ? h('ul', { class: 'files' }, backups.slice(0, 5).map((b) => h('li', null, h('span', { class: 'grow' }, b.name), h('span', { class: 'faint small' }, `${moment(b.at)} · ${sizeText(b.size)}`)))) : h('p', null, 'No copy yet.'),
      h('div', { class: 'row' }, button('Make a copy now', (e) => busy(e.currentTarget as HTMLButtonElement, async () => { await http.post('backup'); app.redraw(); note('The copy is made.', 'good'); })))), own);
  }
  fill(root, h('header', { class: 'page-head' }, h('h1', null, http ? 'People and settings' : 'Settings')), h('div', { class: 'two' }, form, more));
}
function peopleCard(http: Http, people: Person[]) {
  const change = (args: object, said: string) => async (e: MouseEvent) => {
    await busy(e.currentTarget as HTMLButtonElement, async () => { await http.post('people/change', args); app.redraw(); note(said, 'good'); });
  };
  const me = app.status!.user.name;
  return h('section', { class: 'card' }, h('h2', null, 'People'), h('ul', { class: 'people' }, people.map((p) => h('li', { class: p.active ? '' : 'off' },
    h('div', { class: 'grow' }, h('b', null, p.name), h('div', { class: 'faint small' }, [p.admin ? 'Administrator' : 'User', p.active ? '' : 'switched off', p.last ? `last here ${moment(p.last)}` : 'never signed in'].filter(Boolean).join(' · '))),
    p.name === me ? h('span', { class: 'faint small' }, 'you') : h('div', { class: 'row tight' },
      button(p.admin ? 'Make user' : 'Make administrator', change({ name: p.name, admin: !p.admin }, 'Changed.'), { class: 'small' }),
      button('New password', () => ask({ title: `New password for ${p.name}`, ok: 'Set it', fields: [{ name: 'password', label: 'Password', type: 'password', required: true, hint: 'At least 10 characters.', autocomplete: 'new-password' }], act: async (v) => { await http.post('people/change', { name: p.name, password: v.password }); } }).then((v) => v && note('The new password is set.', 'good')), { class: 'small' }),
      button(p.active ? 'Switch off' : 'Switch on', change({ name: p.name, active: !p.active }, 'Changed.'), { class: 'small' }))))),
  h('div', { class: 'row' }, button('Add a person', async () => {
    const v = await ask({ title: 'Add a person', ok: 'Add', fields: [{ name: 'name', label: 'Name', required: true }, { name: 'password', label: 'First password', type: 'password', required: true, hint: 'At least 10 characters. They can change it.', autocomplete: 'new-password' }],
      act: async (v) => { await http.post('people/add', v); } });
    if (v) app.redraw();
  })));
}
async function changeOwn() {
  const http = app.back.http!;
  const v = await ask({ title: 'Change your password', ok: 'Change', fields: [{ name: 'old', label: 'Password now', type: 'password', required: true, autocomplete: 'current-password' }, { name: 'password', label: 'New password', type: 'password', required: true, hint: 'At least 10 characters.', autocomplete: 'new-password' }],
    act: async (v) => { await http.post('password', v); } });
  if (v) note('Your password is changed.', 'good');
}
