export const worldMapNavigationEvent = 'dxmod-open-world-map';
/** Opens «Карта мира конфликтов» (e.g. from the preflight issue «world-map»). */
export function openWorldMap() {
  window.dispatchEvent(new CustomEvent(worldMapNavigationEvent));
}
