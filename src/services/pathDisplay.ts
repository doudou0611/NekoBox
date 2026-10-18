/** Format filesystem paths for UI only; keep original values for file operations. */
export function formatPath(path?: string | null): string {
  if (!path) return '';
  const normalized = path.replace(/\\/g, '/');
  if (/^\/\/\?\/UNC\//i.test(normalized)) return `//${normalized.slice(8)}`;
  // Only strip the extended prefix for drive paths, not device or volume paths.
  if (/^\/\/\?\/[a-z]:\//i.test(normalized)) return normalized.slice(4);
  return normalized;
}
