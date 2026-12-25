// How values, dates and counts look to people. No DOM here, so all of it is unit tested.
import type { DateStyle, HistoryEvent, Json, Score } from './types.ts';

export function dateText(iso: string | null | undefined, style: DateStyle): string {
  const m = /^(\d{4})-(\d\d)-(\d\d)/.exec(iso ?? '');
  if (!m) return '';
  const [, y, mo, d] = m;
  return style === 'dd/mm/yyyy' ? `${d}/${mo}/${y}` : style === 'mm/dd/yyyy' ? `${mo}/${d}/${y}` : `${y}-${mo}-${d}`;
}
/** What a person typed in a date box, as yyyy-mm-dd; null when it is not a real date. */
export function dateFrom(text: string, style: DateStyle): string | null {
  const p = text.trim().split(/[\/\-. ]+/).filter(Boolean);
  if (p.length !== 3 || p.some((x) => !/^\d+$/.test(x))) return null;
  let [a, b, c] = p as [string, string, string];
  let y: string, m: string, d: string;
  if (a.length === 4) [y, m, d] = [a, b, c];
  else if (style === 'mm/dd/yyyy') [m, d, y] = [a, b, c];
  else [d, m, y] = [a, b, c];
  if (y.length === 2) y = '20' + y;
  if (y.length !== 4) return null;
  const iso = `${y}-${m.padStart(2, '0')}-${d.padStart(2, '0')}`;
  const t = new Date(iso + 'T00:00:00Z');
  return !isNaN(+t) && t.toISOString().slice(0, 10) === iso ? iso : null;
}
export function addDays(iso: string, n: number): string {
  const t = new Date(iso + 'T00:00:00Z');
  t.setUTCDate(t.getUTCDate() + n);
  return t.toISOString().slice(0, 10);
}
export function weekday(iso: string): string {
  return ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'][
    new Date(iso + 'T00:00:00Z').getUTCDay()
  ]!;
}
/** A moment, in the clock of the person looking. */
export function momentText(utc: string, style: DateStyle): string {
  const t = new Date(utc);
  if (isNaN(+t)) return '';
  const two = (n: number) => String(n).padStart(2, '0');
  const iso = `${t.getFullYear()}-${two(t.getMonth() + 1)}-${two(t.getDate())}`;
  return `${dateText(iso, style)} ${two(t.getHours())}:${two(t.getMinutes())}`;
}

export interface Look { percent?: boolean; decimals?: number | null }
export function valueText(v: Json | undefined, style: DateStyle, look: Look = {}): string {
  if (v === null || v === undefined) return '';
  if (typeof v === 'boolean') return v ? 'Yes' : 'No';
  if (typeof v === 'number') {
    if (look.percent) return trim((v * 100).toFixed(look.decimals ?? 2), look.decimals == null) + '%';
    if (look.decimals != null) return v.toFixed(Math.min(look.decimals, 10));
    return trim(v.toFixed(6), true);
  }
  if (typeof v === 'string') return v.trim();
  if ('d' in v) return dateText(v.d, style);
  const clock = v.t.slice(11, 16);
  return dateText(v.t, style) + (clock === '00:00' ? '' : ' ' + clock);
}
function trim(s: string, yes: boolean): string {
  return yes && s.includes('.') ? s.replace(/\.?0+$/, '') : s;
}
export const isNumber = (kind: string) => kind === 'Int' || kind === 'Num';

