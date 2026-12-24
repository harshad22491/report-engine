import test from 'node:test';
import assert from 'node:assert/strict';
import { addDays, dateFrom, dateText, eventText, share, valueText, weekday } from '../src/format.ts';

const D = 'dd/mm/yyyy' as const;
test('dates both ways', () => {
  assert.equal(dateText('2026-07-01', D), '01/07/2026');
  assert.equal(dateText('2026-07-01', 'mm/dd/yyyy'), '07/01/2026');
  assert.equal(dateFrom('1/7/26', D), '2026-07-01');
  assert.equal(dateFrom('7/1/2026', 'mm/dd/yyyy'), '2026-07-01');
  assert.equal(dateFrom('31.12.2026', D), '2026-12-31');
  for (const bad of ['31/02/2026', '1/13/2026', 'x', '', '1/2', '1/2/3/4', '1/1/202']) assert.equal(dateFrom(bad, D), null, bad);
  assert.equal(addDays('2026-02-28', 1), '2026-03-01');
  assert.equal(weekday('2026-12-24'), 'Thursday');
});
test('values', () => {
  assert.equal(valueText({ d: '2026-07-01' }, D), '01/07/2026');
  assert.equal(valueText({ t: '2026-07-01T00:00:00' }, D), '01/07/2026');
  assert.equal(valueText({ t: '2026-07-01T09:05:00' }, D), '01/07/2026 09:05');
  assert.equal(valueText(12.5, D), '12.5');
  assert.equal(valueText(100, D), '100');
  assert.equal(valueText(12.5, D, { decimals: 3 }), '12.500');
  assert.equal(valueText(0.0525, D, { percent: true }), '5.25%');
  assert.equal(valueText(0.05, D, { percent: true, decimals: 1 }), '5.0%');
  assert.equal(valueText(null, D), '');
});
test('a share never hides a wrong cell', () => {
  assert.equal(share(9999, 10000), '99.9%');
  assert.equal(share(10000, 10000), '100%');
  assert.equal(share(979, 1000), '97.9%');
  assert.equal(share(899, 1000), '89%');
  assert.equal(share(0, 0), '–');
});
test('history reads as sentences', () => {
  const e = (kind: string, detail: any) => eventText({ id: 1, at: '', by: 'a', kind, detail }, D);
  assert.equal(e('save', { heading: 'REMARK', row: 'D-1', after: 'ok', before: null }), 'REMARK (D-1): entered ok');
  assert.equal(e('correction', { heading: 'QTY', row: 'D-1', before: 5, after: 6 }), 'QTY (D-1): corrected from 5 to 6');
  assert.equal(e('generate', { rows: 12, missing: 1 }), 'Generated the workbook, 12 rows, with 1 value still blank');
});
