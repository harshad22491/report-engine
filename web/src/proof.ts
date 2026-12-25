// Proof: every column, where it comes from, how it was tested. Nothing unsure may look sure.
import { app, day, go, isAdmin, link, moment, reload, reportFrom, show } from './app.ts';
import { ask, busy, button, fill, h, icon, note } from './dom.ts';
import { plural, share } from './format.ts';
import type { Checked, ColumnDetail, Decision, Proof, ProofColumn, Question, Shown, Verdict } from './types.ts';

const verdicts: Record<Verdict, [string, string, string]> = {
  proved: ['good', 'check', 'Proved'],
  check: ['warn', 'alert', 'Check this'],
  unsure: ['doubt', 'ask', 'Not sure'],
  typed: ['hand', 'pen', 'People type this'],
  formula: ['plain', 'sum', 'Excel formula'],
  constant: ['plain', 'same', 'Always the same'],
  running: ['plain', 'count', 'Counts 1, 2, 3'],
  blank: ['plain', 'dash', 'Always blank'],
};
function chip(tone: string, sign: string, text: string) {
  return h('span', { class: `chip ${tone}` }, icon(sign, 14), text);
}
/** A decision by a person outranks the engine's word, but keeps its number in sight. */
export function badge(v: Verdict, d: Decision | null) {
  if (!d) return chip(...verdicts[v]);
  if (d.action === 'reject') return chip('hand', 'pen', 'People type this');
  const weak = d.cells != null && d.matched != null && d.matched < 0.98 * d.cells;
  if (d.source === 'typed') return chip('hand', 'pen', 'People type this');
  const word = d.action === 'accept' ? (v === 'proved' ? 'Proved, accepted' : 'Accepted') : 'Corrected';
  return weak || (d.action === 'accept' && v === 'unsure')
    ? chip('warn', 'alert', word + ', not always right')
    : chip(d.action === 'accept' && v === 'proved' ? 'good' : 'person', 'check', word);
}
function meter(right: number, all: number) {
  const p = all ? right / all : 0;
  const tone = p >= 0.98 ? 'good' : p >= 0.9 ? 'warn' : 'doubt';
  return h('span', { class: `meter ${tone}`, 'aria-hidden': 'true' }, h('i', { style: `width:${Math.floor(p * 100)}%` }));
}
function tested(c: ProofColumn) {
  const d = c.decision;
  if (d?.action === 'correct' && d.cells != null)
    return [meter(d.matched ?? 0, d.cells), h('span', null, `${d.matched} of ${d.cells} right in the old file`)];
  if (d && d.source === 'typed') return h('span', { class: 'faint' }, '–');
  if (['typed', 'formula', 'constant', 'running', 'blank'].includes(c.verdict) || !c.score || !(c.score.cells + c.score.held_cells))
    return h('span', { class: 'faint' }, c.verdict === 'typed' ? `Filled in ${share(Math.round(c.filled * 1000), 1000)} of rows` : '–');
  const s = c.score;
  if (!s.held_cells) return h('span', { class: 'warn-text' }, 'Not tested on dates kept aside');
  return [meter(s.held_matched, s.held_cells),
    h('span', null, `${s.held_matched.toLocaleString('en')} of ${s.held_cells.toLocaleString('en')}`, h('span', { class: 'faint' }, ` · ${share(s.held_matched, s.held_cells)}`))];
}

