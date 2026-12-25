// Set up: the database, the Excel files, and the search for the rules, in plain words.
import type { Http } from './api.ts';
import { app, day, isAdmin, link, moment, reload } from './app.ts';
import { ask, busy, button, fill, h, icon, note } from './dom.ts';
import { plural, sizeText } from './format.ts';
import type { BookFile, Progress, ReportLine } from './types.ts';

let watching = false;
/** Lists of the search that are done are counted; how far the one at work is, is guessed from the time the others took. */
let pace = { part: -1, first: 0, at: 0 };
function guess(p: Progress) {
  const now = Date.now(), part = p.part ?? 0, next = p.next ?? part;
  if (part !== pace.part) pace = { part, first: part > pace.part && pace.part >= 0 ? pace.first : now, at: now };
  const usual = part > 0 && pace.at > pace.first ? (pace.at - pace.first) / part * (next - part) : 25000;
  return part + (next - part) * 0.95 * (1 - Math.exp(-(now - pace.at) / Math.max(usual, 500)));
}
function bar(p: Progress, label: string) {
  const x = guess(p);
  return h('div', { class: 'part' }, h('progress', { max: 1, value: x, 'aria-label': label }), h('span', null, `about ${Math.floor(x * 100)}%`));
}
export async function setupScreen(root: HTMLElement) {
  const p = await app.back.progress();
  if (p.running || p.error) return running(root, p);
  if (app.back.mode === 'try') return tryStart(root);
  await appStart(root, app.back.http!);
}

