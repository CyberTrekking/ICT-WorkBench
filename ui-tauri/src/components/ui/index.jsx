import { Children, cloneElement, createContext, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useAppearance } from '../../appearance/AppearanceProvider';
import { GlassButton } from '../liquid-glass/glass-button';
import { GlassCard } from '../liquid-glass/glass-card';
import { GlassTabs } from '../liquid-glass/glass-tabs';
import { GlassInput } from '../liquid-glass/glass-input';
import { GlassSelect } from '../liquid-glass/glass-select';
import { GlassDialog, GlassDialogContent, GlassDialogTitle } from '../liquid-glass/glass-dialog';
import { GlassButtonGroup, GlassButtonGroupItem } from '../liquid-glass/glass-button-group';
import { Switch } from '../liquid-glass/controls/Switch';
import { Checkbox } from '../liquid-glass/controls/Checkbox';
import {
  GlassMenu, GlassMenuContent, GlassMenuRadioGroup, GlassMenuRadioItem, GlassMenuTrigger,
} from '../liquid-glass/glass-menu';

function stripLegacy(className = '') {
  return className.replace(/\blg-btn\b/g, '').replace(/\s+/g, ' ').trim();
}
const SIZE = { sm: 'sm', md: 'md', lg: 'lg' };

// flat：非高亮控件可跳过官方玻璃层，使用原生扁平按钮（用于滚动容器内表头控件，避免滚动时玻璃层逐帧重绘）。
export function UIButton({ primary, sm, size, disabled, onClick, children, title, className = '', type = 'button', material, asChild = false, flat = false, ...rest }) {
  const { surface } = useAppearance();
  const sz = size || (sm === false ? 'md' : 'sm');
  const mat = material || (primary ? 'tinted' : 'clear');
  if (surface === 'glass' && !flat) {
    const isExport = /(^|\s)top-export(\s|$)/.test(className);
    const glassMat = isExport && !disabled ? 'tinted' : mat;
    let extra = '';
    if (glassMat === 'tinted' && !/(^|\s)!?bg-/.test(className)) extra += 'bg-[var(--app-accent)]! text-[var(--app-accent-contrast)]! ';
    if (isExport && !disabled) extra += 'bg-[var(--app-accent)]! text-[var(--app-accent-contrast)]! ';
    if (/link-danger/.test(className)) extra += 'text-[var(--app-red)]! ';
    if (/accent-link/.test(className)) extra += 'text-[var(--app-accent)]! ';
    return (
      <GlassButton type={type} size={SIZE[sz] || 'sm'} material={glassMat} disabled={disabled} onClick={onClick} title={title} asChild={asChild}
        className={`${extra}${primary ? 'primary ' : ''}${stripLegacy(className)}`} {...rest}>{children}</GlassButton>
    );
  }
  const cls = `ui-btn ui-btn-${SIZE[sz] || 'sm'} ui-btn-${mat} ${primary ? 'primary' : ''} ${stripLegacy(className)}`;
  if (asChild && Children.count(children) === 1) {
    const child = Children.only(children);
    return cloneElement(child, { ...rest, className: `${cls} ${child.props.className || ''}`.trim() });
  }
  return (
    <button type={type} disabled={disabled} onClick={onClick} title={title} className={cls} {...rest}>{children}</button>
  );
}

export function UIButtonGroup({ children, className = '', ...rest }) {
  return <div role="group" className={`ui-btn-group ${className}`} {...rest}>{children}</div>;
}

/** 侧栏一级导航（flat）：glass 模式一级菜单改用官方 GlassTabs 竖向排列，这里只渲染 flat 原生按钮，滑动指示器由外层统一测量定位。 */
export function UINavGroup({ children, orientation = 'vertical', className = '', 'aria-label': ariaLabel, ...rest }) {
  return (
    <div role="group" aria-label={ariaLabel} aria-orientation={orientation} className={`ui-nav-group ui-nav-group-flat ${className}`} {...rest}>
      {children}
    </div>
  );
}