export async function proofScreen(root: HTMLElement, path: string[]) {
  const line = reportFrom(path[0]);
  if (!line) return fill(root, nothing());
  const p = await app.back.call<Proof>('proof', { report: line.id });
  const open = path[1] !== undefined ? p.columns.find((c) => c.heading === path[1]) : undefined;
  const list = h('div', { class: 'main-col' }, picker(line.id), head(p), questionsCard(p), rowsCard(p), columnsCard(p, open?.heading));
  const side = h('aside', { class: 'side', hidden: !open, 'aria-label': 'Column' });
  fill(root, h('div', { class: open ? 'split open' : 'split' }, list, side));
  if (open) await detail(side, p, open.heading);
}
export function nothing() {
  return h('div', { class: 'empty' }, icon('proof', 36), h('h2', null, 'Nothing to show yet'),
    h('p', null, 'Choose the database and the Excel files first. The engine then finds the rule behind every column.'),
    h('a', { class: 'btn main', href: link('setup') }, 'Go to Set up'));
}
export function picker(current: string, to: (id: string) => string = (id) => link('proof', id)) {
  const all = app.status!.reports;
  if (all.length < 2) return null;
  return h('div', { class: 'picker' }, h('label', { for: 'pick' }, 'Report'),
    h('select', { id: 'pick', onchange: (e: Event) => { location.hash = to((e.target as HTMLSelectElement).value); } },
      all.map((r) => h('option', { value: r.id, selected: r.id === current }, r.title))));
}
function head(p: Proof) {
  const own = p.columns.filter((c) => !c.derived);
  const n = (f: (c: ProofColumn) => boolean) => own.filter(f).length;
  const settled = (c: ProofColumn) => c.used === 'db' || c.used === 'db_typed';
  const parts: [number, string, string][] = [
    [n(settled), 'filled from the database', 'good'],
    [n((c) => c.used === 'waiting'), 'to check first', 'warn'],
    [n((c) => c.used === 'typed'), 'typed by people', 'hand'],
    [n((c) => ['formula', 'constant', 'running', 'blank'].includes(c.used)), 'done by the workbook', 'plain'],
  ];
  return h('header', { class: 'page-head' }, h('h1', null, p.title),
    h('p', { class: 'faint' }, [p.workbook, p.layout, `${plural(p.rows, 'row')}`, p.from ? `${day(p.from)} to ${day(p.to)}` : ''].filter(Boolean).join(' · ')),
    h('ul', { class: 'counts' }, parts.filter((x) => x[0]).map(([k, t, tone]) => h('li', { class: tone }, h('b', null, k), ' ', t))));
}
/** What the old workbook and the database do not agree on. Only the company knows which one is right. */
function questionsCard(p: Proof) {
  const all = p.questions.filter((q) => q.state !== 'moot');
  if (!all.length) return null;
  const n = all.filter((q) => q.state === 'open').length, later = all.filter((q) => q.state === 'later').length;
  return h('section', { class: 'card', id: 'questions' }, h('div', { class: 'card-head' }, h('h2', null, 'Which one is right?'), n ? chip('warn', 'ask', plural(n, 'open question')) : later ? chip('warn', 'ask', `${later} to ask later`) : chip('person', 'check', 'Answered')),
    h('p', { class: 'faint' }, 'Here the old workbook and the database go different ways. Ask the person who fills the workbook.'),
    h('ul', { class: 'questions' }, all.map((q) => question(p, q))));
}
function question(p: Proof, q: Question) {
  const chips: Record<string, HTMLElement> = {
    open: chip('warn', 'ask', 'Open'), later: chip('warn', 'ask', 'Ask later'),
    database: chip('person', 'check', 'The database is right'), book: chip('hand', 'pen', 'The workbook is right: a person types these'),
  };
  const meaning = q.heading
    ? { open: `Until this is answered these rows are marked in the daily work, and nobody makes a workbook without a clear yes.`,
      later: `The rows stay marked. The workbook can be made, and says each time that this is open.`,
      database: `${q.heading} comes from the database on these rows too.`,
      book: `A person types ${q.heading} on these rows; on the others it comes from the database.` }
    : { open: `Until this is answered nobody makes a workbook without a clear yes.`,
      later: `The workbook can be made, and says each time that this is open.`,
      database: 'The rows are taken as the database has them.',
      book: 'The rows of the database for these are not used; people add them by hand.' };
  const answer = (says: Question['state'] | null, title: string, text: string, ok: string, need = true) => async () => {
    const v = await ask({ title, text: [h('p', null, q.say), h('p', null, text)], ok,
      fields: [{ name: 'note', label: need ? 'Who said so, or why' : 'Note (optional)', required: need, hint: 'It stays in the history, with your name.' }],
      act: async (v) => { await app.back.call('settle', { report: p.id, doubt: q.id, says, note: v.note }); } });
    if (v) { await reload(); app.redraw(); }
  };
  const col = p.columns.find((c) => c.heading === q.heading);
  const others = col && col.used === 'waiting' ? ` The other rows get ${q.heading} from the database too${col.score?.held_cells ? `: on the dates kept aside it was right on ${col.score.held_matched} of ${col.score.held_cells} cells` : ''}.` : '';
  const kept = ' Dates whose workbook is already made keep their figures.';
  return h('li', null, h('p', { class: 'lead' }, q.say), h('p', { class: 'row tight' }, chips[q.state]!, h('span', { class: 'faint' }, meaning[q.state as 'open'])),
    q.answer ? h('p', { class: 'faint small' }, `Answered by ${q.answer.by}, ${moment(q.answer.at)}${q.answer.note ? `: ${q.answer.note}` : ''}`) : null,
    q.text ? h('details', null, h('summary', null, 'In the words of the check'), h('p', { class: 'faint' }, q.text)) : null,
    !isAdmin() ? (q.answer ? null : h('p', { class: 'faint' }, 'An administrator can answer this.')) : h('div', { class: 'row' },
      q.state === 'database' ? null : button('The database is right', answer('database', 'The database is right?', (q.heading ? `${q.heading} is then filled from the database on these rows.${others}` : 'The rows are then taken as the database has them.') + kept, 'Yes, the database')),
      q.state === 'book' ? null : button('The workbook is right', answer('book', 'The workbook is right?', (q.heading ? `A person then types ${q.heading} on these rows.${others}` : 'The rows of the database for these are then not used, and people add them by hand.') + kept, 'Yes, a person types these')),
      q.state === 'later' ? null : button('Ask later', answer('later', 'Ask later?', 'Workbooks can be made in the meantime. Each one, and the history, says that this is still open.', 'Ask later', false)),
      q.answer ? button('Take the answer back', () => busy(null, async () => { await app.back.call('settle', { report: p.id, doubt: q.id, says: null }); await reload(); app.redraw(); }), { class: 'quiet' }) : null));
}
function rowsCard(p: Proof) {
  const r = p.rowset;
  const s = r.score;
  const chips: Record<string, HTMLElement> = {
    proved: chip('good', 'check', 'Proved'), check: chip('warn', 'alert', 'Check this first'), typed: chip('hand', 'pen', 'People choose the rows'),
  };
  const state = r.decision && !(r.by_people && r.decision.action === 'accept')
    ? r.decision.action === 'reject' ? chip('hand', 'pen', 'People choose the rows') : chip('person', 'check', r.decision.action === 'accept' ? 'Accepted' : 'Corrected')
    : r.verdict === 'proved' && p.questions.some((q) => !q.heading && (q.state === 'open' || q.state === 'later')) ? chip('warn', 'ask', 'Proved, but a question is open')
    : chips[r.verdict] ?? chips.check!;
  const body = h('section', { class: 'card rows-card' }, h('div', { class: 'card-head' }, h('h2', null, 'Which rows are in this report'), state),
    h('p', null, r.explain ?? 'The engine found no rule for this. People decide which rows are there and add them by hand.'));
  if (r.exact) body.append(h('details', null, h('summary', null, 'In the words of the database'), h('p', { class: 'exact' }, r.exact)));
  if (r.sql) body.append(h('details', null, h('summary', null, 'The SELECT'), h('pre', { class: 'rule', tabindex: '0' }, r.sql)));
  if (r.explain && s.rows) {
    body.append(h('p', { class: 'fact' }, h('b', null, `${s.rows_found.toLocaleString('en')} of ${s.rows.toLocaleString('en')}`), ' rows of the workbook found this way. ',
      s.rows_extra ? h('span', null, h('b', null, s.rows_extra.toLocaleString('en')), ` more ${s.rows_extra === 1 ? 'row comes' : 'rows come'} from the database but ${s.rows_extra === 1 ? 'is' : 'are'} not in the workbook.`) : 'Nothing extra.'));
  }
  if (r.decision?.action === 'correct' && r.decision.cells != null)
    body.append(h('p', { class: 'fact' }, `As corrected: ${r.decision.matched} of ${r.decision.cells} rows found.`));
  if (r.doubt && !r.decision) body.append(h('p', { class: 'warn-box' }, r.doubt));
  if (p.rows_wait) body.append(h('p', { class: 'warn-box' }, p.rows_wait));
  else if (!r.used && r.explain && !r.decision)
    body.append(h('p', { class: 'warn-box' }, 'Until somebody accepts this rule, no row and no column is filled from the database.'));
  if (r.only_in_book.length || r.only_in_db.length) {
    const list = (title: string, items: HTMLElement[], all: number) => items.length ? [h('h3', null, title), h('ul', { class: 'plain-list' }, items),
      all > items.length ? h('p', { class: 'faint small' }, `The newest ${items.length} of ${all.toLocaleString('en')} are shown.`) : null] : null;
    const most = p.rows_wait ? 50 : 12;
    body.append(h('details', { open: !!p.rows_wait }, h('summary', null, 'Rows that do not fit'), h('div', { class: r.only_in_book.length && r.only_in_db.length ? 'two' : '' },
      h('div', null, list('In the workbook, not in the database', r.only_in_book.slice(0, most).map((x) => h('li', null, h('code', null, x.at), ' ', x.day ? day(x.day) + ' · ' : '', x.row)), s.rows - s.rows_found)),
      h('div', null, list('In the database, not in the workbook', r.only_in_db.slice(0, most).map((x) => h('li', null, x)), s.rows_extra)))));
  }
  if (p.trouble) body.append(h('p', { class: 'warn-box' }, `The rules could not be set beside the old file: ${p.trouble}`));
  if (r.decision) body.append(who(r.decision));
  if (isAdmin() && r.explain) {
    const act = (action: string, extra = {}) => async (e: MouseEvent) => {
      await busy(e.currentTarget as HTMLButtonElement, async () => {
        await app.back.call('decide', { report: p.id, heading: '', action, ...extra });
        await reload();
        app.redraw();
      });
    };
    const yesToRows = async () => {
      const v = await ask({ title: 'Are these the right rows?', ok: 'Yes, use them', danger: true,
        text: [h('p', null, `${s.rows_found.toLocaleString('en')} of ${s.rows.toLocaleString('en')} rows of the workbook are in the database, and ${s.rows_extra.toLocaleString('en')} more would come that are not in the workbook. The check did not accept this by itself.`), h('p', null, 'After your yes the daily work takes the rows and the proved columns from the database.')],
        fields: [{ name: 'note', label: 'Why they are right', required: true, hint: 'It stays in the history, with your name.' }],
        act: async (v) => { await app.back.call('decide', { report: p.id, heading: '', action: 'accept', note: v.note }); } });
      if (v) { await reload(); app.redraw(); }
    };
    if (p.rows_wait) body.append(h('p', { class: 'faint' }, 'Look at these rows with the person who fills the workbook. If you are not sure, leave it as it is: people go on adding the rows by hand.'));
    body.append(h('div', { class: 'row' },
      r.decision ? button('Take the decision back', act('undo')) : [
        r.verdict !== 'check' ? null : p.rows_wait ? button('These are the right rows', yesToRows, { class: 'main' }) : button('Accept', act('accept'), { class: 'main' }),
        button(r.sql && r.verdict === 'typed' ? 'Do not use the SELECT' : 'Reject: people choose the rows', act('reject'))],
      r.sql ? null : button('Correct the condition', () => correctRows(p))));
  }
  return body;
}
async function correctRows(p: Proof) {
  const v = await ask({
    title: 'Which records belong in the report', ok: 'Use this condition',
    text: h('p', null, 'Only records for which this holds. The table is called ', h('code', null, 'row'), '. Leave it empty to take every record.'),
    fields: [{ name: 'rule', label: 'Condition', long: true, value: p.rowset.filter === 'true' ? '' : p.rowset.filter ?? '', hint: "Example: row.status <> 'CANCELLED' and row.branch in (1, 2)" },
      { name: 'note', label: 'Note (optional)' }],
    act: async (v) => { await app.back.call('decide', { report: p.id, heading: '', action: 'correct', rule: v.rule, note: v.note }); },
  });
  if (v) { await reload(); app.redraw(); }
}
function who(d: Decision) {
  const did = { accept: 'Accepted', reject: 'Rejected', correct: 'Corrected' }[d.action];
  return h('p', { class: 'faint small' }, `${did} by ${d.by}, ${moment(d.at)}${d.note ? `: ${d.note}` : ''}`);
}
function columnsCard(p: Proof, open?: string) {
  const rank = (c: ProofColumn) => (c.derived ? 1 : 0);
  const cols = [...p.columns].sort((a, b) => rank(a) - rank(b));
  const rows = cols.map((c) => {
    const target = c.heading === open ? link('proof', p.id) : link('proof', p.id, c.heading);
    return h('tr', { class: c.heading === open ? 'on' : '', onclick: (e: Event) => { if (!(e.target as Element).closest('a')) location.hash = target; } },
      h('th', { scope: 'row' }, h('a', { href: target, 'aria-expanded': String(c.heading === open) }, c.heading || `Column ${c.letter}`),
        c.derived ? h('span', { class: 'faint small' }, ' from the layout') : null),
      h('td', { class: 'explain' }, explain(c, p)),
      h('td', { class: 'tested' }, tested(c)),
      h('td', { class: 'state' }, waits(c, p) ? chip('warn', 'ask', waits(c, p)!) : badge(c.verdict, c.decision)));
  });
  return h('section', { class: 'card flush' }, h('table', { class: 'proof-table' },
    h('thead', null, h('tr', null, h('th', null, 'Column'), h('th', { class: 'explain' }, 'Where it comes from'), h('th', null, 'Right on dates kept aside'), h('th', null, 'So'))),
    h('tbody', null, rows)),
    h('p', { class: 'foot faint small' }, 'The latest dates are kept aside: the rule is found without them and then tested on them.'));
}
const asked = (c: ProofColumn, p: Proof) => p.questions.some((q) => q.heading === c.heading && (q.state === 'open' || q.state === 'later'));
/** Nothing says "Proved" while nobody has said yes to what it stands on. */
function waits(c: ProofColumn, p: Proof) {
  if (c.used !== 'waiting' || c.decision) return null;
  return asked(c, p) ? 'Waits for an answer' : p.rows_wait ? 'Waits for the rows' : null;
}
function explain(c: ProofColumn, p: Proof) {
  if (c.used === 'waiting' && !c.decision && asked(c, p)) return 'There is a rule for it, but for some rows the workbook and the database say different things. See the question above. Until it is answered, people type this.';
  const said = p.questions.filter((q) => q.heading === c.heading && (q.state === 'book' || q.state === 'database')).map((q) => q.state);
  if (said.length && (c.used === 'db' || c.used === 'db_typed')) return said.includes('book') ? 'From the database, except on the rows of the question above, which a person types.' : 'From the database, on the rows of the question above too.';
  const d = c.decision;
  if (d?.source === 'typed') return 'A person types this.';
  if (d?.action === 'correct') return d.source === 'rule' || d.source === 'rule_then_typed' ? 'By the rule a person wrote.' : 'Set by a person.';
  return c.explain || { typed: 'A person types this.', formula: 'The workbook works it out from other columns.', blank: 'Nothing is ever filled in here.' }[c.verdict as string] || '';
}

