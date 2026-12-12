export function emitEffect(
  kind: "select" | "drag" | "play" | "sort",
  x = innerWidth / 2,
  y = innerHeight / 2,
) {
  window.dispatchEvent(
    new CustomEvent("dx-effect", { detail: { kind, x, y } }),
  );
}