export function UINavItem({ active = false, className = '', children, ...rest }) {
  const activeClass = active ? 'active' : '';
  const cls = `ui-nav-item ${activeClass} ${className}`.trim();
  return <button type="button" className={`${cls} side-nav-btn side-item`} {...rest}>{children}</button>;
}

export function UITabs({ options, value, onValueChange, size = 'sm', orientation = 'horizontal', highlightClassName, className = '', 'aria-label': ariaLabel, children }) {
  const { surface } = useAppearance();
  const items = options || Children.toArray(children).map((c) => ({ value: c.props.value, label: c.props.children }));
  if (surface === 'glass') {
    return <GlassTabs aria-label={ariaLabel} value={value} onValueChange={onValueChange} size={SIZE[size] || 'sm'} orientation={orientation} highlightClassName={highlightClassName} className={className} options={items} />;
  }
  return (
    <div role="radiogroup" aria-label={ariaLabel} aria-orientation={orientation} className={`ui-tabs ui-tabs-${SIZE[size] || 'sm'} ${orientation === 'vertical' ? 'ui-tabs-vertical' : ''} ${className}`}>
      {items.map((o) => (
        <button key={o.value} type="button" role="radio" aria-checked={value === o.value}
          className={`ui-tab ${value === o.value ? 'is-active' : ''}`} onClick={() => onValueChange?.(o.value)}>{o.label}</button>
      ))}
    </div>
  );
}

export function UISwitch({ checked, onChange, size = 'sm', label = '', className = '', ...rest }) {
  const { surface } = useAppearance();
  if (surface === 'glass') return <Switch checked={checked} onChange={onChange} size={SIZE[size] || 'sm'} label={label} className={className} {...rest} />;
  return (
    <input type="checkbox" role="switch" aria-checked={Boolean(checked)} checked={Boolean(checked)}
      onChange={(e) => onChange?.(e.target.checked)} className={`ui-switch ${className}`} {...rest} />
  );
}

export function UICheckbox({ checked, onChange, size = 'sm', label = '', className = '', ...rest }) {
  const { surface } = useAppearance();
  if (surface === 'glass') return <Checkbox checked={checked} onChange={onChange} size={SIZE[size] || 'sm'} label={label} className={className} {...rest} />;
  return (
    <input type="checkbox" checked={Boolean(checked)} onChange={(e) => onChange?.(e.target.checked)}
      className={`ui-checkbox ${className}`} aria-label={rest['aria-label']} {...rest} />
  );
}

export function UIInput({ value, defaultValue, onChange, onValueChange, className = '', clearable = false, size = 'sm', ...rest }) {
  const { surface } = useAppearance();
  const sz = SIZE[size] || 'sm';
  if (surface === 'glass') {
    return (
      <GlassInput size={sz} material="clear" clearable={clearable} value={value} defaultValue={defaultValue}
        inputClassName={/\b(tiny|qty-stepper|stepper)/.test(className) ? 'text-center' : ''}
        onValueChange={(v, d) => { onValueChange?.(v, d); onChange?.({ target: { value: v }, currentTarget: { value: v } }); }}
        className={`ui-input-glass ${className}`} {...rest} />
    );
  }
  return (
    <input value={value} defaultValue={defaultValue} className={`ui-input ui-input-${sz} ${className}`}
      onChange={(e) => { onValueChange?.(e.target.value, e); onChange?.(e); }} {...rest} />
  );
}

