export const DEFAULT_SIDEBAR_WIDTH = 292;
export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
export function sidebarWidthBounds(viewport_width: number) {
  const min = Math.min(240, Math.max(84, viewport_width - 320));
  return { min, max: Math.max(min, Math.min(460, viewport_width - 480)) };
}
