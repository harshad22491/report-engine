// The shapes the desk answers with (crates/app/src/desk).
export type Json = null | boolean | number | string | { d: string } | { t: string };
export type Kind = 'Bool' | 'Int' | 'Num' | 'Text' | 'Date' | 'DateTime';
export type DateStyle = 'dd/mm/yyyy' | 'mm/dd/yyyy' | 'yyyy-mm-dd';
export type Verdict = 'proved' | 'check' | 'unsure' | 'typed' | 'formula' | 'constant' | 'running' | 'blank';
export type Use = 'db' | 'db_typed' | 'typed' | 'waiting' | 'formula' | 'constant' | 'running' | 'blank';

export interface Company { name: string; dates: DateStyle; late_days: number; days_off: number[] }
export interface ReportLine {
  id: string; title: string; workbook: string; from: string | null; to: string | null;
  rows: number; columns: Partial<Record<Use, number>>; mistakes: number; rows_ready: boolean;
  /** Why nothing comes from the database, when the rows wait for a yes. */
  rows_wait: string | null; questions: Question[];
}
/** Where the old workbook and the database do not agree for a few codes. */
export interface Question {
  id: string; heading: string | null; by: string; from: string | null; say: string; text: string;
  state: 'open' | 'later' | 'database' | 'book' | 'moot';
  answer: { says: 'database' | 'book' | 'later'; by: string; at: string; note: string } | null;
}
export interface Status {
  company: Company; user: { name: string; admin: boolean }; today: string; reports: ReportLine[];
}
export interface Score {
  cells: number; matched: number; held_cells: number; held_matched: number;
  rows: number; rows_found: number; rows_extra: number;
}
export interface Shown { at: string; day: string | null; row: string; book: Json; db: Json }
export interface Checked { cells: number; matched: number; examples: Shown[]; exceptions: Shown[] }
export interface Decision {
  action: 'accept' | 'reject' | 'correct'; by: string; at: string; note: string; source: string;
  cells: number | null; matched: number | null;
}
export interface ProofColumn {
  heading: string; letter: string; derived: boolean; kind: Kind; percent: boolean; decimals: number | null;
  filled: number; verdict: Verdict; explain: string; confidence: number | null; score: Score | null;
  used: Use; decision: Decision | null;
}
export interface ColumnDetail extends ProofColumn {
  rule: string | null; lookups: string[] | null; table: string | null; why: string | null; formula: string | null;
  written: boolean; exact: string | null; checked: Checked | null; samples: Shown[]; usual: string[]; mistakes: number;
}
export interface Proof {
  id: string; title: string; workbook: string; layout: string; from: string | null; to: string | null; rows: number;
  rowset: {
    verdict: Verdict; explain: string | null; score: Score; used: boolean; by_people: boolean; sql: string | null; exact: string | null; doubt: string | null; filter: string | null;
    only_in_book: Shown[]; only_in_db: string[]; decision: Decision | null;
  };
  columns: ProofColumn[]; trouble: string | null; rows_wait: string | null; questions: Question[];
}
export interface Mistake {
  report: string; title: string; workbook: string; at: string; heading: string; in_book: Json; expected: Json;
  kind: string; explain: string; confidence: number;
}
export interface DayColumn {
  heading: string; use: Use; derived: boolean; kind: Kind; percent: boolean; decimals: number | null;
  wanted: boolean; usual: string[]; date: boolean;
}
export interface DayCell { v: Json; open?: boolean; by?: string; at?: string; db?: Json }
export interface DayRow {
  key: string; by_hand: boolean; gone: boolean; aside: boolean; left_out: { by: string; at: string } | null; cells: DayCell[];
}
export interface Day {
  report: string; title: string; day: string; door: 'open' | 'late' | 'closed' | 'book' | 'future'; until: string;
  may_type: boolean; may_correct: boolean; needs_reason: boolean; columns: DayColumn[]; rows: DayRow[];
  missing: number; rows_from_db: boolean; generated: { by: string; at: string; times: number } | null;
  workbook: string; rows_rule: boolean; copy?: { at: string; whole: boolean; files?: boolean; trouble?: string | null } | null; touched?: string | null; looked_up_by: string[] | null; saved?: number;
  asked: { say: string; heading: string | null; state: 'open' | 'later' | 'book'; rows: string[] }[];
}
export interface HistoryEvent {
  id: number; at: string; by: string; kind: string; report?: string; day?: string; detail: Record<string, any>;
}
export interface Step { label: string; state: 'wait' | 'run' | 'done' | 'fail'; detail?: string }
export interface Progress { running: boolean; steps: Step[]; error?: string | null; finished?: boolean; part?: number | null; next?: number | null; seconds?: number }
export interface BookFile { name: string; size: number; note?: string | null }