async function detail(side: HTMLElement, p: Proof, heading: string) {
  const c = await app.back.call<ColumnDetail>('column', { report: p.id, heading });
  const close = () => go('proof', p.id);
  side.onkeydown = (e) => { if (e.key === 'Escape') close(); };
  const act = (action: string, extra = {}) => (e: MouseEvent) => busy(e.currentTarget as HTMLButtonElement, async () => {
    await app.back.call('decide', { report: p.id, heading, action, ...extra });
    await reload();
    app.redraw();
  });
  const accept = async (e: MouseEvent) => {
    const b = e.currentTarget as HTMLButtonElement;
    const s = c.score;
    const text = c.verdict === 'unsure'
      ? `The engine itself does not trust this rule${c.checked ? `: it is right on ${c.checked.matched} of ${c.checked.cells} cells of the old file` : ''}. If you accept it, the daily work will fill this column with it.${c.why ? ' ' + c.why : ''}`
      : s && s.held_cells ? `On the dates kept aside it was right on ${s.held_matched} of ${s.held_cells} cells.` : 'This rule was not tested on any date kept aside.';
    if (await ask({ title: `Use this rule for ${heading}?`, text, ok: 'Use it', danger: c.verdict === 'unsure' }))
      await busy(b, async () => { await app.back.call('decide', { report: p.id, heading, action: 'accept' }); await reload(); app.redraw(); });
  };
  const s = c.score;
  const ruleKind = c.rule !== null && c.decision?.source !== 'typed';
  fill(side,
    h('div', { class: 'side-head' }, h('div', null, h('p', { class: 'faint small' }, `Column ${c.letter || '–'} · ${p.title}`), h('h2', { tabindex: '-1' }, heading)),
      button(icon('close'), close, { class: 'quiet', 'aria-label': 'Close' })),
    h('div', { class: 'side-body' },
      h('p', null, waits(c, p) ? chip('warn', 'ask', waits(c, p)!) : badge(c.verdict, c.decision)),
      h('p', { class: 'lead' }, explain(c, p)),
      c.why ? h('p', { class: 'faint' }, c.why) : null,
      c.decision ? who(c.decision) : null,
      c.mistakes ? h('p', null, h('a', { href: link('mistakes', p.id) }, plural(c.mistakes, 'cell looks', 'cells look') + ' wrong in the old file')) : null,
      ruleKind && s && (s.cells || s.held_cells) && c.decision?.action !== 'correct' ? h('dl', { class: 'facts' },
        h('dt', null, 'Dates kept aside'), h('dd', null, s.held_cells ? [h('b', null, share(s.held_matched, s.held_cells)), ` ${s.held_matched} of ${s.held_cells} cells right`] : 'not tested'),
        h('dt', null, 'Dates it learnt from'), h('dd', null, s.cells ? [h('b', null, share(s.matched, s.cells)), ` ${s.matched} of ${s.cells} cells right`] : '–'),
        h('dt', null, 'How sure'), h('dd', null, `${Math.floor((c.confidence ?? 0) * 100)}%`)) : null,
      c.rule && ruleKind ? h('details', null, h('summary', null, c.verdict === 'unsure' && !c.decision ? 'Best guess, not used: the exact rule' : 'The exact rule, in the words of the database'),
        c.exact ? h('p', { class: 'exact' }, c.exact) : null, h('pre', { class: 'rule', tabindex: '0' }, c.rule), lookups(c)) : null,
      c.formula ? [h('h3', null, 'Formula in the workbook'), h('pre', { class: 'rule' }, '=' + c.formula.replace(/^=/, ''))] : null,
      c.checked && ruleKind ? compared(c, c.checked) : null,
      !ruleKind && c.samples.length ? [h('h3', null, 'Lately in the workbook'), table(c.samples, c, false)] : null,
      isAdmin() ? h('div', { class: 'row actions' },
        c.decision ? button('Take the decision back', act('undo')) : [
          c.verdict === 'check' || (c.verdict === 'unsure' && c.rule) ? button('Accept', accept, { class: c.verdict === 'check' ? 'main' : '' }) : null,
          c.rule ? button('Reject: people type it', act('reject')) : null],
        button('Correct', () => editor(side, p, c))) : null));
  side.hidden = false;
  (side.querySelector('h2') as HTMLElement).focus({ preventScroll: true });
}
function lookups(c: ColumnDetail) {
  if (!c.table) return null;
  const used = (c.lookups ?? []).filter((l) => c.rule!.includes(l.split(':')[0]! + '.'));
  return h('p', { class: 'small faint' }, h('code', null, 'row'), ` is the table ${c.table ?? ''}.`,
    used.map((l) => [h('br'), h('code', null, l)]));
}
function compared(c: ColumnDetail, k: Checked) {
  return [
    k.examples.length ? [h('h3', null, 'Examples'), table(k.examples, c, true)] : null,
    k.exceptions.length ? [h('h3', null, `Where it does not agree (${(k.cells - k.matched).toLocaleString('en')} of ${k.cells.toLocaleString('en')})`), table(k.exceptions.slice(0, 25), c, true),
      k.cells - k.matched > 25 ? h('p', { class: 'faint small' }, 'The newest 25 are shown.') : null]
      : k.cells ? h('p', { class: 'good-text' }, `Agrees with all ${k.cells.toLocaleString('en')} cells of the old file.`) : null];
}
function table(rows: Shown[], c: ProofColumn, both: boolean) {
  const look = { percent: c.percent, decimals: c.decimals };
  return h('div', { class: 'scroll' }, h('table', { class: 'mini' },
    h('thead', null, h('tr', null, h('th', null, 'Cell'), h('th', null, 'Row'), h('th', null, 'In the file'), both ? h('th', null, 'From the database') : null)),
    h('tbody', null, rows.map((r) => h('tr', null, h('td', null, h('code', null, r.at || '–')), h('td', { class: 'faint' }, r.row || day(r.day)),
      h('td', null, show(r.book, look) || h('span', { class: 'faint' }, 'blank')), both ? h('td', null, show(r.db, look) || h('span', { class: 'faint' }, 'blank')) : null)))));
}

