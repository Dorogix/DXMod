export function plural(count: number, one: string, few: string, many: string) {
  const value = Math.abs(count) % 100;
  if (value >= 11 && value <= 14) return many;
  const last = value % 10;
  if (last === 1) return one;
  if (last >= 2 && last <= 4) return few;
  return many;
}

/** Digits grouped by thousands with a narrow no-break (thin) space: 22261 -> "22 261". */
export function groupDigits(count: number) {
  return Math.round(count)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, "\u202f");
}

/** The number with thin-space groups and the agreeing noun: "22 261 правило". */
export function countText(count: number, one: string, few: string, many: string) {
  return `${groupDigits(count)} ${plural(count, one, few, many)}`;
}

export function sectionName(name: string) {
  return (
    name
      .replace(/_separator[-_=~*\s.]*$/i, "")
      .replace(/^[-_=~*\s.]+|[-_=~*\s.]+$/g, "") || "Раздел"
  );
}

export function formatBytes(bytes: number) {
  const units = ["Б", "КБ", "МБ", "ГБ"];
  const index = Math.min(3, Math.max(0, Math.floor(Math.log(Math.max(1, bytes)) / Math.log(1024))));
  return `${(bytes / 1024 ** index).toLocaleString("ru-RU", { maximumFractionDigits: index ? 1 : 0 })} ${units[index]}`;
}

/** Limits of the owner's build name (`setBuildName`), in characters; the core refuses longer values. */
export const BUILD_TITLE_MAX = 48;
export const BUILD_SUBTITLE_MAX = 64;
