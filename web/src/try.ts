// The try-it page: the same screens, with the engine inside the page instead of behind an address.
import { Refused, type Backend, type Company, type FileAnswer } from './api.ts';
import { h } from './dom.ts';
import { run } from './main.ts';
import type { Progress } from './types.ts';

interface Sample extends Company { today: string; data: Packed[]; books: Packed[] }
interface Packed { name: string; len: number; bytes: Uint8Array }
const text = (id: string) => document.getElementById(id)!.textContent!;
async function unpack(id: string): Promise<ArrayBuffer> {
  const s = atob(text(id));
  const b = Uint8Array.from(s, (c) => c.charCodeAt(0));
  document.getElementById(id)!.remove();
  return new Response(new Blob([b]).stream().pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
}
/** A length, JSON, then the bytes of the files in the order the JSON names them. */
function companies(b: ArrayBuffer): Sample[] {
  const n = new DataView(b).getUint32(0, true);
  const all = JSON.parse(new TextDecoder().decode(new Uint8Array(b, 4, n))) as Sample[];
  let at = 4 + n;
  for (const c of all) for (const f of [...c.data, ...c.books]) { f.bytes = new Uint8Array(b, at, f.len); at += f.len; }
  return all;
}
const two = (n: number) => String(n).padStart(2, '0');
const localDay = (d = new Date()) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;

class Inside implements Backend {
  mode = 'try' as const;
  companies: Sample[];
  private wasm: ArrayBuffer;
  private worker: Worker | null = null;
  private url: string;
  private waiting = new Map<number, (m: any) => void>();
  private next = 0;
  private today = localDay();
  private since = 0;
  private state: Progress = { running: false, steps: [] };
  constructor(wasm: ArrayBuffer, companies: Sample[], code: string) {
    this.wasm = wasm;
    this.companies = companies;
    this.url = URL.createObjectURL(new Blob([code], { type: 'text/javascript' }));
  }
  private async engine(): Promise<Worker> {
    if (this.worker) return this.worker;
    const w = new Worker(this.url);
    this.worker = w;
    w.onmessage = (e) => {
      const m = e.data;
      if (m.id === undefined) return this.tell(m.step, m.text);
      if (m.dead) { console.error(m.answer.fault); w.terminate(); this.worker = null; }
      this.waiting.get(m.id)?.(m);
      this.waiting.delete(m.id);
    };
    await this.post(w, { wasm: this.wasm });
    return w;
  }
  private post(w: Worker, m: object, move: Transferable[] = []): Promise<any> {
    const id = this.next++;
    return new Promise((done) => { this.waiting.set(id, done); w.postMessage({ id, ...m }, move); });
  }
  private async ask(head: object, files: Uint8Array[] = []) {
    const w = await this.engine();
    const m = await this.post(w, { head: { now: new Date().toISOString(), today: this.today, ...head }, files }, files.map((f) => f.buffer as ArrayBuffer));
    if (m.answer.status !== 200) throw new Refused(m.answer.status, m.answer.body);
    return m;
  }
  async call<T>(method: string, args: object = {}): Promise<T> {
    return (await this.ask({ op: 'call', method, args })).answer.body;
  }
  async file(method: string, args: object = {}): Promise<FileAnswer> {
    const m = await this.ask({ op: 'call', method, args });
    return { name: m.answer.file, blob: new Blob([m.bytes]), notes: m.answer.notes ?? [] };
  }
  async progress() {
    if (this.state.running) this.state.seconds = Math.round((Date.now() - this.since) / 1000);
    return this.state;
  }
  async clear() { this.state = { running: false, steps: [] }; }
  setToday(iso: string) { this.today = iso; }
  private tell(step: number, detail: string) {
    const s = this.state.steps;
    const now = s.findIndex((x) => x.state === 'run');
    if (step === 10) { [this.state.part, this.state.next] = detail.split(' ').map(Number); return; }
    if (step === 9) { if (s[now]) s[now]!.detail = detail; return; }
    this.state.part = null;
    if (step > 0 && s[step - 1]) { s[step - 1]!.state = 'done'; s[step - 1]!.detail = detail; }
    if (s[step]) s[step]!.state = 'run';
  }
  private begin(company: string, today: string | null, data: [string, Uint8Array][], books: [string, Uint8Array][]) {
    this.today = today ?? localDay();
    this.since = Date.now();
    this.state = { running: true, steps: ['Reading the data', 'Reading the Excel files', 'Finding the rule behind every column', 'Testing the rules and looking for mistakes'].map((label, i) => ({ label, state: i ? 'wait' : 'run' })) };
    const list = (l: [string, Uint8Array][]) => l.map(([name, b]) => ({ name, len: b.length }));
    // Not awaited: the screen watches the progress.
    this.ask({ op: 'open', company, data: list(data), books: list(books) }, [...data, ...books].map((x) => x[1])).then((m) => {
      this.state.steps.forEach((s) => { s.state = 'done'; });
      // Made-up data ends somewhere: start on its last day.
      const last = m.answer.body.last as string | null;
      if (last && !today) this.today = last;
      this.state = { ...this.state, running: false };
    }, (e: Error) => {
      const at = this.state.steps.find((s) => s.state === 'run');
      if (at) at.state = 'fail';
      this.state = { ...this.state, running: false, error: e.message };
    });
  }
  async openCompany(id: string) {
    const c = this.companies.find((x) => x.id === id)!;
    const get = (l: Packed[]): [string, Uint8Array][] => l.map((f) => [f.name, f.bytes.slice()]);
    this.begin(c.name, c.today, get(c.data), get(c.books));
  }
  async openFiles(data: File[], books: File[]) {
    const get = (l: File[]) => Promise.all(l.map(async (f): Promise<[string, Uint8Array]> => [f.name, new Uint8Array(await f.arrayBuffer())]));
    const [d, b] = await Promise.all([get(data), get(books)]);
    this.begin('Your files', null, d, b);
  }
}
async function begin() {
  const wait = document.body.appendChild(h('p', { class: 'empty' }, 'Opening the engine…'));
  try {
    const [wasm, samples] = await Promise.all([unpack('engine'), unpack('samples')]);
    wait.remove();
    await run(new Inside(wasm, companies(samples), text('worker')),
      h('div', { class: 'banner' }, 'Everything runs inside this page. No file leaves your computer. The built-in companies are made up.'));
  } catch (e) {
    wait.textContent = 'This browser is too old to run the engine. Use a current Edge, Chrome, Firefox or Safari.';
    console.error(e);
  }
}
void begin();
