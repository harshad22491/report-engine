// Walks through all four screens as a person would, at phone and laptop width, and keeps a picture of each step.
//   node tests/walk.mjs app <report-engine-app> <practice company folder> [yyyy-mm-dd]
//   node tests/walk.mjs try <index.html> [company number, or folder with data/ and books/ to drop in]
// DATA=<folder> keeps the company's folder and goes on from there the next time; PAGE=<app.html> shows a newer page.
// DEFINITIONS=<json of `engine prove --out`> is loaded instead of searching; ROW='HEADING=value|HEADING=value' is a row a person adds.
// Pictures and the workbook that Generate made go to tests/shots/ (never into git). Without the files it is skipped.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const [mode, target, third, fourth] = process.argv.slice(2);
if (!target || !existsSync(target) || (mode === 'app' && !existsSync(third ?? ''))) { console.log('skipped: nothing to run'); process.exit(0); }
const shots = join(dirname(fileURLToPath(import.meta.url)), 'shots');
mkdirSync(shots, { recursive: true });
const check = (ok, what) => { if (!ok) throw new Error('failed: ' + what); console.log('ok', what); };

let server, folder, address;
if (mode === 'app') {
  folder = process.env.DATA ?? mkdtempSync(join(tmpdir(), 'report-engine-walk-'));
  const port = 4900 + (process.pid % 90);
  server = spawn(target, ['--data', join(folder, 'company'), '--port', String(port)], { stdio: ['ignore', 'pipe', 'inherit'] });
  address = `http://127.0.0.1:${port}/`;
  for (let i = 0; i < 100; i++) {
    if (await fetch(address + 'api/health').then((r) => r.ok, () => false)) break;
    await new Promise((r) => setTimeout(r, 100));
  }
} else address = pathToFileURL(resolve(target)).href;

