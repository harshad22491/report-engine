// One way to ask, two places that answer: the local app over HTTP, or the engine inside this page.
import type { BookFile, Progress } from './types.ts';

export class Refused extends Error {
  status: number;
  cells: { row: string; heading: string; say: string }[];
  missing: number;
  /** Where a finished workbook was wrong, so that nobody got it. */
  faults: string[];
  /** What a person must look at before the workbook is made. */
  questions: { say: string; do: string; rows: string[] }[];
  constructor(status: number, body: any) {
    super(body?.error || 'Something went wrong.');
    this.status = status;
    this.cells = Array.isArray(body?.cells) ? body.cells : [];
    this.missing = body?.missing ?? 0;
    this.questions = Array.isArray(body?.questions) ? body.questions : [];
    this.faults = Array.isArray(body?.faults) ? body.faults : [];
  }
}
export interface FileAnswer { name: string; blob: Blob; notes: string[] }
export interface Company { id: string; name: string; trade: string; reports: [string, string][] }
export interface Backend {
  mode: 'app' | 'try';
  call<T = any>(method: string, args?: object): Promise<T>;
  file(method: string, args?: object): Promise<FileAnswer>;
  progress(): Promise<Progress>;
  /** Forget a search that failed. */
  clear(): Promise<void>;
  /** Only in the page: made-up companies, and the visitor's own files. */
  companies?: Company[];
  openCompany?(id: string): Promise<void>;
  openFiles?(data: File[], books: File[]): Promise<void>;
  setToday?(iso: string): void;
  /** Only in the app. */
  http?: Http;
}
const json = { 'content-type': 'application/json' };
export class Http implements Backend {
  mode = 'app' as const;
  http = this;
  onSignedOut: () => void = () => {};
  async ask(path: string, init: RequestInit = {}): Promise<Response> {
    let r: Response;
    try {
      r = await fetch('/api/' + path, {
        method: 'POST', credentials: 'same-origin', ...init,
        headers: { 'x-requested-by': 'report-engine', ...(init.headers as object) },
      });
    } catch {
      throw new Refused(0, { error: 'The app does not answer. Is it still running on this computer? What you typed is still on the screen.' });
    }
    if (r.ok) return r;
    const body = await r.json().catch(() => ({ error: `The app answered ${r.status}.` }));
    if (r.status === 401 && path !== 'login') this.onSignedOut();
    throw new Refused(r.status, body);
  }
  async post<T = any>(path: string, args: object = {}): Promise<T> {
    const r = await this.ask(path, { body: JSON.stringify(args), headers: json });
    return r.json() as Promise<T>;
  }
  call<T>(method: string, args: object = {}) {
    return this.post<T>('desk/' + method, args);
  }
  async file(method: string, args: object = {}): Promise<FileAnswer> {
    const r = await this.ask('desk/' + method, { body: JSON.stringify(args), headers: json });
    const name = /filename\*=UTF-8''([^;]+)/.exec(r.headers.get('content-disposition') ?? '')?.[1];
    const notes = r.headers.get('x-notes');
    return {
      name: name ? decodeURIComponent(name) : 'file',
      blob: await r.blob(),
      notes: notes ? (JSON.parse(decodeURIComponent(notes)) as string[]) : [],
    };
  }
  progress() {
    return this.post<Progress>('setup/progress');
  }
  async clear() {
    await this.post('setup/clear');
  }
  async definitions(f: File) {
    await this.ask('setup/definitions', { body: f, headers: { 'content-type': 'application/octet-stream' } });
  }
  async upload(f: File): Promise<BookFile[]> {
    const r = await this.ask('setup/upload?name=' + encodeURIComponent(f.name), {
      body: f, headers: { 'content-type': 'application/octet-stream' },
    });
    return r.json();
  }
}
