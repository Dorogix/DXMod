// Russian numbers for the installer window: sizes in МБ / ГБ with a comma, counts with ru-RU grouping, plural forms.

const MB = 1024 * 1024;
const GB = 1024 * MB;

/** 1 234 567 → «1 234 567» (ru-RU grouping). */
export function num(n: number): string {
  return Math.round(n).toLocaleString("ru-RU");
}

/** Bytes → «59,6 МБ», «260 МБ», «1,4 ГБ», «327 ГБ» (one decimal below 100, none above; never «0 МБ» for a real file). */
export function size(bytes: number): string {
  const b = Math.max(0, bytes);
  const [value, unit] = b >= GB ? [b / GB, "ГБ"] : [b / MB, "МБ"];
  const digits = value < 100 ? 1 : 0;
  const shown = b > 0 && value < 0.1 ? 0.1 : value;
  return `${shown.toLocaleString("ru-RU", { minimumFractionDigits: 0, maximumFractionDigits: digits })} ${unit}`;
}

/** plural(5, ["файл", "файла", "файлов"]) → «файлов». */
export function plural(n: number, forms: readonly [string, string, string]): string {
  const a = Math.abs(Math.trunc(n)) % 100;
  const b = a % 10;
  if (a > 10 && a < 20) return forms[2];
  if (b > 1 && b < 5) return forms[1];
  if (b === 1) return forms[0];
  return forms[2];
}

export const FILE_FORMS = ["файл", "файла", "файлов"] as const;

/** «10 файлов», «1 файл», «3 файла». */
export function files(n: number): string {
  return `${num(n)} ${plural(n, FILE_FORMS)}`;
}

/** Percent 0…100 as an integer that reaches 100 only when everything is done. */
export function percent(done: number, total: number): number {
  if (total <= 0) return 0;
  const p = (done / total) * 100;
  return p >= 100 ? 100 : Math.min(99, Math.floor(p));
}