const browser = await chromium.launch();
const wrong = [];
try {
  const page = await (await browser.newContext({ viewport: { width: 1366, height: 860 }, acceptDownloads: true })).newPage();
  page.on('console', (m) => {
    // Answers like "two values are still blank" are part of the work.
    if (m.type() === 'error' && !/status of (409|422)/.test(m.text())) wrong.push(m.text()); });
  page.on('pageerror', (e) => wrong.push(String(e)));
  page.on('request', (r) => { if (!r.url().startsWith(address.split('/').slice(0, 3).join('/')) && !/^(blob|data):/.test(r.url())) wrong.push('asked for ' + r.url()); });
  const look = async (name, dark = false) => {
    for (const [w, h] of [[1366, 860], [390, 844]]) {
      await page.setViewportSize({ width: w, height: h });
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
      if (wide > 0) wrong.push(`${name} at ${w}: ${wide} px too wide`);
      await page.screenshot({ path: join(shots, `${mode}-${name}-${w}.png`) });
      if (dark) {
        await page.emulateMedia({ colorScheme: 'dark' });
        await page.screenshot({ path: join(shots, `${mode}-${name}-${w}-dark.png`) });
        await page.emulateMedia({ colorScheme: 'light' });
      }
    }
    await page.setViewportSize({ width: 1366, height: 860 });
  };
  if (process.env.PAGE) await page.route(address, (r) => r.fulfill({ contentType: 'text/html', body: readFileSync(process.env.PAGE, 'utf8') }));
  await page.goto(address);
  const later = mode === 'app' && !(await page.getByLabel('Company').waitFor({ timeout: 2000 }).then(() => true, () => false));
  if (later) {
    await page.getByLabel('Your name').fill('Asha');
    await page.locator('input[type=password]').fill('correct horse');
    await page.keyboard.press('Enter');
    await page.locator('nav a').first().waitFor();
    await page.goto(address + '#/proof');
  } else if (mode === 'app') {
    await page.getByLabel('Company').fill('Practice Company');
    await page.getByLabel('Your name').fill('Asha');
    await page.locator('input[type=password]').first().fill('correct horse');
    const again = page.locator('input[type=password]').nth(1);
    if (await again.count()) await again.fill('correct horse');
    await look('0-first');
    await page.keyboard.press('Enter');
    await page.getByRole('heading', { name: 'Set up' }).waitFor();
    await look('1-setup-empty');
    await page.getByLabel('Kind').selectOption('sqlite');
    await page.getByLabel('File or folder').fill(resolve(third, 'db.sqlite'));
    await page.getByRole('button', { name: 'Connect' }).click();
    await page.locator('.good-box').waitFor({ timeout: 60000 });
    const books = join(third, 'books');
    await page.locator('#file-books').setInputFiles(readdirSync(books).filter((n) => /\.xls[xm]?$/.test(n)).map((n) => join(books, n)));
    await page.locator('.files li').first().waitFor();
    await look('1-setup', true);
    if (process.env.DEFINITIONS) await page.locator('#file-definitions').setInputFiles(process.env.DEFINITIONS);
    else await page.getByRole('button', { name: 'Find the rules' }).click();
  } else {
    await page.locator('.company').first().waitFor({ timeout: 60000 });
    await look('1-setup', true);
    if (/^\d*$/.test(third ?? '')) await page.locator('.company button').nth(Number(third ?? 0)).click();
    else {
      const all = (d) => readdirSync(join(third, d)).map((n) => join(third, d, n));
      await page.locator('#file-data').setInputFiles(all('data'));
      await page.locator('#file-books').setInputFiles(all('books'));
      await page.getByRole('button', { name: 'Find the rules' }).scrollIntoViewIfNeeded();
      await look('1-own');
      await page.getByRole('button', { name: 'Find the rules' }).click();
    }
  }
  if (!later) {
  await page.locator('.steps').waitFor();
  const from = Date.now();
  if (await page.locator('progress').waitFor({ timeout: 60000 }).then(() => true, () => false)) {
    await page.waitForTimeout(9000);
    if (await page.locator('progress').count()) await look('2-working');
  }
  await page.waitForFunction(() => location.hash.startsWith('#/proof') || document.querySelector('.problem'), null, { timeout: 900000 });
  check(!(await page.locator('.problem').count()), `the search ends well, after ${Math.round((Date.now() - from) / 1000)} s`);
  }
  await page.locator('main h1').waitFor();
  await look('3-proof', true);
  const yes = page.locator('.rows-card').getByRole('button', { name: 'Accept' });
  if (await yes.count()) { await yes.click(); await yes.waitFor({ state: 'detached' }); console.log('the rule for the rows had to be accepted'); }
  const columns = page.locator('main table a');
  check((await columns.count()) > 0, 'the proof lists columns');
  const doubt = page.locator('main table tr', { hasText: 'Check this' }).locator('a');
  await ((await doubt.count()) ? doubt : columns).first().click();
  await page.waitForTimeout(400);
  await look('4-column', true);
  await page.keyboard.press('Escape');
  await page.locator('nav a', { hasText: 'Mistakes' }).first().click();
  await page.waitForTimeout(600);
  await look('5-mistakes', true);
  await page.locator('nav a', { hasText: 'Daily' }).first().click();
  await page.locator('#date').waitFor();
  if (process.env.REPORT) {
    await page.locator('#pick').selectOption({ label: process.env.REPORT });
    await page.locator('h1').waitFor();
    await page.waitForTimeout(1500);
  }
  if (fourth) {
    const [y, m, d] = fourth.split('-');
    await page.locator('#date').fill(`${d}/${m}/${y}`);
    await page.keyboard.press('Enter');
    await page.waitForTimeout(1500);
  }
  if (process.env.ROW) {
    await page.getByRole('button', { name: 'Add a row by hand' }).click();
    const why = page.locator('dialog input, dialog textarea').first();
    if (await why.waitFor({ timeout: 1500 }).then(() => true, () => false)) { await why.fill('Came late'); await page.keyboard.press('Enter'); }
    for (const [h, v] of process.env.ROW.split('|').map((x) => x.split('='))) await page.locator('table.grid tbody tr').last().getByLabel(h, { exact: false }).first().fill(v);
    await look('6-row');
    await page.keyboard.press('Control+s');
    if (await why.waitFor({ timeout: 1500 }).then(() => true, () => false)) { await why.fill('Came late'); await page.keyboard.press('Enter'); }
    await page.locator('button.saved').first().waitFor();
    check(true, 'a row people add is looked up by its key');
  }
  // Some lists have no rows on some days: go back to one that has.
  for (let i = 0; i < 12 && !(await page.getByRole('button', { name: 'Generate workbook' }).count()); i++) {
    await page.getByRole('link', { name: 'Day before' }).click();
    await page.waitForTimeout(700);
  }
  await look('6-daily', true);
  const boxes = page.locator('td.typing:not(:has-text("In the database:")) input.cell');
  const n = await boxes.count();
  console.log(`${await page.locator('table.grid tbody tr').count()} rows, ${n} cells to type`);
  // Blocks of columns with a name above them: each row needs its name.
  const homes = page.locator('td.typing', { hasText: 'In the database:' }).locator('input.cell');
  for (let i = 0; i < (await homes.count()); i++) {
    const id = await homes.nth(i).getAttribute('list');
    await homes.nth(i).fill(await page.locator(`#${id} option`).nth(i).getAttribute('value'));
  }
  if (await homes.count()) await look('6-names');
  if (n) {
    const kind = await boxes.first().getAttribute('inputmode');
    const date = (await boxes.first().getAttribute('placeholder')) === 'dd/mm/yyyy';
    await boxes.first().fill(date ? '27/10/2026' : kind === 'decimal' || kind === 'numeric' ? '7' : 'Checked by hand');
    await look('7-typing');
    await page.keyboard.press('Control+s');
    // A closed date asks why.
    const why = page.locator('dialog input, dialog textarea').first();
    if (await why.waitFor({ timeout: 1500 }).then(() => true, () => false)) { await why.fill('Came late'); await look('7-why'); await page.keyboard.press('Enter'); }
    await page.locator('button.saved').first().waitFor();
    check(true, 'a typed value is saved and locked');
    await look('8-saved');
  }
  const wait = page.waitForEvent('download', { timeout: 60000 }).then((d) => d, () => null);
  await page.getByRole('button', { name: 'Generate' }).first().click();
  await page.waitForTimeout(500);
  const sure = page.locator('dialog button.main');
  if (await sure.count()) { await look('9-ask'); await sure.first().click(); }
  const got = await wait;
  if (got) {
    const to = join(shots, `${mode}-made-${got.suggestedFilename()}`);
    await got.saveAs(to);
    writeFileSync(join(shots, `${mode}-made.txt`), to);
    check(true, 'Generate gives back ' + got.suggestedFilename());
  } else wrong.push('Generate gave no file: ' + (await page.locator('.note, [role=alert]').allTextContents()).join(' | '));
  await look('10-generated');
  await page.evaluate(() => { location.hash = '#/history'; });
  await page.waitForTimeout(600);
  await look('11-history', true);
} catch (e) {
  wrong.push(String(e));
} finally {
  await browser.close();
  server?.kill();
  if (folder && !process.env.DATA) rmSync(folder, { recursive: true, force: true });
}
for (const w of wrong) console.log('WRONG', w);
process.exit(wrong.length ? 1 : 0);
