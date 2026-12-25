// Daily work: one report, one date. The database fills its columns, people type theirs.
import { app, day, go, isAdmin, link, moment, reportFrom, show, style } from './app.ts';
import { Refused } from './api.ts';
import { ask, busy, button, fill, h, icon, note, save, sign } from './dom.ts';
import { addDays, dateFrom, dateText, isNumber, plural, weekday } from './format.ts';
import { history } from './history.ts';
import { nothing, picker } from './proof.ts';
import type { Day, DayCell, DayColumn, DayRow } from './types.ts';

/** What the database calls a row that has no name in the report itself. */
function keyWords(r: DayRow): string {
  if (r.by_hand) return '';
  try {
    return (JSON.parse(r.key.replace(/#\d+$/, '')) as unknown[]).filter((x) => typeof x === 'string' || typeof x === 'number').join(' · ');
  } catch { return ''; }
}
export async function dailyScreen(root: HTMLElement, path: string[]) {
  const line = reportFrom(path[0]);
  if (!line) return fill(root, nothing());
  const today = app.status!.today;
  const iso = path[1] && /^\d{4}-\d\d-\d\d$/.test(path[1]) ? path[1] : today;
  const d = await app.back.call<Day>('day', { report: line.id, day: iso });
  new DayView(root, d).draw();
}

class DayView {
  root: HTMLElement;
  d: Day;
  /** What is typed and not saved: row key + heading. */
  drafts = new Map<string, string>();
  wrong = new Map<string, string>();
  bar = h('div', { class: 'savebar', hidden: true });
  constructor(root: HTMLElement, d: Day) {
    this.root = root;
    this.d = d;
  }
  id(row: string, heading: string) {
    return JSON.stringify([row, heading]);
  }
  draw() {
    const { d } = this;
    const today = app.status!.today;
    const to = (iso: string) => link('daily', d.report, iso);
    const box = h('input', { id: 'date', type: 'text', inputmode: 'numeric', value: day(d.day), size: 10, autocomplete: 'off',
      onchange: () => { const iso = dateFrom(box.value, style()); if (iso) location.hash = to(iso); else { note(`“${box.value}” is not a date. Write it like ${dateText('2026-07-31', style())}.`, 'bad'); box.value = day(d.day); } },
      onkeydown: (e: KeyboardEvent) => { if (e.key === 'Enter') box.blur(); } });
    const native = h('input', { type: 'date', class: 'ghost', tabindex: '-1', 'aria-hidden': 'true', value: d.day, max: today, onchange: () => { if (native.value) location.hash = to(native.value); } });
    const counting = d.door === 'book' ? 0 : d.rows.filter((r) => !r.left_out && !r.gone && !r.aside).length;
    fill(this.root,
      h('header', { class: 'page-head' }, h('h1', null, 'Daily work')),
      h('div', { class: 'row bar' }, picker(d.report, (id) => link('daily', id, d.day)) ?? h('b', { class: 'only' }, d.title),
        h('div', { class: 'picker' }, h('label', { for: 'date' }, 'Date'), h('div', { class: 'dates' },
          h('a', { class: 'btn square', href: to(addDays(d.day, -1)), 'aria-label': 'Day before' }, icon('left', 16)), box,
          button(icon('calendar', 16), () => { try { native.showPicker(); } catch { native.focus(); } }, { class: 'square', 'aria-label': 'Choose from a calendar' }), native,
          h('a', { class: 'btn square', href: to(addDays(d.day, 1)), 'aria-label': 'Day after' }, icon('right', 16)))),
        d.day !== today ? h('a', { class: 'btn', href: to(today) }, 'Today') : null,
        h('span', { class: 'grow' }),
        counting ? button([icon('file', 16), 'Generate workbook'], (e) => this.generate(e.currentTarget as HTMLButtonElement), { class: 'main' }) : null),
      this.state(d.rows.filter((r) => !r.left_out && !r.gone && !r.aside).length),
      d.rows.length ? this.table() : this.none(),
      this.bar,
      h('div', { class: 'row' }, d.may_type ? button([icon('plus', 16), 'Add a row by hand'], (e) => this.addRow(e.currentTarget as HTMLButtonElement)) : null,
        d.generated && isAdmin() ? button('Take the figures from the database again', () => this.refresh()) : null),
      history({ report: d.report, day: d.day }, 'Changes on this date'));
    this.count();
  }
  state(rows: number) {
    const { d } = this;
    const parts: (Node | string)[] = [];
    const door = {
      open: ['good', `Open. Blanks can be filled until ${day(d.until)}.`],
      late: ['warn', `Late entry. Blanks can be filled until ${day(d.until)}.`],
      closed: ['plain', `Closed since ${day(addDays(d.until, 1))}.` + (d.may_type ? ' You can still add or correct a value, with a reason.' : ' An administrator can still correct it.')],
      book: ['plain', `Already in the old workbook, ${d.workbook}. Its entries stay as they are; new work starts after them.`],
      future: ['plain', 'This date has not come yet.'],
    }[d.door] as [string, string];
    parts.push(h('span', { class: `dot ${door[0]}` }), h('b', null, `${weekday(d.day)} ${day(d.day)}`), ' ', door[1]);
    const more = [
      rows ? plural(rows, 'row') : '',
      d.door === 'book' ? 'from the database, to compare' : d.missing ? `${plural(d.missing, 'value')} still to type` : rows ? 'nothing left to type' : '',
      d.generated ? `workbook made ${moment(d.generated.at)} by ${d.generated.by}` : '',
    ].filter(Boolean).join(' · ');
    return h('div', { class: 'state-line' }, h('p', null, parts), more ? h('p', { class: 'faint' }, more) : null, this.copied(),
      d.touched ? h('p', { class: 'warn-box' }, `Vouchers of this date were entered, altered or deleted after its figures were taken (seen ${moment(d.touched)}). The workbook keeps the figures as they were.`, isAdmin() ? ' “Take the figures from the database again” below brings the new ones.' : ' An administrator can take the new ones.') : null,
      this.asked(),
      d.looked_up_by ? h('p', { class: 'faint' }, `People choose the rows of this report. Add a row, type ${d.looked_up_by.join(' and ')} and save: the database then fills in the other columns it knows.`)
        : !d.rows_from_db ? h('p', { class: 'warn-box' }, d.rows_rule ? 'The rule for the rows of this report is not in use, so nothing comes from the database. ' : 'The engine found no rule for which rows belong in this report, so people add them and type the values. ', h('a', { href: link('proof', d.report) }, 'See the proof')) : null);
  }
  /** Questions nobody has answered yet, and rows people add themselves. */
  asked() {
    const { d } = this;
    if (!d.asked.length) return null;
    const open = d.asked.filter((q) => q.state !== 'book');
    const own = d.asked.filter((q) => q.state === 'book' && !q.heading && q.rows.length);
    return [
      open.length ? h('div', { class: 'warn-box open-questions' }, h('b', null, plural(open.length, 'open question')),
        h('ul', { class: 'plain-list' }, open.map((q) => h('li', null, q.say, ' ', q.rows.length ? `${plural(q.rows.length, 'row is', 'rows are')} marked below.` : 'No such row comes from the database on this date; look whether one is missing.'))),
        h('a', { href: link('proof', d.report) }, isAdmin() ? 'Answer' : 'See the proof')) : null,
      own.map((q) => h('p', { class: 'warn-box' }, `${q.say} People add these rows by hand: ${plural(q.rows.length, 'row')} of the database ${q.rows.length === 1 ? 'is' : 'are'} not used, and none was added yet.`)),
    ];
  }
  /** A quiet sign on a row or a cell that a question is about. */
  mark(r: DayRow, c: DayColumn, first: boolean) {
    const about = this.d.asked.filter((q) => q.state !== 'book' && q.rows.includes(r.key) && (q.heading === null ? first : q.heading === c.heading));
    return about.length ? sign(about.map((q) => q.say).join(' ')) : null;
  }
  /** Rows of a database server can come from a copy of it; then people see how old it is. */
  copied() {
    const { copy } = this.d;
    if (!copy) return null;
    const over = this.d.day < app.status!.today;
    if (copy.files) return h('p', { class: copy.whole ? 'faint' : 'warn-box' }, `The newest export in the folder is of ${moment(copy.at)}.${copy.whole ? '' : ' What was entered after that is not here.'}`);
    const said = copy.whole ? `The database was read ${moment(copy.at)}.`
      : over ? `The database was read ${moment(copy.at)}, before this date was over. Rows can be missing, so no workbook is made from it.`
        : `The database was read ${moment(copy.at)}. What came in later is not here yet.`;
    return h('div', { class: copy.whole || !over ? 'row faint' : 'row warn-box' }, h('span', null, said, copy.trouble && !copy.whole ? ` The last try failed: ${copy.trouble}` : ''),
      button('Read it again', (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
        if (!(await this.safe())) return;
        this.d = await app.back.call<Day>('renew', { report: this.d.report, day: this.d.day });
        this.draw();
        note('The figures are up to date.', 'good');
      }), { class: 'small' }));
  }
  none() {
    const { d } = this;
    return h('div', { class: 'empty small' }, h('p', null, d.door === 'future' ? 'Come back on the day.' : d.copy && !d.copy.whole ? 'Nothing for this report on this date in what was read so far.' : d.rows_from_db ? 'The database has nothing for this report on this date.' : 'No rows yet. Add them by hand.'));
  }
  table() {
    const { d } = this;
    const cols = d.columns.map((c, i) => [c, i] as const).filter(([c]) => !(c.date && c.derived) && c.use !== 'blank');
    const lists = cols.filter(([c]) => c.use !== 'db' && c.usual.length).map(([c, i]) => h('datalist', { id: `list-${i}` }, c.usual.map((u) => h('option', { value: u }))));
    const typing = (c: DayColumn) => ['typed', 'waiting', 'db_typed'].includes(c.use);
    return h('div', { class: 'card flush' }, lists, h('div', { class: 'scroll grid-wrap', tabindex: '-1' }, h('table', { class: 'grid stack', onkeydown: (e: KeyboardEvent) => this.keys(e) },
      h('thead', null, h('tr', null, cols.map(([c]) => h('th', { class: [isNumber(c.kind) ? 'num' : '', typing(c) ? 'typing' : ''].join(' ') }, c.heading, typing(c) ? icon('pen', 13) : c.use === 'formula' ? icon('sum', 13) : null)), h('th', { class: 'tools' }, h('span', { class: 'sr' }, 'Row')))),
      h('tbody', null, d.rows.map((r, n) => this.row(r, n, cols))))));
  }
  row(r: DayRow, n: number, cols: (readonly [DayColumn, number])[]) {
    const { d } = this;
    const name = cols.map(([c, i]) => (c.kind === 'Text' && !c.derived ? show(r.cells[i]!.v) : '')).find(Boolean) || keyWords(r) || `row ${n + 1}`;
    const tools = r.gone ? h('span', { class: 'faint small' }, 'No longer in the database')
      : r.aside ? h('span', { class: 'faint small' }, 'People add these by hand')
      : r.left_out ? (d.may_type ? button('Put back', (e) => this.leaveOut(r, name, true, e.currentTarget as HTMLButtonElement), { class: 'quiet small' }) : 'left out')
      : d.may_type ? button(icon('close', 14), (e) => this.leaveOut(r, name, false, e.currentTarget as HTMLButtonElement), { class: 'quiet', title: r.by_hand ? 'Remove this row' : 'Leave this row out', 'aria-label': `${r.by_hand ? 'Remove' : 'Leave out'} ${name}` }) : null;
    return h('tr', { class: [r.left_out || r.aside ? 'out' : '', r.gone ? 'gone' : '', r.by_hand ? 'hand-row' : ''].join(' ') },
      cols.map(([c, i], k) => h('td', { 'data-label': c.heading, class: [isNumber(c.kind) ? 'num' : '', r.cells[i]!.open ? 'typing' : ''].join(' ') }, this.mark(r, c, k === 0), this.cell(r, c, r.cells[i]!, name))),
      h('td', { class: 'tools' }, tools));
  }
  cell(r: DayRow, c: DayColumn, v: DayCell, name: string) {
    const look = { percent: c.percent, decimals: c.decimals };
    const text = show(v.v, look);
    if (v.open) {
      const id = this.id(r.key, c.heading);
      const said = h('span', { class: 'cell-problem', role: 'alert' }, this.wrong.get(id) ?? '');
      const box = h('input', {
        type: 'text', class: 'cell', value: this.drafts.get(id) ?? text, 'data-row': r.key, 'data-heading': c.heading, 'data-was': text,
        'aria-label': `${c.heading}, ${name}`, autocomplete: 'off', inputmode: isNumber(c.kind) ? 'decimal' : 'text',
        list: c.usual.length && !isNumber(c.kind) ? `list-${this.d.columns.indexOf(c)}` : null,
        placeholder: c.kind === 'Date' ? style() : '',
        title: v.db !== undefined ? `A person types this one, as in the old workbook. The database says ${show(v.db, look) || 'nothing'}.` : c.use === 'db_typed' && text ? 'From the database. You can change it.' : null,
        oninput: () => {
          if (box.value.trim() === text) this.drafts.delete(id); else this.drafts.set(id, box.value);
          box.classList.toggle('changed', this.drafts.has(id));
          this.wrong.delete(id);
          said.textContent = '';
          this.count();
        },
      });
      box.classList.toggle('changed', this.drafts.has(id));
      // The name of a block of columns is typed; what the database calls the row tells which one it is.
      const about = c.derived && keyWords(r);
      return [box, about ? h('span', { class: 'faint small' }, `In the database: ${about}`) : null, said];
    }
    if (v.by) {
      const about = `${c.heading}, ${name}: saved by ${v.by}, ${moment(v.at!)}` + (v.db !== undefined ? `. The database says ${show(v.db, look)}` : '');
      const inner = [h('span', null, text || 'blank'), icon('lock', 12)];
      return this.d.may_correct ? button(inner, () => this.correct(r, c, v, name), { class: 'saved', title: about + '. Click to correct.', 'aria-label': `${text || 'blank'}. ${about}. Correct it` }) : h('span', { class: 'saved', title: about }, inner);
    }
    if (c.use === 'formula') return h('span', { class: 'faint', title: 'The workbook works this out' }, '=');
    if (c.use === 'running' && !text) return h('span', { class: 'faint', title: 'Numbered when the workbook is made' }, '#');
    return text;
  }
  /** Enter and the arrows walk down a column, as in a spreadsheet. */
  keys(e: KeyboardEvent) {
    const box = e.target as HTMLInputElement;
    if (!box.classList.contains('cell')) return;
    const down = e.key === 'Enter' ? (e.shiftKey ? -1 : 1) : e.key === 'ArrowDown' && !box.list ? 1 : e.key === 'ArrowUp' && !box.list ? -1 : 0;
    if (!down) return;
    e.preventDefault();
    const same = [...this.root.querySelectorAll<HTMLInputElement>('input.cell')].filter((x) => x.dataset.heading === box.dataset.heading);
    const next = same[same.indexOf(box) + down];
    next?.focus();
    next?.select();
  }
  count() {
    const n = this.drafts.size;
    app.unsaved = n;
    this.bar.hidden = n === 0;
    if (n && !this.bar.firstChild)
      fill(this.bar, h('span', { class: 'savebar-text' }), h('span', { class: 'faint small keys' }, 'Ctrl + S'),
        button('Forget', async () => { this.drafts.clear(); this.wrong.clear(); this.draw(); }), button('Save', (e) => this.save(e.currentTarget as HTMLButtonElement), { class: 'main', id: 'save' }));
    const t = this.bar.querySelector('.savebar-text');
    if (t) t.textContent = `${plural(n, 'value')} not saved. Saved values are locked.`;
  }
  async save(b: HTMLButtonElement | null) {
    const { d } = this;
    if (!this.drafts.size) return true;
    let reason = '';
    if (d.needs_reason) {
      const v = await ask({ title: 'This date is closed', text: 'You can still add these values. The reason goes into the history.', fields: [{ name: 'reason', label: 'Reason', required: true }], ok: 'Save' });
      if (!v) return false;
      reason = v.reason!;
    }
    const values = [...this.drafts].map(([k, text]) => { const [row, heading] = JSON.parse(k); return { row, heading, text }; });
    const at = document.activeElement as HTMLInputElement | null;
    const spot = at?.dataset?.row ? [at.dataset.row, at.dataset.heading] : null;
    const done = await busy(b, async () => {
      try {
        const next = await app.back.call<Day>('save', { report: d.report, day: d.day, values, reason });
        this.drafts.clear();
        this.wrong.clear();
        this.d = next;
        this.draw();
        note(`${plural(next.saved ?? 0, 'value')} saved and locked.`, 'good');
        return true;
      } catch (e) {
        if (e instanceof Refused && e.cells.length) {
          this.wrong = new Map(e.cells.map((c) => [this.id(c.row, c.heading), c.say]));
          this.draw();
          const first = [...this.root.querySelectorAll<HTMLInputElement>('input.cell')].find((x) => this.wrong.has(this.id(x.dataset.row!, x.dataset.heading!)));
          first?.focus();
        }
        throw e;
      }
    });
    if (done && spot) [...this.root.querySelectorAll<HTMLInputElement>('input.cell')].find((x) => x.dataset.row === spot[0] && x.dataset.heading === spot[1])?.focus();
    return done ?? false;
  }
  async safe() {
    if (!this.drafts.size) return true;
    const v = await ask({ title: 'Save first?', text: `${plural(this.drafts.size, 'typed value is', 'typed values are')} not saved yet. Saved values are locked.`, ok: 'Save and go on' });
    return v ? this.save(null) : false;
  }
  async change(b: HTMLButtonElement | null, method: string, args: object, said?: string) {
    await busy(b, async () => {
      this.d = await app.back.call<Day>(method, { report: this.d.report, day: this.d.day, ...args });
      this.draw();
      if (said) note(said, 'good');
    });
  }
  async addRow(b: HTMLButtonElement) {
    if (!(await this.safe())) return;
    let reason = '';
    if (this.d.needs_reason) {
      const v = await ask({ title: 'Add a row to a closed date', fields: [{ name: 'reason', label: 'Reason', required: true }], ok: 'Add' });
      if (!v) return;
      reason = v.reason!;
    }
    await this.change(b, 'add_row', { reason });
    const last = this.root.querySelector('tbody tr:last-child input.cell') as HTMLInputElement | null;
    last?.focus();
  }
  async leaveOut(r: DayRow, name: string, back: boolean, b: HTMLButtonElement) {
    if (!(await this.safe())) return;
    if (back && !this.d.needs_reason) return this.change(b, 'leave_out', { row: r.key, back }, `${name} is back in the report.`);
    if (r.by_hand && !r.cells.some((c) => c.by) && !this.d.needs_reason) return this.change(b, 'leave_out', { row: r.key, reason: 'not needed' });
    const v = await ask({ title: back ? `Put ${name} back?` : r.by_hand ? `Remove ${name}?` : `Leave ${name} out of this report?`,
      text: back || r.by_hand ? undefined : 'The database has this row. It stays there; only this report goes without it.',
      fields: [{ name: 'reason', label: 'Reason', required: true }], ok: back ? 'Put back' : r.by_hand ? 'Remove' : 'Leave out',
      act: async (v) => { this.d = await app.back.call<Day>('leave_out', { report: this.d.report, day: this.d.day, row: r.key, back, reason: v.reason }); } });
    if (v) this.draw();
  }
  async correct(r: DayRow, c: DayColumn, v: DayCell, name: string) {
    if (!(await this.safe())) return;
    const look = { percent: c.percent, decimals: c.decimals };
    const ok = await ask({ title: `Correct ${c.heading}`, ok: 'Correct',
      text: [h('p', null, `${name}. Saved by ${v.by}, ${moment(v.at!)}: `, h('b', null, show(v.v, look) || 'blank'), '.'), v.db !== undefined ? h('p', { class: 'faint' }, `The database says ${show(v.db, look)}.`) : null],
      fields: [{ name: 'text', label: 'Right value', value: show(v.v, look), list: c.usual }, { name: 'reason', label: 'Reason', required: true, hint: 'Both values, your name and the reason stay in the history.' }],
      act: async (f) => { this.d = await app.back.call<Day>('correct', { report: this.d.report, day: this.d.day, reason: f.reason, values: [{ row: r.key, heading: c.heading, text: f.text }] }); } });
    if (ok) { this.draw(); note(`${c.heading} is corrected.`, 'good'); }
  }
  async refresh() {
    if (!(await this.safe())) return;
    const v = await ask({ title: 'Take the figures from the database again?', text: 'The workbook of this date was made with the figures of that moment. Typed values stay as they are.', fields: [{ name: 'reason', label: 'Reason', required: true }], ok: 'Take them again',
      act: async (f) => { this.d = await app.back.call<Day>('refresh', { report: this.d.report, day: this.d.day, reason: f.reason }); } });
    if (v) { this.draw(); note('The figures are up to date. Generate the workbook again to use them.', 'good'); }
  }
  async generate(b: HTMLButtonElement) {
    if (!(await this.safe())) return;
    const { d } = this;
    const yes = { anyway: false, looked: false };
    const run = async () => {
      const f = await app.back.file('generate', { report: d.report, day: d.day, ...yes });
      save(f.blob, f.name);
      this.d = await app.back.call<Day>('day', { report: d.report, day: d.day });
      this.draw();
      note(`${f.name} is ready in your downloads.`, 'good');
      // These need a person, so they stay until somebody has read them.
      if (f.notes.length) await ask({ title: 'Look at this in the workbook', text: h('ul', null, f.notes.map((n) => h('li', null, n))), ok: 'I have read it', only: true });
    };
    const blanks = async (e: Refused) => {
      yes.anyway = true;
      return ask({ title: 'Make the workbook with blanks?', text: `${e.message} ${d.door === 'closed' ? "They can still be added, with a reason, and the workbook made again." : `You can fill them until ${day(d.until)} and make it again.`}`, ok: 'Make it anyway' });
    };
    const questions = async (e: Refused) => {
      yes.looked = true;
      return ask({ title: 'Have you looked at this?', ok: 'I have looked, make it',
        text: [h('p', null, e.message), h('ul', { class: 'plain-list' }, e.questions.map((q) => h('li', null, q.say, ' ', q.do,
          q.rows.length ? h('div', { class: 'faint small' }, q.rows.slice(0, 12).join(' | ') + (q.rows.length > 12 ? ` and ${q.rows.length - 12} more` : '')) : null))),
          h('p', { class: 'faint' }, isAdmin() ? 'Your yes is for this workbook and stays in the history. To answer the question for good, open Proof.' : 'Your yes is for this workbook and stays in the history. An administrator can answer the question for good.')] });
    };
    // A new draw replaces the button, so the wait is shown on the one that was pressed.
    await busy(b, async () => {
      // The reasons stay until somebody has read them.
      const stopped = async (e: unknown) => {
        if (!(e instanceof Refused) || !e.faults.length) throw e;
        await ask({ title: 'No workbook was made', text: h('div', null, h('p', null, e.message.replace(/^No workbook was made\. /, '')), h('ul', null, e.faults.map((f) => h('li', null, f))), h('p', null, 'Give this list to whoever looks after the app. It is a fault in the app, not in what you typed.')), ok: 'I have read it', only: true });
      };
      for (;;) {
        try {
          return await run();
        } catch (e) {
          if (!(e instanceof Refused) || !(e.missing || e.questions.length)) return stopped(e);
          if (!(e.missing ? await blanks(e) : await questions(e))) return;
        }
      }
    });
  }
}
document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's' && app.unsaved) {
    e.preventDefault();
    document.getElementById('save')?.click();
  }
});
export const openDay = (report: string, iso: string) => go('daily', report, iso);
