import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {
  APPEARANCE_KEY, TRANSPARENCY_KEY, normalizeAppearance,
  readStoredAppearance, readStoredReducedTransparency,
  resolveTheme, resolveSurface, resolveGlassSurface,
  writeStoredAppearance, writeStoredReducedTransparency,
} from '../src/appearance/logic.js';

const memStorage = (init = {}) => {
  const m = new Map(Object.entries(init));
  return {
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => m.set(k, String(v)),
  };
};

test('resolveTheme: 显式浅/深色优先于系统，system 跟随系统', () => {
  assert.equal(resolveTheme('light', true), 'light');
  assert.equal(resolveTheme('dark', false), 'dark');
  assert.equal(resolveTheme('system', true), 'dark');
  assert.equal(resolveTheme('system', false), 'light');
  assert.equal(resolveTheme('bogus', true), 'dark');
});

test('resolveSurface: 减少透明度或 WebGL2 不可用均走 flat，否则 glass', () => {
  assert.equal(resolveSurface({ reducedTransparency: false, webgl2: true }), 'glass');
  assert.equal(resolveSurface({ reducedTransparency: true, webgl2: true }), 'flat');
  assert.equal(resolveSurface({ reducedTransparency: true, webgl2: false }), 'flat');
  assert.equal(resolveSurface({ reducedTransparency: false, webgl2: false }), 'flat');
});

test('resolveGlassSurface: 浅色 hybrid，深色 liquid', () => {
  assert.equal(resolveGlassSurface('light'), 'hybrid');
  assert.equal(resolveGlassSurface('dark'), 'liquid');
});

test('存储读写：外观归一化，透明度 0=减少透明度 1=玻璃', () => {
  assert.equal(normalizeAppearance('auto'), 'system');
  const s = memStorage({ [APPEARANCE_KEY]: 'dark', [TRANSPARENCY_KEY]: '0' });
  assert.equal(readStoredAppearance(s), 'dark');
  assert.equal(readStoredReducedTransparency(s), true);
  writeStoredAppearance(s, 'neon');
  writeStoredReducedTransparency(s, false);
  assert.equal(s.getItem(APPEARANCE_KEY), 'system');
  assert.equal(s.getItem(TRANSPARENCY_KEY), '1');
  assert.equal(readStoredReducedTransparency(s), false);
  assert.equal(readStoredAppearance(memStorage()), 'system');
  assert.equal(readStoredReducedTransparency(memStorage()), false);
});

test('存储异常时回退默认值，不影响启动', () => {
  const broken = { getItem() { throw new Error('denied'); }, setItem() { throw new Error('denied'); } };
  assert.equal(readStoredAppearance(broken), 'system');
  assert.equal(readStoredReducedTransparency(broken), false);
  assert.equal(writeStoredAppearance(broken, 'light'), 'light');
  assert.equal(writeStoredReducedTransparency(broken, true), true);
});

test('向后兼容：旧显示外观 key 沿用', () => {
  assert.equal(APPEARANCE_KEY, 'ictwb.display.appearance');
  assert.equal(TRANSPARENCY_KEY, 'ictwb.display.transparency');
});