// ------------------------------------------------------------ while it works
function running(root: HTMLElement, p: Progress) {
  const list = h('ol', { class: 'steps' });
  const head = h('h1', null, '');
  const foot = h('div', { class: 'row' });
  const clock = h('p', { class: 'faint clock' });
  const draw = (p: Progress) => {
    head.textContent = p.error ? 'The work stopped' : 'Working on the rules';
    fill(list, p.steps.map((s) => h('li', { class: s.state }, h('span', { class: 'mark' }, s.state === 'done' ? icon('check', 15) : s.state === 'fail' ? icon('alert', 15) : ''),
      h('div', null, h('b', null, s.label), s.detail ? h('div', { class: 'faint' }, s.detail) : null,
        s.state === 'run' && p.part != null ? bar(p, s.label) : null))));
    clock.textContent = p.seconds != null ? `${p.running ? 'At work for' : 'Took'} ${Math.floor(p.seconds / 60)}:${String(p.seconds % 60).padStart(2, '0')}` : '';
    fill(foot, p.error ? [h('p', { class: 'problem', role: 'alert' }, p.error), button('Back', async () => { await app.back.clear().catch(() => {}); location.hash = link('setup'); app.redraw(); })] : null);
  };
  fill(root, h('header', { class: 'page-head' }, head, h('p', { class: 'faint' }, 'This can take some minutes on a big database. You can leave this screen; the work goes on.')), h('section', { class: 'card' }, list, clock, foot));
  draw(p);
  if (p.running && !watching) void watch(draw);
}
async function watch(draw: (p: Progress) => void) {
  watching = true;
  try {
    for (;;) {
      await new Promise((r) => setTimeout(r, 400));
      const p = await app.back.progress();
      const here = /^(#\/?)?$|^#\/setup/.test(location.hash);
      if (here) draw(p);
      if (!p.running) {
        if (!p.error) {
          await reload();
          note(`Done. ${plural(app.status!.reports.length, 'report')} found.`, 'good');
          if (here) location.hash = link('proof'); else app.redraw();
        }
        return;
      }
    }
  } finally {
    watching = false;
  }
}
/** What only the company can answer, before anybody trusts the report. */
function openQuestions(r: ReportLine) {
  const all = [r.rows_wait, ...r.questions.filter((q) => q.state === 'open' || q.state === 'later').map((q) => q.say)].filter((x): x is string => !!x);
  if (!all.length) return null;
  return h('div', { class: 'warn-box open-questions' }, h('b', null, plural(all.length, 'open question')), h('ul', { class: 'plain-list' }, all.map((t) => h('li', null, t))),
    h('a', { href: link('proof', r.id) }, isAdmin() ? 'Answer' : 'See the proof'));
}
function results(reports: ReportLine[]) {
  if (!reports.length) return null;
  return h('section', { class: 'card' }, h('div', { class: 'card-head' }, h('h2', null, 'Reports found')),
    h('ul', { class: 'found' }, reports.map((r) => {
      const c = r.columns;
      const db = (c.db ?? 0) + (c.db_typed ?? 0);
      return h('li', null, h('a', { href: link('proof', r.id) }, r.title), h('div', { class: 'faint' },
        [`${plural(r.rows, 'row')}${r.from ? `, ${day(r.from)} to ${day(r.to)}` : ''}`, db ? `${plural(db, 'column')} from the database` : '',
          c.waiting ? `${c.waiting} to check` : '', c.typed ? `${c.typed} typed` : '', r.mistakes ? plural(r.mistakes, 'likely mistake') : ''].filter(Boolean).join(' · ')), openQuestions(r));
    })));
}

// ------------------------------------------------------------ the page in the browser
const isBook = (n: string) => /\.(xlsx|xlsm|xls|xlsb)$/i.test(n);
const isData = (n: string) => /\.(csv|tsv|txt|xlsx|xlsm|xls|sqlite|sqlite3|db|db3)$/i.test(n);
let mine: { data: File[]; books: File[] } = { data: [], books: [] };
function tryStart(root: HTMLElement) {
  const back = app.back;
  const start = async (b: HTMLButtonElement | null, f: () => Promise<void>) => {
    await busy(b, async () => { await f(); });
    app.redraw();
  };
  const cards = back.companies!.map((c) => h('li', { class: 'card company' }, h('h3', null, c.name), h('p', null, c.trade),
    h('ul', { class: 'plain-list faint' }, c.reports.map(([n, t]) => h('li', null, h('b', null, n), ': ', t))),
    button(app.status?.company.name === c.name && app.status.reports.length ? 'Run it again' : 'Run the engine on it', (e) => start(e.currentTarget as HTMLButtonElement, () => back.openCompany!(c.id)), { class: 'main' })));
  const go = button('Find the rules', (e) => start(e.currentTarget as HTMLButtonElement, () => back.openFiles!(mine.data, mine.books)), { class: 'main' });
  const sync = () => { go.disabled = !mine.data.length || !mine.books.length; };
  sync();
  fill(root, h('header', { class: 'page-head' }, h('h1', null, 'Set up'),
    h('p', { class: 'lead' }, 'Give the engine a copy of a company’s data and the Excel files its staff fill in by hand. It finds the rule behind every column, shows its proof, and fills the files from then on.')),
    results(app.status?.reports ?? []),
    h('div', { class: 'card note-card' }, h('h3', null, 'How a real company is set up'),
      h('p', null, 'This page shows the automatic search, which finds the simpler rules by itself. For a real company an AI proposes one database query per report, and the engine proves or refuses it on months the AI has not seen.'),
      h('p', null, 'The daily work after that needs no AI, and everything stays on the company’s own PC.')),
    h('h2', null, 'Made-up companies'),
    h('p', { class: 'faint' }, 'These companies, their people and their figures are invented for practice. How well the engine does on them says little about how it will do on yours. The search takes about a minute or two in the browser; keep this page open meanwhile.'),
    h('ul', { class: 'companies' }, cards),
    h('h2', null, 'Your own files'),
    h('p', { class: 'faint' }, 'They are read inside this page and stay on your computer. The page is not allowed to connect to anything, and forgets everything when you close it.'),
    h('div', { class: 'two' },
      h('section', { class: 'card' }, h('h3', null, '1. The data'), h('p', { class: 'faint' }, 'Tables exported as CSV or Excel, one file or sheet per table, or one SQLite file.'),
        drop('data', '.csv,.tsv,.txt,.xlsx,.xlsm,.xls,.sqlite,.sqlite3,.db,.db3', isData, mine.data, sync)),
      h('section', { class: 'card' }, h('h3', null, '2. The Excel files staff fill in'), h('p', { class: 'faint' }, 'The old registers and trackers, some months of them if you can.'),
        drop('books', '.xlsx,.xlsm,.xls,.xlsb', isBook, mine.books, sync))),
    h('div', { class: 'row' }, go));
}
function drop(id: string, accept: string, ok: (n: string) => boolean, files: File[], changed: () => void) {
  const list = h('ul', { class: 'files' });
  const draw = () => {
    fill(list, files.map((f, i) => h('li', null, icon('file', 16), h('span', { class: 'grow' }, f.name), h('span', { class: 'faint small' }, sizeText(f.size)),
      button(icon('close', 14), () => { files.splice(i, 1); draw(); }, { class: 'quiet', 'aria-label': `Take away ${f.name}` }))));
    changed();
  };
  const take = (all: Iterable<File>) => {
    const bad: string[] = [];
    for (const f of all) {
      if (!ok(f.name)) bad.push(f.name);
      else if (!files.some((x) => x.name === f.name && x.size === f.size)) files.push(f);
    }
    if (bad.length) note(`${bad.join(', ')}: this kind of file cannot be read here.`, 'bad');
    draw();
  };
  draw();
  return h('div', null, dropZone(id, accept, take), list);
}
function dropZone(id: string, accept: string, take: (f: Iterable<File>) => void) {
  const input = h('input', { type: 'file', id: 'file-' + id, multiple: true, accept, class: 'sr', onchange: () => { take([...input.files!]); input.value = ''; } });
  const zone = h('label', { class: 'drop', for: 'file-' + id,
    ondragover: (e: DragEvent) => { e.preventDefault(); zone.classList.add('over'); }, ondragleave: () => zone.classList.remove('over'),
    ondrop: (e: DragEvent) => { e.preventDefault(); zone.classList.remove('over'); take([...(e.dataTransfer?.files ?? [])]); } },
  h('b', null, 'Choose files'), ' or drop them here');
  return h('div', { class: 'drop-wrap' }, input, zone);
}

// ------------------------------------------------------------ the local app
interface Source { kind: string; place: string; from: string; server: string; port: string; database: string; user: string; has_password: boolean; trust: boolean; windows: boolean; about: string | null; warning: string | null; notice: string | null; ready: boolean }
interface News { new: number; altered: number; gone: number; masters: number; days: string[] }
interface Copied { at: string; tables: string[]; rows: number; read: number; whole: string; seconds: number; news: [string, News] | null }
/** Tally says itself what changed, so the whole books are kept and only that is read. */
function ofTally(c: Copied) {
  const [at, n] = c.news ?? [];
  const days = n?.days ?? [];
  return [h('p', { class: 'faint' }, `Tally was read last ${moment(c.at)}, everything on ${moment(c.whole)}. Since then only what changed is read.`),
    n ? h('p', { class: 'faint' }, `Last changes, seen ${moment(at!)}: ${plural(n.new, 'new voucher')}, ${n.altered} altered, ${n.gone} deleted${n.masters ? `, and ${plural(n.masters, 'ledger, item or other master', 'ledgers, items or other masters')}` : ''}.`
      + (days.length ? ` Their dates: ${days.slice(-12).map(day).join(', ')}${days.length > 12 ? ` and ${days.length - 12} earlier` : ''}.` : '')) : null];
}
const copied = (c: Copied) =>
  `Last copy: ${moment(c.at)}, ${plural(c.tables.length, 'table')}, ${plural(c.rows, 'row')}. The server gave ${plural(c.read, 'row')} of them in ${Math.max(1, Math.round(c.seconds))} s. Everything was read on ${moment(c.whole)}, and is again after a week.`;
interface SetupInfo { source: Source; books: BookFile[]; quiet: { from: string; to: string } | null; copy: Copied | null }
const kinds: [string, string][] = [['mssql', 'SQL Server'], ['mysql', 'MySQL or MariaDB'], ['postgres', 'PostgreSQL'], ['tally', 'Tally, while it is open'], ['sqlite', 'SQLite file'], ['folder', 'Folder of CSV, Excel or Tally XML exports']];
async function appStart(root: HTMLElement, http: Http) {
  if (!app.status!.user.admin) return fill(root, h('div', { class: 'empty' }, h('h2', null, 'Set up'), h('p', null, 'Only an administrator can change the set-up.')));
  const info = await http.post<SetupInfo>('setup/info');
  const s = info.source;
  const kind = h('select', { id: 'db-kind', onchange: () => sync() }, kinds.map(([k, t]) => h('option', { value: k, selected: k === s.kind }, t)));
  const input = (id: string, label: string, value: string, attrs = {}) => {
    const box = h('input', { id: 'db-' + id, type: 'text', value, autocomplete: 'off', spellcheck: false, ...attrs });
    return { box, field: h('div', { class: 'field' }, h('label', { for: 'db-' + id }, label), box) };
  };
  const server = input('server', 'Server', s.server, { placeholder: '192.168.1.10' });
  const port = input('port', 'Port (optional)', s.port, { inputmode: 'numeric' });
  const database = input('database', 'Database', s.database);
  const user = input('user', 'User name', s.user);
  const password = input('password', 'Password', '', { type: 'password', autocomplete: 'new-password', placeholder: s.has_password ? 'saved; type only to change' : '' });
  const place = input('place', 'File or folder on this computer', s.place, { placeholder: 'C:\\Data\\shop.sqlite' });
  const since = input('from', 'Read from this day on (optional)', s.from ? day(s.from) : '', { placeholder: 'from the beginning of the books' });
  const tally = h('p', { class: 'faint' }, 'Tally must be open with the company loaded. In Tally: F1 (Help) > Settings > Connectivity > Client/Server configuration, “TallyPrime acts as” Both, port 9000. Leave the server empty when Tally runs on this computer. The app only asks for exports; it cannot change anything in Tally.');
  const tick = (id: string, label: string, hint: string, on: boolean) => {
    const box = h('input', { id: 'db-' + id, type: 'checkbox', checked: on, onchange: () => sync() });
    return { box, field: h('label', { class: 'tick', for: 'db-' + id }, box, h('span', null, label, h('span', { class: 'faint small' }, hint))) };
  };
  const windows = tick('windows', 'Sign in as the Windows user', 'No name or password here: the database knows the person who runs this app.', s.windows);
  const trust = tick('trust', 'Accept the server’s own certificate', 'Tick only when connecting fails because of the certificate, and the server is in your own network.', s.trust);
  const net = h('div', { class: 'fields' }, tally, server.field, port.field, database.field, since.field, windows.field, user.field, password.field, trust.field);
  const hour = (id: string, label: string, t?: string) => input(id, label, (t ?? '').slice(0, 5), { placeholder: 'hh:mm', size: 6, class: 'short' });
  const from = hour('quiet-from', 'From', info.quiet?.from), until = hour('quiet-to', 'Until', info.quiet?.to);
  const quiet = h('details', { class: 'quiet-hours', open: !!info.quiet }, h('summary', null, 'Hours to leave the server alone, and the last copy'),
    h('p', { class: 'faint' }, 'In these hours no table is copied from the server and no search starts. Leave both empty for none.'),
    h('div', { class: 'row hours' }, from.field, until.field, button('Save hours', (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
      info.quiet = (await http.post<SetupInfo>('setup/quiet', { from: from.box.value, to: until.box.value })).quiet;
      note(info.quiet ? 'The hours are saved.' : 'No hours are set now.', 'good');
    }))),
    info.copy ? (s.kind === 'tally' ? ofTally(info.copy) : h('p', { class: 'faint' }, copied(info.copy))) : null,
    info.copy ? button('Read everything again', (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
      await http.post<SetupInfo>('setup/copy', {});
      note('Everything was read again.', 'good');
      app.redraw();
    }), { class: 'small' }) : null);
  const isTally = () => kind.value === 'tally';
  const isNet = () => ['mssql', 'mysql', 'postgres', 'tally'].includes(kind.value);
  const label = (f: HTMLElement, t: string) => { f.querySelector('label')!.textContent = t; };
  const sync = () => {
    net.hidden = !isNet();
    quiet.hidden = !isNet();
    place.field.hidden = isNet();
    windows.field.hidden = kind.value !== 'mssql';
    tally.hidden = since.field.hidden = !isTally();
    trust.field.hidden = isTally();
    label(server.field, isTally() ? 'Computer with Tally (optional)' : 'Server');
    label(database.field, isTally() ? 'Company, as its name stands in Tally' : 'Database');
    user.field.hidden = password.field.hidden = isTally() || kind.value === 'mssql' && windows.box.checked;
  };
  sync();
  const said = h('div', { 'aria-live': 'polite' }, s.about ? connected(s) : null);
  const connect = button('Connect', (e) => busy(e.currentTarget as HTMLButtonElement, async () => {
    fill(said, h('p', { class: 'faint' }, 'Trying…'));
    try {
      const n = await http.post<Source>('setup/database', { kind: kind.value, server: server.box.value, port: port.box.value, database: database.box.value, user: user.box.value, password: password.box.value, trust: trust.box.checked, windows: kind.value === 'mssql' && windows.box.checked, place: place.box.value, from: isTally() ? since.box.value : '' });
      password.box.value = '';
      info.source = n;
      if (isTally()) database.box.value = n.database;
      fill(said, connected(n));
    } catch (e) {
      fill(said, h('p', { class: 'problem', role: 'alert' }, (e as Error).message));
    }
    ready();
  }), { class: s.about ? '' : 'main' });
  const books = h('ul', { class: 'files' });
  const drawBooks = () => {
    fill(books, info.books.map((b) => h('li', null, icon('file', 16), h('span', { class: 'grow' }, b.name, b.note ? h('div', { class: 'warn-text small' }, b.note) : null), h('span', { class: 'faint small' }, sizeText(b.size)),
      button(icon('close', 14), async () => {
        if (await ask({ title: `Take ${b.name} away?`, text: 'Only the copy in this app goes. The search must be run again.', ok: 'Take away' }))
          await busy(null, async () => { info.books = await http.post('setup/remove', { name: b.name }); drawBooks(); });
      }, { class: 'quiet', 'aria-label': `Take away ${b.name}` }))));
    ready();
  };
  const take = (files: Iterable<File>) => busy(null, async () => {
    for (const f of files) {
      if (!isBook(f.name)) { note(`${f.name} is not an Excel file.`, 'bad'); continue; }
      info.books = await http.upload(f);
      drawBooks();
    }
  });
  const definitions = h('input', { type: 'file', id: 'file-definitions', accept: '.json', class: 'sr', onchange: () => {
    const f = definitions.files![0];
    definitions.value = '';
    if (f) void busy(null, async () => { await http.definitions(f); app.redraw(); });
  } });
  const start = button('Find the rules', (e) => busy(e.currentTarget as HTMLButtonElement, async () => { await http.post('setup/start'); app.redraw(); }));
  const load = button('Load definitions', () => definitions.click(), { class: 'main' });
  const ready = () => { connect.classList.toggle('main', !info.source.ready); load.disabled = start.disabled = !info.source.ready || !info.books.length; };
  drawBooks();
  fill(root, h('header', { class: 'page-head' }, h('h1', null, 'Set up'), h('p', { class: 'faint' }, 'Everything stays on this computer. The database is only read, never changed.')),
    results(app.status!.reports),
    h('div', { class: 'two' },
      h('section', { class: 'card' }, h('h2', null, '1. The database'), h('div', { class: 'field' }, h('label', { for: 'db-kind' }, 'Kind'), kind), net, place.field, h('div', { class: 'row' }, connect), said, quiet),
      h('section', { class: 'card' }, h('h2', null, '2. The Excel files'), h('p', { class: 'faint' }, 'The files staff fill in by hand, with some months of old entries. The app keeps a copy; your own files are never touched.'), h('div', { class: 'drop-wrap' }, dropZone('books', '.xlsx,.xlsm,.xls,.xlsb', take)), books)),
    h('section', { class: 'card' }, h('h2', null, '3. The rules'),
      h('div', { class: 'two bare' },
        h('div', null, h('h3', null, 'Load proven definitions'), h('p', { class: 'faint' }, 'The usual way. Whoever sets the company up writes one SELECT per report, by hand or with an AI, and ', h('code', null, 'engine prove --out'), ' checks it against the old files. Load the file it makes. The app tests it again on this database.'),
          h('div', { class: 'row' }, definitions, load)),
        h('div', null, h('h3', null, 'Or let the engine search'), h('p', { class: 'faint' }, 'Works without anybody’s help and finds the simpler rules. It leaves loaded definitions as they are.'), h('div', { class: 'row' }, start)))));
}
function connected(s: Source) {
  return [h('p', { class: 'good-box' }, s.about), s.notice ? h('p', { class: 'warn-box' }, s.notice) : null, s.warning ? h('p', { class: 'warn-box' }, s.warning) : null];
}
