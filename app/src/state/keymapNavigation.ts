export const keymapNavigationEvent = 'dxmod-open-keymap';
export interface KeyMapTarget { bindingId: string; nonce: number }
export function openKeyMap(bindingId: string) {
  window.dispatchEvent(new CustomEvent<KeyMapTarget>(keymapNavigationEvent, { detail: { bindingId, nonce: Date.now() } }));
}