export function UISelect({ value, onChange, options = [], ariaLabel, className = '', ...rest }) {
  const { surface } = useAppearance();
  if (surface === 'glass') {
    return (
      <GlassSelect label={<span className="sr-only">{ariaLabel || ''}</span>} value={value ?? ''}
        onValueChange={(v) => onChange?.({ target: { value: v ?? '' }, currentTarget: { value: v ?? '' } })}
        options={options} className={`ui-select-glass ${className}`} {...rest} />
    );
  }
  return (
    <select aria-label={ariaLabel} className={`ui-select ${className}`} value={value ?? ''}
      onChange={(e) => onChange?.(e)} {...rest}>
      {options.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
    </select>
  );
}

const DialogCtx = createContext(null);
const FOCUSABLE = 'button:not([disabled]),[href],input:not([disabled]),select:not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex="-1"])';
export function UIDialog({ open, onOpenChange, children }) {
  const { surface } = useAppearance();
  const ctx = useMemo(() => ({ onOpenChange }), [onOpenChange]);
  if (surface === 'glass') return <GlassDialog open={open} onOpenChange={onOpenChange}>{children}</GlassDialog>;
  if (!open) return null;
  return (
    <DialogCtx.Provider value={ctx}>
      <div className="ui-dialog-backdrop" onMouseDown={(e) => { if (e.target === e.currentTarget) onOpenChange?.(false); }}>{children}</div>
    </DialogCtx.Provider>
  );
}
export function UIDialogContent({ children, className = '', ...rest }) {
  const { surface } = useAppearance();
  const ctx = useContext(DialogCtx);
  const ctxRef = useRef(ctx);
  const ref = useRef(null);
  // 只同步最新回调，不触发焦点 effect 重跑：父组件每次输入都会重渲染并生成新的 onOpenChange，
  // 若把 ctx 放进依赖，会在输入时反复把焦点抢回弹窗首项。
  useEffect(() => { ctxRef.current = ctx; });
  useEffect(() => {
    if (surface !== 'flat' || !ctxRef.current || !ref.current) return undefined;
    const node = ref.current;
    const previous = document.activeElement;
    const focusables = () => [...node.querySelectorAll(FOCUSABLE)].filter((el) => el.offsetParent !== null);
    (focusables()[0] || node).focus({ preventScroll: true });
    const onKey = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); ctxRef.current?.onOpenChange?.(false); return; }
      if (e.key !== 'Tab') return;
      const list = focusables();
      if (!list.length) { e.preventDefault(); node.focus(); return; }
      const first = list[0];
      const last = list[list.length - 1];
      if (e.shiftKey && (document.activeElement === first || document.activeElement === node)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    };
    node.addEventListener('keydown', onKey);
    return () => {
      node.removeEventListener('keydown', onKey);
      if (previous && typeof previous.focus === 'function') previous.focus({ preventScroll: true });
    };
  }, [surface]);
  if (surface === 'glass') return <GlassDialogContent className={className} {...rest}>{children}</GlassDialogContent>;
  return (
    <div ref={ref} tabIndex={-1} role="dialog" aria-modal="true" className={`ui-dialog ${className}`} onMouseDown={(e) => e.stopPropagation()}
      aria-label={rest['aria-label']} {...rest}>{children}</div>
  );
}
export function UIDialogTitle({ children, className = '', ...rest }) {
  const { surface } = useAppearance();
  if (surface === 'glass') return <GlassDialogTitle className={className} {...rest}>{children}</GlassDialogTitle>;
  return <h2 className={`ui-dialog-title ${className}`} {...rest}>{children}</h2>;
}

