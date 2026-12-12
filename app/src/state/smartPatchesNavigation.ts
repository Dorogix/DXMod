export const smartPatchesNavigationEvent = 'dxmod-open-smart-patches';
/** Opens «Умные патчи» (e.g. from the preflight issue «Советы LOOT»). */
export function openSmartPatches() {
  window.dispatchEvent(new CustomEvent(smartPatchesNavigationEvent));
}
