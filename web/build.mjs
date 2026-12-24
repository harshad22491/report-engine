// node build.mjs app  -> dist/app.html   (goes into the local app when that is built)
// node build.mjs try  -> dist/try/index.html (engine and made-up companies inside; see crates/wasm/build.sh)
import { build } from 'esbuild';
import { createHash } from 'node:crypto';
import { gzipSync } from 'node:zlib';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const what = process.argv[2] ?? 'app';
const bundle = async (entry, define = {}) => {
  const r = await build({
    entryPoints: [join(here, 'src', entry)], bundle: true, minify: true, write: false, format: 'iife', target: 'es2022', charset: 'utf8',
    loader: { '.css': 'text' }, define, legalComments: 'none',
  });
  return r.outputFiles[0].text.trim().replaceAll('</script', '<\\/script');
};
const css = async () => (await build({ entryPoints: [join(here, 'src/style.css')], minify: true, write: false, target: 'esnext' })).outputFiles[0].text.trim();
const page = (title, csp, style, scripts, body = '') => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
${csp ? `<meta http-equiv="Content-Security-Policy" content="${csp}">\n` : ''}<meta name="referrer" content="no-referrer"><link rel="icon" href="data:,">
<title>${title}</title><style>${style}</style></head><body>${body}
${scripts.join('\n')}
</body></html>
`;
mkdirSync(join(here, 'dist/try'), { recursive: true });
if (what === 'app') {
  const js = await bundle('main.ts');
  // The app sends its own policy as a header; the hash lets exactly this script run.
  const hash = createHash('sha256').update(js).digest('base64');
  const html = page('Report engine', '', await css(), [`<script>${js}</script>`]).replace('<head>', `<head><!--script:sha256-${hash}-->`);
  writeFileSync(join(here, 'dist/app.html'), html);
  console.log('dist/app.html', (html.length / 1024).toFixed(0) + ' KB');
} else {
  const wasm = process.env.WASM;
  const samples = process.env.SAMPLES;
  if (!wasm || !existsSync(wasm) || !samples) throw new Error('set WASM=<file.wasm> and SAMPLES=<samples.json>; or run crates/wasm/build.sh');
  const worker = await bundle('worker.ts');
  const js = await bundle('try.ts');
  const b64 = (b) => gzipSync(b, { level: 9 }).toString('base64');
  const csp = "default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval' blob:; worker-src blob:; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; form-action 'none'; base-uri 'none'";
  const html = page('Report engine: try it', csp, await css(), [
    `<script type="text/plain" id="engine">${b64(readFileSync(wasm))}</script>`,
    `<script type="text/plain" id="samples">${b64(readFileSync(samples))}</script>`,
    `<script type="text/plain" id="worker">${worker}</script>`,
    `<script>TRY_PAGE=1;${js}</script>`,
  ]);
  writeFileSync(join(here, 'dist/try/index.html'), html);
  console.log('dist/try/index.html', (html.length / 1e6).toFixed(2) + ' MB');
}