/** 菜单触发器与单选菜单：glass 用官方 GlassMenu，flat 用原生可关闭菜单；两模式共用同一 aria 与尺寸口径。flat 可在玻璃模式下强制使用原生菜单（表头内非高亮控件）。 */
export function UIMenu({ label, value, options, onChange, triggerContent, menuClassName = '', groupClassName = '', triggerClassName = 'text-[var(--app-label-secondary)]! font-medium!', ariaLabel = `切换${label}来源`, menuAriaLabel = `${label}来源`, size = 'sm', flat = false }) {
  const { surface } = useAppearance();
  if (surface === 'glass' && !flat) {
    return (
      <GlassMenu>
        <GlassButtonGroup size={size} aria-label={`${label}选择`} className={groupClassName}>
          <GlassMenuTrigger asChild>
            <GlassButtonGroupItem className={`ui-menu-trigger ${triggerClassName}`} aria-label={ariaLabel} title={ariaLabel}>{triggerContent}</GlassButtonGroupItem>
          </GlassMenuTrigger>
        </GlassButtonGroup>
        <GlassMenuContent side="bottom" align="start" sideOffset={4} aria-label={menuAriaLabel} className={`ui-menu-content w-[164px] min-w-0 rounded-xl p-1 text-[11px] ${menuClassName}`}>
          <GlassMenuRadioGroup value={value} onValueChange={(v) => onChange?.(v)}>
            {options.map((o) => (
              <GlassMenuRadioItem key={o.id} value={o.id} className="rounded-lg px-2 text-[11px]">{o.label}</GlassMenuRadioItem>
            ))}
          </GlassMenuRadioGroup>
        </GlassMenuContent>
      </GlassMenu>
    );
  }
  return <FlatPriceMenu label={label} value={value} options={options} onChange={onChange} triggerContent={triggerContent} menuClassName={menuClassName} triggerClassName={triggerClassName} ariaLabel={ariaLabel} menuAriaLabel={menuAriaLabel} />;
}
function FlatPriceMenu({ label, value, options, onChange, triggerContent, menuClassName, triggerClassName, ariaLabel, menuAriaLabel }) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState(null);
  const btnRef = useRef(null);
  const menuRef = useRef(null);
  useEffect(() => {
    if (!open) return undefined;
    const onDown = (e) => { if (btnRef.current?.contains(e.target) || menuRef.current?.contains(e.target)) return; setOpen(false); };
    const onKey = (e) => { if (e.key === 'Escape') { setOpen(false); btnRef.current?.focus(); } };
    const onScroll = () => setOpen(false);
    document.addEventListener('mousedown', onDown, true);
    document.addEventListener('keydown', onKey);
    document.addEventListener('scroll', onScroll, true);
    window.addEventListener('resize', onScroll);
    return () => {
      document.removeEventListener('mousedown', onDown, true);
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('scroll', onScroll, true);
      window.removeEventListener('resize', onScroll);
    };
  }, [open]);
  function toggle(e) {
    e.preventDefault(); e.stopPropagation();
    if (!open && btnRef.current) {
      const r = btnRef.current.getBoundingClientRect();
      setPos({ left: Math.max(8, Math.min(r.left, window.innerWidth - 180)), top: r.bottom + 4 });
    }
    setOpen((v) => !v);
  }
  return (
    <>
      <button type="button" ref={btnRef} className={`price-head ${triggerClassName} ${open ? 'open' : ''}`} aria-label={ariaLabel} aria-haspopup="menu" aria-expanded={open} title={ariaLabel} onClick={toggle}>
        {triggerContent}
      </button>
      {open && pos && createPortal(
        <div ref={menuRef} className={`price-menu ${menuClassName}`} role="menu" aria-label={menuAriaLabel} style={{ left: pos.left, top: pos.top }}>
          {options.map((src) => (
            <button key={src.id} type="button" role="menuitemradio" aria-checked={value === src.id} className={`price-menu-item ${value === src.id ? 'active' : ''}`} onClick={() => { onChange(src.id); setOpen(false); }}>
              <span>{src.label}</span>{value === src.id && <span aria-hidden="true">✓</span>}
            </button>
          ))}
        </div>,
        document.body,
      )}
    </>
  );
}


/** 小内容卡片（仅用于覆盖在彩色/动态内容上，不作布局容器）。 */
export function UICard({ children, className = '', ...rest }) {
  const { surface } = useAppearance();
  if (surface === 'glass') return <GlassCard className={`ui-card ${className}`} {...rest}>{children}</GlassCard>;
  return <div className={`ui-card ui-panel ${className}`} {...rest}>{children}</div>;
}
export function UIGroup({ children, className = '', ...rest }) {
  return <div className={`ui-group ${className}`} {...rest}>{children}</div>;
}
export function UIField({ label, children, className = '' }) {
  return <label className={`ui-field ${className}`}><span>{label}</span>{children}</label>;
}
