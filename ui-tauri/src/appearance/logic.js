export const APPEARANCE_KEY = 'ictwb.display.appearance';
export const TRANSPARENCY_KEY = 'ictwb.display.transparency';

export function normalizeAppearance(v) {
  return v === 'light' || v === 'dark' || v === 'system' ? v : 'system';
}

export function readStoredAppearance(storage) {
  try {
    return normalizeAppearance(storage?.getItem?.(APPEARANCE_KEY));
  } catch {
    return 'system';
  }
}

export function readStoredReducedTransparency(storage) {
  try {
    return storage?.getItem?.(TRANSPARENCY_KEY) === '0';
  } catch {
    return false;
  }
}

export function resolveTheme(appearance, systemDark) {
  if (appearance === 'dark') return 'dark';
  if (appearance === 'light') return 'light';
  return systemDark ? 'dark' : 'light';
}

export function resolveSurface({ reducedTransparency, webgl2 }) {
  return reducedTransparency || !webgl2 ? 'flat' : 'glass';
}

export function resolveGlassSurface(theme) {
  return theme === 'dark' ? 'liquid' : 'hybrid';
}

export function writeStoredAppearance(storage, appearance) {
  const next = normalizeAppearance(appearance);
  try { storage?.setItem?.(APPEARANCE_KEY, next); } catch { /* 忽略 */ }
  return next;
}

export function writeStoredReducedTransparency(storage, reduced) {
  const next = Boolean(reduced);
  try { storage?.setItem?.(TRANSPARENCY_KEY, next ? '0' : '1'); } catch { /* 忽略 */ }
  return next;
}