export function plural(n: number, one: string, many = one + 's'): string {
  return `${n.toLocaleString('en')} ${n === 1 ? one : many}`;
}
/** Never rounds up to 100%: one wrong cell must stay visible. */
export function share(right: number, all: number): string {
  if (!all) return '–';
  if (right === all) return '100%';
  const p = Math.floor((right / all) * 1000) / 10;
  return (p >= 95 ? p.toFixed(1) : String(Math.floor(p))) + '%';
}
export function heldText(s: Score | null): string {
  if (!s || (!s.cells && !s.held_cells)) return '';
  if (!s.held_cells) return 'Not tested on dates kept aside';
  return `${s.held_matched.toLocaleString('en')} of ${s.held_cells.toLocaleString('en')} right`;
}
export function sizeText(bytes: number): string {
  return bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1e3))} KB` : `${(bytes / 1e6).toFixed(1)} MB`;
}

export const kindOfMistake: Record<string, string> = {
  DigitsSwapped: 'Two digits swapped', DecimalPoint: 'Decimal point', Typo: 'Typing slip', WrongRow: 'Belongs to another row',
  WrongDay: 'Wrong date', WrongCode: 'Wrong code', MissingRow: 'Row is missing', ExtraRow: 'Row should not be there',
  DoubleRow: 'Row entered twice', Stale: 'Changed since', BrokenFormula: 'Broken formula', Other: 'Does not agree',
};

/** One line of history as a sentence without the name and the time. */
export function eventText(e: HistoryEvent, style: DateStyle): string {
  const d = e.detail ?? {};
  const v = (x: Json) => valueText(x, style) || 'blank';
  const where = d.heading ? `${d.heading}${d.row ? ` (${d.row})` : ''}` : (d.row ?? '');
  switch (e.kind) {
    case 'save': case 'lateEntry': case 'adminEntry': {
      const how = e.kind === 'lateEntry' ? ', as a late entry' : e.kind === 'adminEntry' ? ', after the date had closed' : '';
      const was = d.before == null ? '' : `, in place of ${v(d.before)} from the database`;
      return `${where}: ${v(d.after)}${was}${how}`;
    }
    case 'correction': return `${where}: corrected from ${v(d.before)} to ${v(d.after)}`;
    case 'rowAdded': return 'Added a row by hand';
    case 'rowRemoved': return `Removed a row added by hand${where ? `: ${where}` : ''}`;
    case 'rowLeftOut': return `Left out a row${where ? `: ${where}` : ''}`;
    case 'rowPutBack': return `Put a row back${where ? `: ${where}` : ''}`;
    case 'generate':
      return `Generated the workbook, ${plural(d.rows ?? 0, 'row')}` + (d.missing ? `, with ${plural(d.missing, 'value')} still blank` : '')
        + (d.questions ?? []).map((q: any) => `. ${q.state === 'later' ? 'Still open' : q.state === 'book' ? 'Rows people add by hand, none added' : 'Made with a yes although this is open'}: ${q.question}${q.rows?.length ? ` Rows: ${q.rows.join(' | ')}` : ''}`).join('');
    case 'question': {
      const did: Record<string, string> = { database: 'the database is right', book: 'the workbook is right, a person types these', later: 'ask later' };
      return `${d.question} ${d.after ? `Answer: ${did[d.after]}` : 'The answer was taken back'}${d.before && d.after ? `, in place of: ${did[d.before]}` : ''}`;
    }
    case 'generateStopped': {
      const at = (d.at ?? []).map((a: any) => [a.sheet, a.cell].filter(Boolean).join(' ')).filter(Boolean);
      return `Stopped a workbook that was not right when read back, ${plural(d.faults ?? 0, 'fault')}` + (at.length ? `, first at ${at[0]}` : '');
    }
    case 'refresh': return `Took the figures from the database again, ${plural(d.rows_changed ?? 0, 'row')} changed`;
    case 'decision': {
      const what = d.heading ? `Column ${d.heading}` : 'Which rows belong in the report';
      const did: Record<string, string> = { accept: 'rule accepted', reject: 'rule rejected', correct: 'corrected', undo: 'decision taken back' };
      return `${what}: ${did[d.action] ?? d.action}`;
    }
    case 'definitions': return `Proven definitions loaded for ${(d.reports ?? []).join(', ')}${d.decisions_dropped ? `; ${plural(d.decisions_dropped, 'decision')} about the rules before ${d.decisions_dropped === 1 ? 'is' : 'are'} no longer used` : ''}${d.answers_dropped ? `; ${plural(d.answers_dropped, 'answer')} to earlier questions no longer needed` : ''}`;
    case 'setup': return `Rules searched, ${plural(d.reports ?? 0, 'report')} found`;
    case 'settings': return 'Settings changed';
    case 'person': return `${d.who ?? ''}: ${d.did ?? ''}`;
    case 'quiet': return d.after ? `Hours to leave the server alone set to ${d.after.from} to ${d.after.to}` : 'Hours to leave the server alone taken away';
    case 'database': return `Database set to ${d.to ?? ''}`;
    case 'books': return `Excel files: ${d.did ?? 'changed'}`;
    default: return e.kind;
  }
}
