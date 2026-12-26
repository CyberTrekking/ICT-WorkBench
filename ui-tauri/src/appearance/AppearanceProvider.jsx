import { createContext, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { GlassStyles } from '../components/liquid-glass/glass-layer';
import { GlassSurfaceProvider } from '../components/liquid-glass/glass-surface';

import {
  APPEARANCE_KEY, TRANSPARENCY_KEY, normalizeAppearance,
  readStoredAppearance, readStoredReducedTransparency,
  resolveTheme, resolveSurface, resolveGlassSurface,
  writeStoredAppearance, writeStoredReducedTransparency,
} from './logic';

export { APPEARANCE_KEY, TRANSPARENCY_KEY, resolveTheme, resolveSurface };

const AppearanceContext = createContext(null);

function readAppearance() {
  try { return readStoredAppearance(localStorage); } catch { return 'system'; }
}
function readReducedTransparency() {
  try { return readStoredReducedTransparency(localStorage); } catch { return false; }
}
export function detectWebGL2() {
  if (typeof document === 'undefined') return false;
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2');
    if (!gl) return false;
    const lose = gl.getExtension?.('WEBGL_lose_context');
    lose?.loseContext?.();
    return true;
  } catch { return false; }
}
function readSystemDark() {
  try { return window.matchMedia('(prefers-color-scheme: dark)').matches; } catch { return false; }
}
function themeMotionEnabled() {
  try {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return false;
    return !document.querySelector('.app.reduce-motion');
  } catch { return true; }
}

/** 让官方 GlassTabs 的镜片先滑到新选项；浅↔深会切换 glassSurface（hybrid↔liquid），立刻换主题会让 GlassLens 重建并跳过滑动。 */
export const THEME_SWITCH_DELAY_MS = 380;

export function AppearanceProvider({ children }) {
  const [appearance, setAppearanceState] = useState(readAppearance);
  const [reducedTransparency, setReducedState] = useState(readReducedTransparency);
  const [systemDark, setSystemDark] = useState(readSystemDark);
  const [theme, setThemeState] = useState(() => resolveTheme(readAppearance(), readSystemDark()));
  const [webgl2, setWebgl2] = useState(() => detectWebGL2());
  const appearanceRef = useRef(appearance);
  const systemDarkRef = useRef(systemDark);
  const themeRef = useRef(theme);
  const themeTimerRef = useRef(0);
  appearanceRef.current = appearance;
  systemDarkRef.current = systemDark;
  themeRef.current = theme;

  useEffect(() => {
    let mq;
    try { mq = window.matchMedia('(prefers-color-scheme: dark)'); } catch { return undefined; }
    const onChange = (e) => setSystemDark(Boolean(e.matches));
    mq.addEventListener?.('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, []);
  useEffect(() => { setWebgl2(detectWebGL2()); }, []);
  useEffect(() => () => { if (themeTimerRef.current) clearTimeout(themeTimerRef.current); }, []);

  // 系统外观变化：未在等镜片滑动时直接跟随；正在等时由定时器统一落到最新目标。
  useEffect(() => {
    if (appearance !== 'system' || themeTimerRef.current) return;
    const next = resolveTheme('system', systemDark);
    if (next !== themeRef.current) {
      themeRef.current = next;
      setThemeState(next);
    }
  }, [systemDark, appearance]);

  const surface = resolveSurface({ reducedTransparency, webgl2 });
  const glassSurface = resolveGlassSurface(theme);

  useEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = theme;
    root.dataset.surface = surface;
    root.style.colorScheme = theme;
  }, [theme, surface]);

  const value = useMemo(() => ({
    appearance,
    theme,
    surface,
    glassSurface,
    reducedTransparency,
    webgl2,
    setAppearance(v) {
      let next = normalizeAppearance(v);
      try { next = writeStoredAppearance(localStorage, next); } catch { /* 忽略 */ }
      setAppearanceState(next);
      appearanceRef.current = next;
      if (themeTimerRef.current) { clearTimeout(themeTimerRef.current); themeTimerRef.current = 0; }
      const nextTheme = resolveTheme(next, systemDarkRef.current);
      if (nextTheme === themeRef.current) return;
      const apply = () => {
        const latest = resolveTheme(appearanceRef.current, systemDarkRef.current);
        if (latest !== themeRef.current) {
          themeRef.current = latest;
          setThemeState(latest);
        }
      };
      // flat 模式没有官方镜片，不需要为镜片滑动等 380ms（D-915 残余）。
      if (!themeMotionEnabled() || surface !== 'glass') { apply(); return; }
      themeTimerRef.current = window.setTimeout(() => {
        themeTimerRef.current = 0;
        apply();
      }, THEME_SWITCH_DELAY_MS);
    },
    setReducedTransparency(v) {
      let next = Boolean(v);
      try { next = writeStoredReducedTransparency(localStorage, next); } catch { /* 忽略 */ }
      setReducedState(next);
    },
  }), [appearance, theme, surface, glassSurface, reducedTransparency, webgl2]);

  return (
    <AppearanceContext.Provider value={value}>
      <GlassSurfaceProvider surface={glassSurface}>
        {surface === 'glass' && <GlassStyles />}
        {children}
      </GlassSurfaceProvider>
    </AppearanceContext.Provider>
  );
}

export function useAppearance() {
  const ctx = useContext(AppearanceContext);
  if (!ctx) throw new Error('useAppearance 必须在 AppearanceProvider 内使用');
  return ctx;
}