/** A developer writes the rule; the engine tries it on the old file before anybody uses it. */
function editor(side: HTMLElement, p: Proof, c: ColumnDetail) {
  const kinds: [string, string][] = [['rule', 'It comes from the database'], ['rule_then_typed', 'From the database, but people change some'], ['typed', 'People type it'],
    ['constant', 'It is always the same'], ['running', 'It counts 1, 2, 3'], ['blank', 'It is always blank'], ...(c.formula ? [['formula', 'The workbook’s formula'] as [string, string]] : [])];
  if (c.written) kinds.splice(0, 2);
  const now = c.decision?.source ?? (c.rule ? 'rule' : 'typed');
  const kind = h('select', { id: 'kind', onchange: () => sync() }, kinds.map(([k, t]) => h('option', { value: k, selected: k === now }, t)));
  const rule = h('textarea', { id: 'rule', rows: 4, spellcheck: false, value: c.rule ?? '', class: 'mono' });
  const looks = h('textarea', { id: 'lookups', rows: 2, spellcheck: false, class: 'mono', placeholder: 'cust: Customers on code = row.cust_code' });
  const why = h('input', { id: 'why', type: 'text' });
  const label = h('label', { for: 'rule' });
  const hint = h('p', { class: 'hint' });
  const ruleBox = h('div', { class: 'field' }, label, rule, hint);
  const lookBox = h('div', { class: 'field' }, h('label', { for: 'lookups' }, 'More lookups, one per line (optional)'), looks,
    c.lookups?.length ? h('details', null, h('summary', null, 'Lookups already there'), h('pre', { class: 'rule' }, c.lookups.join('\n'))) : null);
  const result = h('div', { class: 'result', 'aria-live': 'polite' });
  const problem = h('p', { class: 'problem', role: 'alert', hidden: true });
  const fromDb = () => kind.value === 'rule' || kind.value === 'rule_then_typed';
  function sync() {
    ruleBox.hidden = ['typed', 'blank', 'formula'].includes(kind.value);
    lookBox.hidden = !fromDb();
    test.hidden = !fromDb();
    label.textContent = fromDb() ? 'Rule' : kind.value === 'running' ? 'Starts again when this column changes (optional)' : 'The value';
    hint.replaceChildren();
    if (fromDb()) hint.append('Write ', h('code', null, 'table.column'), ' and ', h('code', null, '+ - * /'), ' or functions such as ', h('code', null, 'round(row.qty * row.rate, 2)'), ', ', h('code', null, "coalesce(row.a, 'none')"), ', ', h('code', null, 'sum(child.qty from Lines on bill = row.bill)'), '.');
    fill(result);
    problem.hidden = true;
  }
  const args = () => ({ report: p.id, heading: c.heading, action: 'correct', kind: kind.value, rule: rule.value, lookups: looks.value, note: why.value });
  const attempt = async (method: string) => {
    problem.hidden = true;
    try {
      return await app.back.call<{ checked: Checked | null; explain: string }>(method, args());
    } catch (e) {
      problem.textContent = (e as Error).message;
      problem.hidden = false;
      return null;
    }
  };
  const test = button('Try it on the old file', async (e) => {
    const b = e.currentTarget as HTMLButtonElement;
    const r = await busy(b, () => attempt('try_rule'));
    if (r) fill(result, r.explain ? h('p', { class: 'lead' }, r.explain) : null, r.checked ? [verdictOf(r.checked), compared(c, r.checked)] : null);
  });
  const use = button('Use this', async (e) => {
    const b = e.currentTarget as HTMLButtonElement;
    await busy(b, async () => {
      if (fromDb()) {
        const r = await attempt('try_rule');
        if (!r) return;
        const k = r.checked;
        if (k && k.matched < 0.98 * k.cells) {
          const yes = await ask({ title: 'This rule is often wrong', danger: true, ok: 'Use it anyway',
            text: `It agrees with ${k.matched} of ${k.cells} cells of the old file (${share(k.matched, k.cells)}). Used daily, it would fill in wrong values at about that rate.` });
          if (!yes) return;
        }
      }
      if (await attempt('decide')) { await reload(); note(`${c.heading} is changed.`, 'good'); app.redraw(); }
    });
  }, { class: 'main' });
  fill(side,
    h('div', { class: 'side-head' }, h('div', null, h('p', { class: 'faint small' }, `Column ${c.letter || '–'} · ${p.title}`), h('h2', { tabindex: '-1' }, `Correct ${c.heading}`)),
      button(icon('close'), () => app.redraw(), { class: 'quiet', 'aria-label': 'Back' })),
    h('div', { class: 'side-body' }, h('div', { class: 'field' }, h('label', { for: 'kind' }, 'Where this column comes from'), kind), ruleBox, lookBox,
      h('div', { class: 'field' }, h('label', { for: 'why' }, 'Why (kept in the history)'), why), problem,
      h('div', { class: 'row actions' }, test, use, button('Back', () => app.redraw())), result));
  sync();
  kind.focus();
}
function verdictOf(k: Checked) {
  if (!k.cells) return h('p', { class: 'warn-box' }, 'No row of the old file could be compared.');
  const ok = k.matched >= 0.98 * k.cells;
  return h('p', { class: ok ? 'good-box' : 'warn-box' }, h('b', null, share(k.matched, k.cells)), ` right: ${k.matched} of ${k.cells} cells of the old file agree.`);
}
