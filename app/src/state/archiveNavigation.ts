export interface ArchiveTarget { archiveName: string; modId: number | null; path: string; nonce: number }
export const archiveNavigationEvent = 'dxmod-open-archive';
export function openArchiveEntry(archiveName: string, modId: number | null, path: string) {
  window.dispatchEvent(new CustomEvent<ArchiveTarget>(archiveNavigationEvent, { detail: { archiveName, modId, path, nonce: Date.now() } }));
}
