// The engine's thread. It gets the wasm bytes and the files by message and never touches the network.
interface Engine { memory: WebAssembly.Memory; room(n: number): number; call(p: number, n: number): number; length(): number }
let engine: Engine | null = null;
let fault = '';
const post = (m: any, move: Transferable[] = []) => (self as any).postMessage(m, move);
const read = (p: number, n: number) => new TextDecoder().decode(new Uint8Array(engine!.memory.buffer, p, n));

async function start(wasm: ArrayBuffer) {
  const module = await WebAssembly.compile(wasm);
  // Two libraries bring imports for random numbers and the clock, which reading and filling workbooks never call.
  const imports: Record<string, Record<string, unknown>> = {};
  for (const i of WebAssembly.Module.imports(module)) (imports[i.module] ??= {})[i.name] = () => { throw new Error('not available here: ' + i.name); };
  const instance = await WebAssembly.instantiate(module, {
    ...(imports as WebAssembly.Imports),
    env: { tell: (step: number, p: number, n: number) => { const text = read(p, n); if (step === 99) fault = text; else post({ step, text }); } },
  });
  engine = instance.exports as unknown as Engine;
}
function ask(head: object, files: Uint8Array[]) {
  const e = engine!;
  const j = new TextEncoder().encode(JSON.stringify(head));
  const size = 4 + j.length + files.reduce((a, f) => a + f.length, 0);
  const p = e.room(size);
  const m = new Uint8Array(e.memory.buffer, p, size);
  new DataView(e.memory.buffer, p).setUint32(0, j.length, true);
  m.set(j, 4);
  let at = 4 + j.length;
  for (const f of files) { m.set(f, at); at += f.length; }
  const q = e.call(p, size);
  const out = new Uint8Array(e.memory.buffer, q, e.length());
  const n = new DataView(out.buffer, out.byteOffset).getUint32(0, true);
  const answer = JSON.parse(new TextDecoder().decode(out.subarray(4, 4 + n)));
  return { answer, bytes: out.slice(4 + n) };
}
self.onmessage = async (ev: MessageEvent) => {
  const m = ev.data;
  try {
    if (m.wasm) { await start(m.wasm); return post({ id: m.id, answer: { status: 200, body: {} } }); }
    fault = '';
    const { answer, bytes } = ask(m.head, m.files ?? []);
    post({ id: m.id, answer, bytes }, [bytes.buffer]);
  } catch (e) {
    // A fault leaves the engine's memory in an unknown state: the page starts a new one.
    const full = e instanceof RangeError || /memory|allocat/i.test(fault + String(e));
    post({ id: m.id, dead: true, answer: { status: 500, body: { error: full
      ? 'These files are too large for a page in the browser. The installed app has no such limit.'
      : 'The engine met a fault with these files and stopped. Nothing left your computer.' }, fault: fault || String(e) } });
  }
};
