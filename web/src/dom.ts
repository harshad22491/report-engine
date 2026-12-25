// A few lines instead of a framework.
type Child = Node | string | number | null | undefined | false | Child[];
type Attrs = Record<string, unknown>;

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Attrs | null, ...kids: Child[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v as EventListener);
    else if (k === 'class') e.className = v as string;
    else if (k in e && typeof v !== 'string') (e as any)[k] = v;
    else if (k === 'value') (e as any).value = v;
    else e.setAttribute(k, v === true ? '' : String(v));
  }
  add(e, kids);
  return e;
}
function add(e: Node, kids: Child[]) {
  for (const c of kids) {
    if (Array.isArray(c)) add(e, c);
    else if (c !== null && c !== undefined && c !== false) e.appendChild(c instanceof Node ? c : document.createTextNode(String(c)));
  }
}
const paths: Record<string, string> = {
  setup: 'M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3zm0 0v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3',
  proof: 'M9 11l3 3 8-9M20 12v7a2 2 0 01-2 2H5a2 2 0 01-2-2V5a2 2 0 012-2h10',
  mistakes: 'M12 8v5m0 3.5v.01M10.3 3.9L2.4 17.6A2 2 0 004.1 20.6h15.8a2 2 0 001.7-3L13.7 3.9a2 2 0 00-3.4 0z',
  daily: 'M4 5h16v16H4zM4 10h16M8 3v4M16 3v4M8 14h3M8 17h6',
  more: 'M5 12h.01M12 12h.01M19 12h.01',
  lock: 'M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3',
  pen: 'M4 20l4-1L19 8l-3-3L5 16zM14 7l3 3',
  check: 'M5 13l4 4L19 7',
  alert: 'M12 6v8m0 4v.01',
  ask: 'M9 9a3 3 0 115 2c-1 .8-2 1.3-2 3m0 4v.01',
  sum: 'M17 5H7l6 7-6 7h10',
  same: 'M6 9h12M6 15h12',
  count: 'M9 4L7 20M17 4l-2 16M4 9h16M4 15h16',
  dash: 'M6 12h12',
  db: 'M5 6c0-1.5 3-2.5 7-2.5s7 1 7 2.5-3 2.5-7 2.5S5 7.5 5 6zm0 0v12c0 1.5 3 2.5 7 2.5s7-1 7-2.5V6',
  left: 'M15 5l-7 7 7 7', right: 'M9 5l7 7-7 7', close: 'M6 6l12 12M18 6L6 18',
  file: 'M6 3h8l4 4v14H6zM14 3v4h4', plus: 'M12 5v14M5 12h14', calendar: 'M4 6h16v14H4zM4 10h16M8 4v4M16 4v4',
  down: 'M12 4v12m-5-5l5 5 5-5M5 20h14',
};
export function icon(name: keyof typeof paths | string, size = 18): SVGSVGElement {
  const ns = 'http://www.w3.org/2000/svg';
  const s = document.createElementNS(ns, 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('width', String(size));
  s.setAttribute('height', String(size));
  s.setAttribute('aria-hidden', 'true');
  s.setAttribute('class', 'icon');
  const p = document.createElementNS(ns, 'path');
  p.setAttribute('d', paths[name] ?? '');
  s.appendChild(p);
  return s;
}
export function fill(e: Element, ...kids: Child[]) {
  e.replaceChildren();
  add(e, kids);
}
export function button(label: Child, onclick: (e: MouseEvent) => unknown, attrs: Attrs = {}): HTMLButtonElement {
  return h('button', { type: 'button', ...attrs, onclick }, label);
}
/** Run something slow: the button waits, a failure is shown. */
export async function busy<T>(b: HTMLButtonElement | null, f: () => Promise<T>): Promise<T | undefined> {
  if (b?.getAttribute('aria-busy') === 'true') return undefined;
  b?.setAttribute('aria-busy', 'true');
  try {
    return await f();
  } catch (e) {
    note((e as Error).message || 'Something went wrong.', 'bad');
    return undefined;
  } finally {
    b?.removeAttribute('aria-busy');
  }
}
let notes: HTMLElement | null = null;
export function note(text: string, tone: 'good' | 'bad' | 'plain' = 'plain') {
  notes ??= document.body.appendChild(h('div', { class: 'notes', role: 'status', 'aria-live': 'polite' }));
  const n = h('div', { class: `note ${tone}` }, h('span', null, text));
  n.append(button(icon('close', 16), () => n.remove(), { class: 'quiet', 'aria-label': 'Close' }));
  notes.append(n);
  if (tone !== 'bad') setTimeout(() => n.remove(), 6000);
  while (notes.children.length > 3) notes.firstElementChild!.remove();
}

/** A small sign that says its sentence when it is pointed at, tapped or reached with the keyboard. */
export function sign(text: string) {
  const s = h('span', { class: 'sign', tabindex: '0', role: 'img', 'aria-label': text }, icon('ask', 14));
  let tip: HTMLElement | null = null;
  const show = () => {
    if (tip) return;
    tip = document.body.appendChild(h('div', { class: 'tip', 'aria-hidden': 'true' }, text));
    place();
    addEventListener('scroll', place, true);
  };
  const place = () => {
    if (!tip) return;
    if (!s.isConnected) return hide();
    const a = s.getBoundingClientRect(), b = tip.getBoundingClientRect();
    const up = a.bottom + 6 + b.height > innerHeight;
    tip.style.left = `${Math.max(8, Math.min(a.left, innerWidth - b.width - 8))}px`;
    tip.style.top = `${up ? Math.max(8, a.top - b.height - 6) : a.bottom + 6}px`;
  };
  const hide = () => { tip?.remove(); tip = null; removeEventListener('scroll', place, true); };
  for (const on of ['mouseenter', 'focus']) s.addEventListener(on, show);
  for (const off of ['mouseleave', 'blur']) s.addEventListener(off, hide);
  s.addEventListener('keydown', (e) => { if (e.key === 'Escape') hide(); });
  addEventListener('hashchange', hide, { once: true });
  return s;
}
export interface AskField {
  name: string; label: string; value?: string; type?: string; required?: boolean; long?: boolean; hint?: string; list?: string[];
  autocomplete?: string;
}
/** A question in a dialog. Null when the person steps back. `act` may refuse: its message stays in the dialog. */
export function ask(o: {
  title: string; text?: Child; fields?: AskField[]; ok: string; danger?: boolean; only?: boolean;
  act?: (v: Record<string, string>) => Promise<void>;
}): Promise<Record<string, string> | null> {
  return new Promise((done) => {
    const problem = h('p', { class: 'problem', role: 'alert', hidden: true });
    const inputs = (o.fields ?? []).map((f) => {
      const id = 'ask-' + f.name;
      const common = { id, name: f.name, required: f.required ?? false, autocomplete: f.autocomplete ?? 'off' };
      const box = f.long
        ? h('textarea', { ...common, rows: 3, value: f.value ?? '' })
        : h('input', { ...common, type: f.type ?? 'text', value: f.value ?? '' });
      if (f.list?.length) {
        box.setAttribute('list', id + '-list');
      }
      return h('div', { class: 'field' }, h('label', { for: id }, f.label), box,
        f.list?.length ? h('datalist', { id: id + '-list' }, f.list.map((x) => h('option', { value: x }))) : null,
        f.hint ? h('p', { class: 'hint' }, f.hint) : null);
    });
    const ok = h('button', { type: 'submit', class: o.danger ? 'main danger' : 'main' }, o.ok);
    const form: HTMLFormElement = h('form', {
      onsubmit: async (e: Event) => {
        e.preventDefault();
        const v = Object.fromEntries([...new FormData(form)].map(([k, x]) => [k, String(x)]));
        if (o.act) {
          problem.hidden = true;
          ok.setAttribute('aria-busy', 'true');
          try {
            await o.act(v);
          } catch (err) {
            problem.textContent = (err as Error).message;
            problem.hidden = false;
            return;
          } finally {
            ok.removeAttribute('aria-busy');
          }
        }
        answer = v;
        d.close();
      },
    }, h('h2', null, o.title), o.text ? h('div', { class: 'ask-text' }, o.text) : null, inputs, problem,
      h('div', { class: 'row end' }, o.only ? null : button('Cancel', () => d.close()), ok));
    let answer: Record<string, string> | null = null;
    const back = document.activeElement as HTMLElement | null;
    const d: HTMLDialogElement = h("dialog", { onclose: (): void => { d.remove(); back?.focus?.(); done(answer); } }, form);
    document.body.append(d);
    d.showModal();
    (form.querySelector('input,textarea') as HTMLElement | null)?.focus();
  });
}
export function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = h('a', { href: url, download: name });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