test('双模式结构守卫：组件目录零改动仅由适配层引用；无页面级 if(dark) 散落', () => {
  const app = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  assert.equal(/if\s*\(\s*(?:theme|dark|isDark)\s*(?:===|!==)?\s*['"]?dark/.test(app), false);
  assert.equal(/if\s*\(\s*reducedTransparency\s*\)/.test(app), false);
  assert.equal(/GlassCard|GlassStyles/.test(app), false);
  const provider = fs.readFileSync(new URL('../src/appearance/AppearanceProvider.jsx', import.meta.url), 'utf8');
  assert.match(provider, /root\.dataset\.theme = theme/);
  assert.match(provider, /root\.dataset\.surface = surface/);
  assert.match(provider, /root\.style\.colorScheme = theme/);
  assert.match(provider, /GlassSurfaceProvider surface=\{glassSurface\}/);
  assert.match(provider, /surface === 'glass' && <GlassStyles \/>/);
});

test('主题切换动画守卫：浅↔系统/深色延迟换主题保住官方 GlassTabs 镜片滑动，减少动态效果立即切换', () => {
  const provider = fs.readFileSync(new URL('../src/appearance/AppearanceProvider.jsx', import.meta.url), 'utf8');
  // 官方 GlassLens 的 effect 依赖 [glass]，浅色 hybrid↔深色 liquid 变化会重建并跳过滑动；先让 value 变，380ms 后再改 theme
  assert.match(provider, /export const THEME_SWITCH_DELAY_MS = 380;/);
  assert.match(provider, /const nextTheme = resolveTheme\(next, systemDarkRef\.current\);/);
  assert.match(provider, /if \(nextTheme === themeRef\.current\) return;/);
  assert.match(provider, /themeTimerRef\.current = window\.setTimeout\(\(\) => \{\s*themeTimerRef\.current = 0;\s*apply\(\);/);
  assert.match(provider, /if \(!themeMotionEnabled\(\) \|\| surface !== 'glass'\) \{ apply\(\); return; \}/);
  assert.match(provider, /themeTimerRef\.current\) clearTimeout\(themeTimerRef\.current\)/);
  assert.match(provider, /document\.querySelector\('\.app\.reduce-motion'\)/);
  assert.match(provider, /resolveTheme\(appearanceRef\.current, systemDarkRef\.current\)/);
  // 减少透明度（关闭玻璃）需在重启后从 localStorage 恢复，而不是把带参函数直接交给 useState 惰性初始化
  assert.match(provider, /useState\(readReducedTransparency\)/);
  assert.equal(/useState\(readStoredReducedTransparency\)/.test(provider), false);
});

test('适配层守卫：价格菜单触发/菜单项不覆盖官方高度，两模式 aria 一致，flat 弹窗支持 Esc 与焦点环', () => {
  const ui = fs.readFileSync(new URL('../src/components/ui/index.jsx', import.meta.url), 'utf8');
  assert.equal(/GlassMenuTrigger[^>]*(h-8|h-7|h-10|h-12)|GlassMenuRadioItem[^>]*h-\d/.test(ui), false);
  assert.match(ui, /<GlassButtonGroup size=\{size\} aria-label=\{`\$\{label\}选择`\} className=\{groupClassName\}>/);
  assert.match(ui, /size = 'sm'/);
  assert.match(ui, /ui-menu-trigger \$\{triggerClassName\}/);
  assert.match(ui, /text-\[var\(--app-label-secondary\)\]! font-medium!/);
  assert.match(ui, /<GlassMenuTrigger asChild>/);
  assert.match(ui, /<GlassButtonGroupItem[^>]*aria-label=\{ariaLabel\}[^>]*title=\{ariaLabel\}/);
  assert.match(ui, /aria-label=\{menuAriaLabel\}/);
  assert.match(ui, /const FOCUSABLE =/);
  assert.match(ui, /e\.key === 'Escape'/);
  assert.match(ui, /previous\.focus\(/);
  // F1 回归守卫：焦点 effect 只能随 surface 挂载/卸载，不得依赖会随父组件重渲染变化的 ctx/onOpenChange
  assert.equal(/\}, \[surface, ctx\]\);/.test(ui), false);
  assert.match(ui, /const ctxRef = useRef\(ctx\);/);
  assert.match(ui, /ctxRef\.current = ctx/);
  assert.match(ui, /ctxRef\.current\?\.onOpenChange\?\.\(false\)/);
  assert.match(ui, /\}, \[surface\]\);/);
});

test('布局一致性守卫：基础 reset 分层、价格表头/标签页/设置页/场景横滑两模式不塌缩', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  const ui = fs.readFileSync(new URL('../src/components/ui/index.jsx', import.meta.url), 'utf8');
  const app = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  // button/input 颜色继承必须在 @layer base 内，否则压过 text-[var(--app-accent-contrast)] 导致高亮按钮文字不变白
  const baseLayer = css.match(/@layer base\s*\{[\s\S]*?\n\}/)?.[0] ?? '';
  assert.match(baseLayer, /button,\s*input,\s*select,\s*textarea\s*\{[^}]*color:\s*inherit/);
  assert.equal(/^\s*button,\s*input,\s*select,\s*textarea\s*\{\s*color:\s*inherit/m.test(css), false);
  // 表头背景/文字走语义令牌，暗色不出现白底
  assert.match(css, /\.a-table thead th\s*\{[^}]*background:\s*var\(--app-bg\)/);
  assert.equal(/\.a-table thead th\s*\{[^}]*#f7faff/.test(css), false);
  // 价格表头使用官方 GlassButtonGroup + GlassPopupAnchor，不用 CSS !important 补官方分组
  assert.equal(/\.ui-price-group/.test(css), false);
  assert.match(css, /\.specs-table thead th\s*\{[^}]*height:\s*45px[^}]*padding:\s*5px 12px/);
  // 表头价格触发器与设置页模型控件统一 32px / 13px，与「重新校验内置模型」按钮一致
  assert.match(css, /\.price-head\s*\{[^}]*height:\s*32px[^}]*font-size:\s*13px/);
  assert.match(css, /\.local-llm-panel\s*\{[^}]*flex:\s*0 1 540px/);
  assert.match(css, /\.ui-input\.llm-model\s*\{[^}]*width:\s*126px/);
  assert.match(css, /\.ui-input-glass\.llm-model\s*\{[^}]*width:\s*126px/);
  assert.match(app, /groupClassName="llm-preset-group"/);
  assert.match(app, /className="llm-url"/);
  assert.match(app, /className="llm-model"/);
  const llmRow = app.match(/<div className="llm-row">[\s\S]*?<\/datalist>[\s\S]*?<\/div>/)?.[0] ?? '';
  assert.equal(/size="lg"/.test(llmRow), false);
  // 模型校验行置底对齐：两列等高、头部在上、控件行贴底；校验提示移到卡片外，避免出现后把按钮顶离底边
  assert.match(css, /\.model-check-card\s*\{[^}]*align-items:\s*stretch/);
  assert.match(css, /\.mc-left\s*\{[^}]*justify-content:\s*space-between/);
  assert.match(css, /\.local-llm-panel\s*\{[^}]*justify-content:\s*space-between/);
  assert.match(css, /\.llm-row\s*\{[^}]*align-items:\s*flex-end/);
  // 标题行置底对齐：左标题行与右侧含 22px 开关的 llm-head 同高并垂直居中，两边标题底部齐平
  assert.match(css, /\.mc-head-row\s*\{[^}]*align-items:\s*center[^}]*min-height:\s*22px/);
  // 规则与案例表「采纳反馈 + 操作」合为一列：表头与两个按钮一起水平居中
  assert.match(app, /grid-table case-grid[\s\S]*?--cols': '56px[^']*132px 100px 110px 132px'[\s\S]*?<span>通道 \/ 校验结果<\/span><span>使用级别<\/span><span>置信度 \/ 来源<\/span><span className="center">操作<\/span>/);
  assert.equal(/<span>客观校验结果<\/span>/.test(app), false);
  assert.match(app, /<span className="case-channel"><span className={`channel-pill \$\{chClass\}`}>\{chLabel\}<\/span><span className="verify-result">\{chLabel\.startsWith\('A'\) \? '通过' : '—'\}<\/span><\/span>/);
  assert.match(app, /<span className="case-actions">[\s\S]*adoptCase[\s\S]*deleteCaseRow/);
  assert.match(css, /\.gt-head > \.center\s*\{[^}]*text-align:\s*center/);
  assert.match(css, /\.case-grid \.gt-row > span\.case-actions\s*\{[^}]*justify-content:\s*center[^}]*overflow:\s*visible/);
  assert.match(css, /\.case-channel\s*\{[^}]*display:\s*inline-flex[^}]*align-items:\s*center/);
  // 操作列 132px 要容得下两个 60px 按钮 + 6px 间距（126px），不得溢出裁切
  const caseCols = app.match(/grid-table case-grid[\s\S]*?--cols': '([^']+)'/)?.[1] ?? '';
  const caseColWidths = caseCols.split(/\s+(?![^(]*\))/).map((v) => parseFloat(v));
  assert.ok(caseColWidths[caseColWidths.length - 1] >= 132);
  // 严格校验行内复选框、标题与「默认：开启」垂直居中对齐；蓝色按钮仍自身贴底
  assert.match(css, /\.mc-strict-row\s*\{[^}]*align-items:\s*center/);
  assert.match(css, /\.mc-strict-row \.mc-validate-btn\s*\{[^}]*align-self:\s*flex-end/);
  assert.match(css, /\.mc-strict-row \.check-line > span\s*\{[^}]*padding-top:\s*0/);
  // 合并列两个操作按钮同盒模型：采纳与删除都用默认 sm 尺寸，无单独 padding 覆盖
  assert.match(app, /<Btn sm primary className="case-act-btn" onClick=\{\(\) => adoptCase\(c\.case_id\)\}>采纳<\/Btn>/);
  assert.match(app, /<Btn className="case-act-btn text-btn link-danger" onClick=\{\(\) => deleteCaseRow\(c\.case_id\)\}>删除<\/Btn>/);
  assert.match(css, /\.case-actions \.case-act-btn\s*\{[^}]*min-width:\s*60px[^}]*font-size:\s*13px[^}]*font-weight:\s*600/);
  assert.equal(/adopt-btn/.test(app), false);
  assert.equal(/\.adopt-btn\b/.test(css), false);
  // 开关/复选框包裹层用 inline-flex 去掉行内基线留白，确保 22px 行高与文字中心对齐
  assert.match(css, /\.lg-switch\s*\{[^}]*display:\s*inline-flex[^}]*align-items:\s*center/);
  assert.match(css, /\.lg-checkbox\s*\{[^}]*display:\s*inline-flex[^}]*align-items:\s*center/);
  assert.match(app, /className="mc-strict-row"[\s\S]*className="llm-row"/);
  const mcClose = app.indexOf('data-ui="UI-S09"');
  const validateAt = app.indexOf('{validateMessage && <div className="validate-msg">');
  const cardCloseAt = app.indexOf('className="ext-section"');
  assert.ok(validateAt > mcClose && validateAt < cardCloseAt);
  // 弹窗说明文字深色模式走语义浅色，不再用硬编码深灰
  assert.match(css, /\.step-line\s*\{[^}]*color:\s*var\(--app-label-secondary\)/);
  assert.equal(/\.step-line\s*\{[^}]*#344054/.test(css), false);
  assert.match(css, /\.step-key\s*\{[^}]*color:\s*var\(--app-accent\)/);
  // 结果档位卡成本价换行不溢出
  assert.match(app, /className="tier-card-content"/);
  assert.match(css, /\.tier-card-content\s*\{[^}]*flex-direction:\s*column/);
  // 行内编辑区与行操作图标使用 Apple 语义令牌
  assert.match(css, /\.edit-panel\s*\{[^}]*background:\s*var\(--app-panel\)[^}]*border:\s*1px solid var\(--app-separator\)/);
  assert.match(css, /\.edit-case\s*\{[^}]*color:\s*var\(--app-label\)/);
  assert.equal(/\.edit-case\.disabled\s*\{[^}]*opacity:/.test(css), false);
  assert.match(css, /\.row-icon\s*\{[^}]*background:\s*var\(--app-fill\)[^}]*color:\s*var\(--app-label\)/);
  // 取消玻璃后 flat 控件尺寸对齐官方 sm/md/lg
  assert.match(css, /\.ui-btn-sm\s*\{[^}]*height:\s*32px/);
  assert.match(css, /\.ui-btn-md\s*\{[^}]*height:\s*40px/);
  assert.match(css, /\.ui-btn-lg\s*\{[^}]*height:\s*48px/);
  // 设置页与侧栏/顶栏同边距、不额外限宽
  assert.match(css, /\.settings-page\s*\{[^}]*padding:\s*0\s+12px\s+12px/);
  assert.equal(/\.settings-card\s*\{[^}]*max-width:\s*1080px/.test(css), false);
  // 外观分段控件：从左到右浅色模式 / 跟随系统 / 深色模式，宽度随内容不再右侧留大空档
  assert.match(app, /options=\{\[\{ value: 'light', label: '浅色模式' \}, \{ value: 'system', label: '跟随系统' \}, \{ value: 'dark', label: '深色模式' \}\]\}/);
  assert.match(css, /\.seg-glass\s*\{[^}]*width:\s*auto/);
  assert.equal(/\.seg-glass\s*\{[^}]*width:\s*220px/.test(css), false);
  // 完善需求场景选项单行横向滚动
  assert.match(css, /\.qopts\s*\{[^}]*flex-wrap:\s*nowrap[^}]*overflow-x:\s*auto/);
  // 4px 内边距 + 负外边距：保住场景选项焦点环上缘/左缘不被滚动容器裁掉，内容位置不变
  assert.match(css, /\.qopts\s*\{[^}]*padding:\s*4px[^}]*margin:\s*-4px/);
  assert.match(css, /\.qopts\s*>\s*\*\s*\{[^}]*flex:\s*0\s+0\s+auto/);
  assert.match(app, /className=\{`lg-btn qopt/);
  // glass top-export 启用时走 tinted 且用 important 覆盖官方 clear 文字/背景
  assert.match(ui, /const glassMat = isExport && !disabled \? 'tinted' : mat;/);
  assert.match(ui, /bg-\[var\(--app-accent\)\]! text-\[var\(--app-accent-contrast\)\]!/);
  // 输入框尺寸档位供对齐 48px 下拉/对话框
  assert.match(ui, /size = 'sm'/);
  assert.match(ui, /ui-input-\$\{sz\}/);
  assert.match(ui, /const SIZE = \{ sm: 'sm', md: 'md', lg: 'lg' \}/);
  // 官网数据源说明精简：保留抓取用途与仅存本机提示，删去接口后缀细节、不写入发布物与括号补充
  assert.match(app, /官网补参时按此配置抓取当前型号参数；会自动识别完整网址，官网网址与补参地址仅存本机。环境变量配置项：/);
  assert.equal(/结尾斜杠与接口后缀/.test(app), false);
  assert.equal(/不写入代码与发布物/.test(app), false);
  assert.equal(/使用上方本机保存值/.test(app), false);
  // 官网数据源保存行：按钮与说明文字垂直居中对齐
  assert.match(css, /\.source-row\.save-row\s*\{[^}]*align-items:\s*center/);
  // 外部 CLI 按钮文案切换时按文案重建，避免官方玻璃按钮淡入首帧造成「更新/登录」空白；登录与退出合并为同一按钮
  assert.match(app, /const actLabel = /);
  assert.match(app, /key=\{`\$\{p\.id\}-\$\{actLabel\}`\}/);
  assert.match(app, /key=\{`\$\{p\.id\}-auth-\$\{st\.loggedIn \? 'out' : 'in'\}`\}/);
  assert.match(app, /primary=\{Boolean\(st\.installed && !st\.loggedIn\)\} disabled=\{!st\.installed\} onClick=\{\(\) => \(st\.loggedIn \? externalCliLogout\(p\.id\) : externalCliLogin\(p\.id\)\)\}>\{st\.loggedIn \? '退出' : '登录'\}<\/Btn>/);
  assert.equal(/-login-\$\{st\.loggedIn/.test(app), false);
});

test('侧栏导航守卫：四个一级菜单 glass 用官方竖向 GlassTabs+蓝色高亮、flat 滑动指示器与折叠/设置态', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  const ui = fs.readFileSync(new URL('../src/components/ui/index.jsx', import.meta.url), 'utf8');
  const app = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  const lib = fs.readFileSync(new URL('../src/lib/workbench.js', import.meta.url), 'utf8');
  const contract = fs.readFileSync(new URL('../../contracts/ui-contract.yaml', import.meta.url), 'utf8');
  // 导航常量：出方案 / 型号规格 / 替代图谱 / 规则经验；取消资料库一级菜单与二级子菜单
  assert.match(lib, /export const NAV_ITEMS = \[\s*\{ id: 'plan', label: '出方案', icon: 'plan' \},\s*\{ id: 'specs', label: '型号规格', icon: 'cube' \},\s*\{ id: 'subs', label: '替代图谱', icon: 'refresh' \},\s*\{ id: 'cases', label: '规则经验', icon: 'doc' \},\s*\];/);
  assert.match(lib, /export const LIBRARY_TABS = \['specs', 'subs', 'cases'\];/);
  assert.equal(/资料库/.test(lib), false);
  assert.equal(/LIBRARY_VIEWS/.test(app), false);
  assert.equal(/libraryView|libraryGroupOpen|libFlyout|secondaryNavRef|subIndicator|side-subs|side-flyout|nav-caret/.test(app), false);
  assert.equal(/side-subs|side-flyout|side-sub\b|nav-caret|lib-page-title/.test(css), false);
  // 适配层：UITabs glass 分支透传 orientation/highlightClassName 给官方 GlassTabs；UINavGroup/UINavItem 仅保留 flat 原生按钮
  assert.match(ui, /export function UINavGroup\(/);
  assert.match(ui, /export function UINavItem\(/);
  const navUi = ui.slice(ui.indexOf('export function UINavGroup'), ui.indexOf('export function UITabs'));
  assert.equal(/GlassButton|GlassButtonGroup|GlassTabs/.test(navUi), false);
  assert.match(navUi, /<button type="button" className=\{`\$\{cls\} side-nav-btn side-item`\}/);
  assert.match(ui, /<GlassTabs aria-label=\{ariaLabel\} value=\{value\} onValueChange=\{onValueChange\} size=\{SIZE\[size\] \|\| 'sm'\} orientation=\{orientation\} highlightClassName=\{highlightClassName\} className=\{className\} options=\{items\} \/>/);
  // App 侧栏：glass 用竖向官方 GlassTabs（蓝色高亮镜头 + 官方原生动效）；flat 用原生 UINavGroup/UINavItem 并保留自绘滑动指示器
  assert.match(app, /\{surface === 'glass' \? \(\s*<UITabs\s*aria-label="一级导航项"\s*className="ui-nav-tabs"\s*orientation="vertical"\s*size=\{collapsed \? 'md' : 'lg'\}\s*highlightClassName="bg-\[var\(--app-accent\)\]!"\s*value=\{tab === 'settings' \? null : tab\}\s*onValueChange=\{switchTab\}/);
  assert.match(app, /options=\{NAV_ITEMS\.map\(\(item\) => \(\{\s*value: item\.id,\s*label: collapsed \? '' : item\.label,\s*icon: <Icon name=\{item\.icon\} size=\{20\} \/>,\s*'aria-label': item\.label,/);
  assert.match(app, /<UINavGroup orientation="vertical" aria-label="一级导航项">/);
  assert.match(app, /<UINavItem key=\{item\.id\} active=\{tab === item\.id\} data-nav-key=\{item\.id\} onClick=\{\(\) => switchTab\(item\.id\)\} aria-current=\{tab === item\.id \? 'page' : undefined\} aria-label=\{item\.label\} title=\{item\.label\}>/);
  assert.match(app, /if \(!host \|\| surface !== 'flat'\)/);
  assert.match(app, /\{surface === 'flat' && \(\s*<span className="side-indicator primary-indicator" aria-hidden="true" data-active=\{tab === 'settings' \? 'none' : tab\}/);
  assert.match(app, /const target = tab === 'settings' \? null : host\.querySelector\(`\[data-nav-key="\$\{tab\}"\]`\)/);
  assert.match(app, /transform: `translate3d\(\$\{navIndicator\.x\}px, \$\{navIndicator\.y\}px, 0\)`, width: navIndicator\.width, height: navIndicator\.height, opacity: navIndicator\.opacity/);
  assert.match(app, /new ResizeObserver\(measure\)/);
  assert.equal(/surface === 'glass'[^\n]*side-indicator primary-indicator/.test(app), false);
  // 页面标题与名称已改：型号规格 / 替代图谱 / 规则经验；资料库不再作为页面标题或导航
  assert.match(app, /<div className="pq-title">型号规格<\/div>/);
  assert.match(app, /<div className="pq-title">替代图谱<\/div>/);
  assert.match(app, /<div className="pq-title">规则经验<\/div>/);
  assert.equal(/型号规格与报价|替代兼容图谱|规则与案例|资料库/.test(app), false);
  const contractPages = (contract.match(/^    page: .*$/gm) || []).join('\n');
  assert.equal(/型号规格与报价|替代兼容图谱|规则与案例|资料库/.test(contractPages), false);
  assert.match(contractPages, /page: 型号规格/);
  assert.match(contractPages, /page: 替代图谱/);
  assert.match(contractPages, /page: 规则经验/);
  assert.match(contract, /GlassTabs 竖向排列（orientation=vertical[^\n]*蓝色高亮/);
  // 快捷键 1-5 对应五个入口
  assert.match(app, /ev\.key === '1'[^\n]*switchTab\('plan'\)/);
  assert.match(app, /ev\.key === '2'[^\n]*switchTab\('specs'\)/);
  assert.match(app, /ev\.key === '3'[^\n]*switchTab\('subs'\)/);
  assert.match(app, /ev\.key === '4'[^\n]*switchTab\('cases'\)/);
  assert.match(app, /ev\.key === '5'[^\n]*switchTab\('settings'\)/);
  // 齿轮保留静态选中态
  assert.match(app, /`side-nav-btn gear-btn \$\{tab === 'settings' \? 'active' : ''\}`/);
  // 指示器视觉：绝对定位覆盖层、不挡点击、transform/width/height 过渡；不手写 backdrop-filter
  assert.match(css, /\.side-indicator\s*\{[^}]*position:\s*absolute[^}]*border-radius:\s*999px[^}]*pointer-events:\s*none/);
  assert.match(css, /\.side-indicator\s*\{[^}]*transition:\s*transform 0\.28s[^}]*width 0\.28s[^}]*height 0\.28s[^}]*opacity 0\.18s/);
  const navCss = css.match(/\/\* 导航：玻璃模式一级菜单为官方 GlassTabs[\s\S]*?\.side-indicator\s*\{[^}]*\}/)?.[0] ?? '';
  assert.ok(navCss.length > 0);
  assert.equal(/backdrop-filter|backdrop-blur|filter:\s*blur/.test(navCss), false);
  // 玻璃竖向标签：满宽、行高 40、15px、蓝色高亮镜头与选中白字；flat 组与折叠尺寸
  assert.match(app, /size=\{collapsed \? 'md' : 'lg'\}/);
  assert.match(app, /host\.querySelectorAll\('\.ui-nav-tabs > button'\)\.forEach\(\(btn, i\) => \{[\s\S]*?btn\.setAttribute\('title', item\.label\)/);
  assert.match(css, /\.ui-nav-tabs\s*\{[^}]*width:\s*100%/);
  assert.match(css, /\.ui-nav-tabs > button\s*\{[^}]*width:\s*100%[^}]*font-size:\s*15px/);
  assert.match(css, /\.ui-nav-tabs > button svg\s*\{[^}]*width:\s*20px[^}]*height:\s*20px/);
  assert.match(css, /\.ui-nav-tabs:not\(\[data-glass-traveling\]\) > button\[aria-checked="true"\][^{]*\{[^}]*color:\s*var\(--app-accent-contrast\)/);
  assert.match(css, /\.side-primary\.is-collapsed \.ui-nav-tabs > button\s*\{[^}]*padding:\s*0[^}]*gap:\s*0[^}]*justify-content:\s*center/);
  assert.match(css, /\.ui-nav-group\s*\{[^}]*gap:\s*4px/);
  assert.match(css, /\.side-primary \.ui-nav-item\s*\{[^}]*font-size:\s*15px/);
  assert.match(css, /\.side-primary \.ui-nav-item\.active\s*\{[^}]*font-weight:\s*600/);
  assert.equal(/\.side-primary \.ui-nav-item\.active\s*\{[^}]*background:\s*transparent/.test(css), false);
  // 三个提升为一级的页面标题不贴顶部边框（资料库标题取消后补回 16px 顶部内边距）
  assert.match(css, /\.pq-header\s*\{[^}]*padding:\s*16px 18px 12px/);
  assert.match(css, /\.ui-nav-group-flat \.ui-nav-item\s*\{[^}]*min-height:\s*40px/);
  assert.match(css, /\.side-primary\.is-collapsed \.ui-nav-group-flat \.ui-nav-item\s*\{[^}]*min-height:\s*32px/);
  // 折叠态侧栏 62px、左右 2px 内边距
  assert.match(app, /style=\{\{ width: collapsed \? 62 : sidebarWidth \}\}/);
  assert.match(css, /\.sidebar\.collapsed\s*\{\s*padding:\s*16px 2px 10px/);
});


test('完善需求网络卡布局守卫：开放区域并入外层容器、摄像头个数输入靠右对齐下方步进器', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  const app = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  // 室内/室外开放区域不再单独套内框，与上下行同在 net-card 容器内
  assert.equal(/zone-panel/.test(app), false);
  assert.equal(/\.zone-panel\b/.test(css), false);
  assert.equal(/className="zone-cols"/g.test(app) === true, true);
  assert.equal((app.match(/className="zone-cols"/g) || []).length, 2);
  // 左右两列字段全部 justify-between，控件统一靠列右对齐
  assert.match(app, /<div className="inline-field flex1 between"><span>有线点位<\/span><GInput/);
  assert.match(app, /<div className="inline-field flex1 between"><span>总终端数<\/span><GInput/);
  assert.match(app, /<div className="inline-field flex1 between"><span>摄像头个数<\/span><GInput/);
  assert.match(app, /<div className="inline-field flex1 between"><span>单间数<\/span><NumStepper/);
  assert.match(css, /\.inline-field\.between\s*\{[^}]*justify-content:\s*space-between/);
});

test('改型号输入框与框式板卡步进器布局守卫：输入框占满剩余宽度且单行、步进器并入板卡长条框', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  assert.match(css, /\.edit-row\s*\{[^}]*display:\s*flex[^}]*align-items:\s*center[^}]*gap:\s*6px[^}]*min-width:\s*0/);
  assert.equal(/\.edit-row\s*\{[^}]*flex-wrap:\s*wrap/.test(css), false);
  assert.equal(/\.edit-row \.ac-wrap\s*\{[^}]*flex:\s*1 1 100%/.test(css), false);
  assert.match(css, /\.edit-row \.ac-wrap\s*\{[^}]*flex:\s*1 1 auto/);
  assert.match(css, /\.edit-row \.ac-wrap > \.ui-input, \.edit-row \.ac-wrap > \.ui-input-glass\s*\{[^}]*width:\s*100%[^}]*max-width:\s*none/);
  assert.match(css, /\.board-row \.qty-stepper\s*\{[^}]*border:\s*0 !important[^}]*background:\s*transparent !important[^}]*box-shadow:\s*none !important/);
  assert.match(css, /\.board-row \.qty-stepper > canvas\s*\{[^}]*display:\s*none !important/);
});

test('完善需求长条框与场景标签布局守卫：人数/面积/宽带单位为内置长条框、场景标签裁剪溢出', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  assert.match(css, /\.zone-entry-inputs\s*\{[^}]*border:\s*1px solid var\(--app-separator\)/);
  assert.match(css, /\.rate-row\s*\{[^}]*border:\s*1px solid var\(--app-separator\)/);
  assert.match(css, /\.zone-entry-inputs \.ui-input-glass > canvas, \.rate-row \.ui-input-glass > canvas\s*\{[^}]*display:\s*none !important/);
  assert.match(css, /\.qopt\s*\{[^}]*overflow:\s*hidden/);
  assert.equal(/\.qopt\s*\{[^}]*clip-path/.test(css), false);
  // 数字输入在两种模式下统一居中
  assert.match(css, /\.ui-input\.tiny\s*\{[^}]*text-align:\s*center !important/);
  assert.match(css, /\.ui-input-glass\.tiny input, \.ui-input-glass\.qty-stepper input\s*\{[^}]*text-align:\s*center !important/);
  assert.match(css, /\.zone-entry-inputs input, \.rate-row input\s*\{[^}]*text-align:\s*center !important/);
});

test('模糊搜索建议框：纯 DOM 非玻璃、只显示型号与成本价、型号左对齐、成本价在尾端按列左对齐', () => {
  const app = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  const editBlock = app.slice(app.indexOf('id="edit-sku-suggestions"'), app.indexOf('className={`edit-case'));
  assert.match(editBlock, /<div className="ac-head"[^>]*><span>型号<\/span><span>成本价<\/span><\/div>/);
  assert.doesNotMatch(editBlock, /<UIButton/);
  assert.doesNotMatch(editBlock, /lg-btn|material="clear"/);
  assert.match(editBlock, /<button[^>]*role="option"[\s\S]*?<span className="ac-sku">\{s\.sku\}<\/span>[\s\S]*?<span className="ac-cost">/);
  assert.doesNotMatch(editBlock, /ac-role|单价|s\.series|roleLabel/);
  const subBlock = app.slice(app.indexOf('id="sub-sku-suggestions"'), app.indexOf('id="sub-sku-suggestions"') + 2200);
  assert.doesNotMatch(subBlock, /<UIButton|lg-btn|material="clear"/);
  assert.match(subBlock, /<span className="ac-cost">/);
  assert.match(css, /\.ac-head,\s*\.ac-item|\.ac-head\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s+96px/);
  assert.match(css, /\.ac-item\s*\{[^}]*display:\s*grid !important;[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s+96px/);
  assert.match(css, /\.ac-item:hover, \.ac-item\.active\s*\{[^}]*background:\s*var\(--accent-tint\)/);
  assert.match(css, /\.ac-cost\s*\{[^}]*text-align:\s*left/);
});


test('玻璃组件输入框：表单字段内不再套内层长条输入框', () => {
  const css = fs.readFileSync(new URL('../src/app.css', import.meta.url), 'utf8');
  assert.match(css, /\.form-field \.ui-input-glass input,[^{]*\{[^}]*border:\s*0 !important;[^}]*background:\s*transparent !important;[^}]*padding:\s*0 !important;/);
  const dlg = fs.readFileSync(new URL('../src/App.jsx', import.meta.url), 'utf8');
  assert.match(dlg, /<GInput size="lg" value=\{subFrom\}/);
});
