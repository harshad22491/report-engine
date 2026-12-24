// What all screens share: who is here, which company, how dates look, where we are.
import type { Backend } from './api.ts';
import type { Json, ReportLine, Status } from './types.ts';
import { dateText, momentText, valueText, type Look } from './format.ts';

export const app = {
  back: null as unknown as Backend,
  status: null as Status | null,
  /** Set by the daily screen while typed values are not saved. */
  unsaved: 0,
  redraw: () => {},
};
export const style = () => app.status?.company.dates ?? 'dd/mm/yyyy';
export const day = (iso: string | null | undefined) => dateText(iso, style());
export const moment = (utc: string) => momentText(utc, style());
export const show = (v: Json | undefined, look?: Look) => valueText(v, style(), look);
export const isAdmin = () => app.status?.user.admin ?? false;
export async function reload() {
  app.status = await app.back.call<Status>('status');
}
export function reportFrom(path: string | undefined): ReportLine | undefined {
  const all = app.status?.reports ?? [];
  return all.find((r) => r.id === path) ?? all[0];
}
export const link = (...parts: string[]) => '#/' + parts.map(encodeURIComponent).join('/');
export function go(...parts: string[]) {
  location.hash = link(...parts);
}
