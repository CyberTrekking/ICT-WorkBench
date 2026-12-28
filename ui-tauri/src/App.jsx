import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useImmediateTooltip } from './components/ui/GlobalTooltip.jsx';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import {
  UIButton, UITabs, UIInput, UISelect, UISwitch, UICheckbox, UINavGroup, UINavItem,
  UIDialog, UIDialogContent, UIDialogTitle, UIMenu,
} from './components/ui/index.jsx';
import { useAppearance } from './appearance/AppearanceProvider.jsx';
import {
  NAV_ITEMS, LIBRARY_TABS, TRANSPARENCY_KEY, MOTION_KEY, money, percent, completeness, canRunPlan,
  statusLabel, filterSkus, fuzzyFilterSkus, rolesOf, roleLabel, relationLabel, scopeLabel, slotLabel, classLabel, hasManualEntry,
  PRICE_SOURCES, readPriceSource, writePriceSource, priceForSource, readFlag, writeFlag,
  exportTargetName, auditEntry, formatAudit, prefillRefinementPatch, canAddSkuCase,
  LOCAL_LLM_PROVIDERS, localLlmPreset, humanizeMessage, ROLE_LABELS, parseAssemblyItems, defaultChassisPsu,
} from './lib/workbench.js';
import { constraintLabel, lineTitle } from './lib/preview.js';
import doubaoLogo from './assets/logos/doubao_logo.png';
import workbuddyLogo from './assets/logos/workbuddy_logo.png';

// UI 契约证据锚点：model_switching_allowed / 不触发网络获取 / 不需要任何凭据
const SIDEBAR_WIDTH_KEY = 'ictwb.sidebar.width.v2';
const DEFAULT_SIDEBAR_WIDTH = 220;
const COL_WIDTHS_KEY = 'ictwb.library.colWidths.v9';
const DEFAULT_COLS = { sku: 204, name: 170, role: 64, unit: 76, cost: 96, status: 68, manual: 68, hot: 64 };
const COL_LIMITS = { sku: [120, 420], name: [110, 460], role: [56, 200], unit: [60, 220], cost: [72, 220], status: [62, 150], manual: [62, 160], hot: [36, 100] };
const DEFAULT_COLS_OLD = { sku: 180, series: 180, role: 110, unit: 110, cost: 110, hot: 64, manual: 96 };
const PROJECT_SITE_URL = 'https://ictworkbench.jiangguoyong.com';

async function openProjectSite(e) {
  e?.preventDefault?.();
  try { await invoke('open_project_site'); }
  catch { window.open(PROJECT_SITE_URL, '_blank', 'noopener,noreferrer'); }
}

function Icon({ name, size = 16 }) {
  const paths = {
    plan: 'M4 5.5A1.5 1.5 0 0 1 5.5 4H14 M20 10v8.5a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5v-13A1.5 1.5 0 0 1 5.5 4H10 M12.5 15l1.5-4 5-5 2 2-5 5z',
    'sidebar-left': 'M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v13a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5z M9 4v16',
    'sidebar-right': 'M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v13a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5z M15 4v16',
    library: 'M4 7.5 12 3l8 4.5v9L12 21l-8-4.5z M4 7.5l8 4.5 8-4.5 M12 12v9',
    settings: 'M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z M19 12c0 .5 0 .9-.1 1.3l2 1.4-1.9 3.4-2.3-.9c-.7.5-1.5.9-2.3 1.1l-.4 2.4h-4l-.4-2.4c-.8-.2-1.6-.6-2.3-1.1l-2.3.9-1.9-3.4 2-1.4c-.1-.4-.1-.8-.1-1.3s0-.9.1-1.3l-2-1.4L5 6l2.3.9c.7-.5 1.5-.9 2.3-1.1L10 3.4h4l.4 2.4c.8.2 1.6.6 2.3 1.1l2.3-.9 1.9 3.4-2 1.4c.1.4.1.8.1 1.2z',
    chevron: 'M9 6l6 6-6 6', up: 'M6 15l6-6 6 6', down: 'M6 9l6 6 6-6', left: 'M15 6l-6 6 6 6',
    doc: 'M6 3h8l4 4v14H6z M14 3v4h4 M9 12h6 M9 16h6', folder: 'M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
    plus: 'M12 5v14 M5 12h14', 'plus-circle': 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 8v8 M8 12h8', minus: 'M5 12h14', close: 'M6 6l12 12 M18 6L6 18', check: 'M5 12.5l4.3 4.3L19 7', search: 'M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12z M15 15l5 5',
    refresh: 'M20 11a8 8 0 0 0-14-4L4 9 M4 4v5h5 M4 13a8 8 0 0 0 14 4l2-2 M20 20v-5h-5',
    play: 'M8 5.5v13l11-6.5z', download: 'M12 4v11 M7 11l5 5 5-5 M5 20h14', upload: 'M12 19V8 M7 12l5-5 5 5 M5 4h14',
    filter: 'M4 6h16 M7 12h10 M10 18h4', trash: 'M5 7h14 M9 7V4h6v3 M7 7l1 13h8l1-13 M10 11v5 M14 11v5', edit: 'M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4',
    alert: 'M12 4l9 16H3z M12 9v5 M12 17v.2', clock: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 7v5l3 2', info: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 11v6 M12 7v.2',
    image: 'M4 5h16v14H4z M4 16l5-5 4 4 3-3 4 4 M9 9.5a1 1 0 1 0 0 .1z', cube: 'M12 3l8 4.5v9L12 21l-8-4.5v-9z M4 7.5l8 4.5 8-4.5 M12 12v9',
    star: 'M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z',
  };
  return <svg className="ico" viewBox="0 0 24 24" width={size} height={size} fill="none" stroke="currentColor" strokeWidth="1.55" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={paths[name] || paths.doc} /></svg>;
}
function digitsOnly(value) { return String(value ?? '').replace(/[^\d]/g, ''); }
function readSidebarWidth() {
  try {
    const n = Number(localStorage.getItem(SIDEBAR_WIDTH_KEY));
    if (Number.isFinite(n) && n >= 156 && n <= 320) return Math.round(n);
  } catch { /* 本地记忆不可用 */ }
  return DEFAULT_SIDEBAR_WIDTH;
}
function basename(path) { return String(path ?? '').split(/[\\/]/).filter(Boolean).pop() || String(path ?? ''); }
function hashBytes(bytes) {
  let h = 2166136261;
  for (let i = 0; i < bytes.length; i += 1) { h ^= bytes[i]; h = Math.imul(h, 16777619); }
  return (h >>> 0).toString(16);
}
function bytesToBase64(bytes) {
  let out = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    out += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
  }
  return btoa(out);
}
function skuDisplayName(s) {
  const note = String(s?.note ?? '').trim();
  if (!note) return s?.sku ?? '—';
  const clauses = note.split(/[，,。；;\n]/).map((x) => x.trim()).filter(Boolean);
  const first = clauses[0];
  if (!first) return s?.sku || '—';
  if (first === '产品配件' && clauses.length > 1) {
    let c = clauses[1];
    if (c.startsWith('每个包装内含')) {
      const nr = c.indexOf('内含');
      const r = nr >= 0 ? c.indexOf('个', nr + 2) : -1;
      if (r >= 0) c = c.slice(r + 1).trim();
    }
    if (c) return c;
  }
  if (first === '铁壳设计') {
    const c = clauses.slice(1).find((x) => x.includes('电口') || x.includes('光口'));
    if (c) { const i = c.indexOf('个'); return i >= 0 ? c.slice(0, i) + '口' + c.slice(i + 1) : c; }
  }
  return first;
}
function Btn(props) { return <UIButton {...props} />; }
function GInput(props) { return <UIInput {...props} />; }
function GSelect(props) { return <UISelect {...props} />; }
// 表头控件位于可滚动表格内；非高亮的筛选项与价格来源用扁平样式，避免官方玻璃层在滚动时逐帧重绘拖低帧率。
function PriceHead({ label, value, onChange }) {
  return (
    <UIMenu flat label={label} value={value} options={PRICE_SOURCES} onChange={onChange}
      triggerContent={<><span>{label}</span><Icon name="down" size={9} /></>} />
  );
}
function NumStepper({ value, onChange, suffix, min = 0, max = 9999, placeholder, ariaLabel, width, disabled = false, textOnly = false }) {
  const cur = Number(value) || 0;
  const bump = (d) => onChange(String(Math.max(min, Math.min(max, cur + d))));
  return (
    <span className={`stepper ${textOnly ? 'text-only' : ''} ${disabled ? 'disabled' : ''}`} style={width ? { width } : undefined}>
      {textOnly ? <span className="count-text">{cur} {suffix}</span> : <input type="text" inputMode="numeric" value={value} disabled={disabled} placeholder={placeholder} onChange={(e) => onChange(digitsOnly(e.target.value))} aria-label={ariaLabel} />}
      {!textOnly && suffix && <span className="unit">{suffix}</span>}
      <span className="stepper-btns">
        <button type="button" tabIndex={-1} className="step-btn" aria-label="增加" disabled={disabled || cur >= max} onClick={() => bump(1)}><svg viewBox="0 0 10 6" width="8" height="5" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round"><path d="M1.5 4.5 5 1.2l3.5 3.3" /></svg></button>
        <button type="button" tabIndex={-1} className="step-btn" aria-label="减少" disabled={disabled || cur <= min} onClick={() => bump(-1)}><svg viewBox="0 0 10 6" width="8" height="5" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round"><path d="M1.5 1.5 5 4.8l3.5-3.3" /></svg></button>
      </span>
    </span>
  );
}

export default function App() {
  useImmediateTooltip();
  const { appearance, surface, reducedTransparency, setAppearance, setReducedTransparency } = useAppearance();
  const [tab, setTab] = useState('plan');
  const [paths, setPaths] = useState({ status: null, error: '', rows: [] });
  const [collapsed, setCollapsed] = useState(false);
  const primaryNavRef = useRef(null);
  const [navIndicator, setNavIndicator] = useState({ x: 0, y: 0, width: 0, height: 0, opacity: 0 });
  const [sidebarWidth, setSidebarWidth] = useState(readSidebarWidth);
  const [settings, setSettings] = useState(null);
  const [library, setLibrary] = useState(null);
  const [libraryError, setLibraryError] = useState('');
  const libTableRef = useRef(null);
  const [libTableW, setLibTableW] = useState(0);

  const [draft, setDraft] = useState('');
  const [attachments, setAttachments] = useState([]);
  const attachmentsRef = useRef([]);
  const [attachmentDetail, setAttachmentDetail] = useState('');
  const [attachmentsParsing, setAttachmentsParsing] = useState(false);
  const [bgMessage, setBgMessage] = useState('');
  const [attachmentDemandJson, setAttachmentDemandJson] = useState('');
  const [attachmentSourceTableJson, setAttachmentSourceTableJson] = useState('');
  const [attachmentSourceName, setAttachmentSourceName] = useState('');
  const [attachmentSourcePath, setAttachmentSourcePath] = useState('');
  const [attachmentSourceBytesB64, setAttachmentSourceBytesB64] = useState('');
  const [attachmentHuman, setAttachmentHuman] = useState('');
  const [attachmentMessage, setAttachmentMessage] = useState('');
  const [ruleDraft, setRuleDraft] = useState('');
  const [validatedRuleText, setValidatedRuleText] = useState('');
  const [ruleMessage, setRuleMessage] = useState('');
  const [ruleFileMessage, setRuleFileMessage] = useState('');
  const [preview, setPreview] = useState(null);
  const [previewError, setPreviewError] = useState('');
  const [externalWorking, setExternalWorking] = useState(false);
  const [externalCli, setExternalCli] = useState(null);
  const [extEnabled, setExtEnabled] = useState(false);
  const [extConsent, setExtConsent] = useState(false);
  const [extProvider, setExtProvider] = useState('doubao');
  const [extMessage, setExtMessage] = useState('');
  const [extInstalling, setExtInstalling] = useState('');
  const [extUpdating, setExtUpdating] = useState('');
  const [extDialog, setExtDialog] = useState(null);
  const [extConfirm, setExtConfirm] = useState('');
  const [localLlmEnabled, setLocalLlmEnabled] = useState(false);
  const [localLlmProvider, setLocalLlmProvider] = useState('ollama');
  const [localLlmProviders, setLocalLlmProviders] = useState(LOCAL_LLM_PROVIDERS);
  const [localLlmBaseUrl, setLocalLlmBaseUrl] = useState('');
  const [localLlmModel, setLocalLlmModel] = useState('');
  const [localLlmModels, setLocalLlmModels] = useState([]);
  const [localLlmBusy, setLocalLlmBusy] = useState(false);
  const [localLlmMessage, setLocalLlmMessage] = useState('');
  const [plan, setPlan] = useState(null);
  const [planError, setPlanError] = useState('');
  const [generatingPlan, setGeneratingPlan] = useState(false);
  const [planTextUsed, setPlanTextUsed] = useState('');
  const [answers, setAnswers] = useState({});
  const [activeTier, setActiveTier] = useState('balanced');
  const [confirmed, setConfirmed] = useState({});
  const [rowOverrides, setRowOverrides] = useState({});
  const [editingRow, setEditingRow] = useState(null);
  const [exportPath, setExportPath] = useState('');
  const [exportMessage, setExportMessage] = useState('');
  const [exporting, setExporting] = useState(false);
  const [backfillBusy, setBackfillBusy] = useState(false);
  const [backfillProgress, setBackfillProgress] = useState(null);
  const [auditLog, setAuditLog] = useState([]);
  const [skuQuery, setSkuQuery] = useState('');
  const [roleFilter, setRoleFilter] = useState('');
  const [priceSourceUnit, setPriceSourceUnit] = useState('user');
  const [priceSourceCost, setPriceSourceCost] = useState('engineer');
  const [flowStage, setFlowStage] = useState(0);
  const [externalOverrideText, setExternalOverrideText] = useState('');
  const [externalOverridesAttachment, setExternalOverridesAttachment] = useState(false);
  const [showRefine, setShowRefine] = useState(true);
  const [parsedDraft, setParsedDraft] = useState('');
  const [editQuery, setEditQuery] = useState('');
  const [editSuggestOpen, setEditSuggestOpen] = useState(false);
  const [editSuggestIndex, setEditSuggestIndex] = useState(0);
  const [editWithCase, setEditWithCase] = useState(false);
  const [hoverSku, setHoverSku] = useState(null);
  const [modalSku, setModalSku] = useState(null);
  const [modalRepairOpen, setModalRepairOpen] = useState(false);
  const [colWidths, setColWidths] = useState(DEFAULT_COLS);
  const [officialParams, setOfficialParams] = useState([]);
  const [officialMessage, setOfficialMessage] = useState('');
  const [quotePath, setQuotePath] = useState('');
  const [toolMessage, setToolMessage] = useState('');
  const [subFrom, setSubFrom] = useState('');
  const [subTo, setSubTo] = useState('');
  const [subSuggestOpen, setSubSuggestOpen] = useState(false);
  const [subSuggestIndex, setSubSuggestIndex] = useState(0);
  const [subRelation, setSubRelation] = useState('equivalent');
  const [subScope, setSubScope] = useState('auto');
  const [subNote, setSubNote] = useState('');
  const [subSource, setSubSource] = useState('用户新增');
  const [subMessage, setSubMessage] = useState('');
  const [confirmSub, setConfirmSub] = useState(null);
  const [sourceDomains, setSourceDomains] = useState('');
  const [sourceApiBase, setSourceApiBase] = useState('');
  const [sourceMessage, setSourceMessage] = useState('');
  const [refineScale, setRefineScale] = useState('');
  const [refineArea, setRefineArea] = useState('');
  const [refineTier, setRefineTier] = useState('');
  const [refineBrand, setRefineBrand] = useState('');
  const [refineNote, setRefineNote] = useState('');
  const [refineWiredPoints, setRefineWiredPoints] = useState('');
  const [refineCameraCount, setRefineCameraCount] = useState('');
  const [refinePanelRooms, setRefinePanelRooms] = useState('0');
  const [refineIndoorZones, setRefineIndoorZones] = useState('0');
  const [refineIndoorPeople, setRefineIndoorPeople] = useState([]);
  const [refineIndoorArea, setRefineIndoorArea] = useState([]);
  const [refineOutdoorZones, setRefineOutdoorZones] = useState('0');
  const [refineOutdoorPeople, setRefineOutdoorPeople] = useState([]);
  const [refineOutdoorArea, setRefineOutdoorArea] = useState([]);
  const [broadbandCount, setBroadbandCount] = useState(0);
  const [broadbandRates, setBroadbandRates] = useState([]);
  const [leasedCount, setLeasedCount] = useState(0);
  const [leasedRates, setLeasedRates] = useState([]);
  const [submittedBroadbandRates, setSubmittedBroadbandRates] = useState([]);
  const [submittedLeasedRates, setSubmittedLeasedRates] = useState([]);
  const [refineSummary, setRefineSummary] = useState('');
  const [excludedAutoLayers, setExcludedAutoLayers] = useState([]);
  const [partOverrides, setPartOverrides] = useState({});
  const [partOverridePayloads, setPartOverridePayloads] = useState({});
  const [editingParts, setEditingParts] = useState(null);
  const [chassisPartsView, setChassisPartsView] = useState(null);
  const [chassisSelected, setChassisSelected] = useState('');
  const [chassisEngine, setChassisEngine] = useState('');
  const [chassisBoardQty, setChassisBoardQty] = useState({});
  const [chassisPsu, setChassisPsu] = useState('');
  const [chassisPsuQty, setChassisPsuQty] = useState(1);
  const [chassisBaseline, setChassisBaseline] = useState('');
  const [showFilter, setShowFilter] = useState(false);
  const [showQuote, setShowQuote] = useState(false);
  const [showSubForm, setShowSubForm] = useState(false);
  const [noticeBusy, setNoticeBusy] = useState(false);
  const [noticeRows, setNoticeRows] = useState([]);
  const [noticeInfo, setNoticeInfo] = useState(null);
  const [showNoticeDialog, setShowNoticeDialog] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [rcTier, setRcTier] = useState('case');
  const [extProbing, setExtProbing] = useState(false);
  const [customBg, setCustomBg] = useState('');
  const [starOverrides, setStarOverrides] = useState({});
  const [motion, setMotion] = useState(true);
  const [strict, setStrict] = useState(true);
  const [validateMessage, setValidateMessage] = useState('');
  const [dragOver, setDragOver] = useState(false);
  const parseCacheRef = useRef(new Map());
  const planRef = useRef(null);
  const editAcRef = useRef(null);
  const dragDepthRef = useRef(0);
  const dropHandlerRef = useRef(null);
  const tabsRef = useRef({});

  useEffect(() => { tabsRef.current = { tab, plan, activeTier, draft, planTextUsed, externalOverrideText }; }, [tab, plan, activeTier, draft, planTextUsed, externalOverrideText]);
  useEffect(() => {
    if (!exportMessage) return undefined;
    const t = setTimeout(() => setExportMessage(''), 5000);
    return () => clearTimeout(t);
  }, [exportMessage]);

  async function loadCore() {
    try {
      const s = await invoke('engine_status');
      setPaths({ status: s, error: '', rows: [] });
    } catch (e) { setPaths((p) => ({ ...p, error: String(e) })); }
  }
  async function loadSettings() {
    try { setSettings(await invoke('settings_snapshot')); } catch { /* 保持现状 */ }
    try {
      const raw = await invoke('get_official_source');
      const src = typeof raw === 'string' ? JSON.parse(raw) : raw;
      if (src && typeof src === 'object') {
        if (typeof src.brand_domains === 'string') setSourceDomains(src.brand_domains);
        if (typeof src.api_base === 'string') setSourceApiBase(src.api_base);
      }
    } catch { /* 保持现状 */ }
  }
  async function loadLibrary() {
    try {
      const lib = await invoke('library_snapshot');
      setLibrary(lib);
      setLibraryError('');
    } catch (e) { setLibraryError(String(e)); }
  }
  async function loadExternalCli(probe = false) {
    try {
      const r = await invoke('external_cli_settings', { probeWorkbuddy: probe });
      setExternalCli(r);
      setExtEnabled(Boolean(r.enabled));
      setExtConsent(Boolean(r.consent));
      setExtProvider(r.provider || 'doubao');
    } catch { /* 非 Tauri 环境忽略 */ }
  }
  async function persistExternalCli(enabled, consent, provider) {
    try {
      await invoke('save_external_cli_settings', { enabled, consent, provider });
      setExtEnabled(enabled); setExtConsent(consent); setExtProvider(provider);
      await loadExternalCli(false);
    } catch (e) { setExtMessage(String(e)); }
  }
  function toggleExtProvider(id, on) {
    if (on) {
      if (extConsent) persistExternalCli(true, true, id);
      else setExtConfirm(id);
    } else if (extProvider === id) {
      persistExternalCli(false, extConsent, id);
    }
  }
  async function confirmEnableExternalCli() {
    const id = extConfirm; setExtConfirm('');
    if (id) await persistExternalCli(true, true, id);
  }
  async function externalCliLogin(provider) {
    try { const r = await invoke('external_cli_login', { provider }); setExtDialog(r.message ?? String(r)); await loadExternalCli(false); }
    catch (e) { setExtMessage(String(e)); }
  }
  async function externalCliLoginFor(provider) {
    try { const r = await invoke('external_cli_login', { provider }); setExtDialog(r.message ?? String(r)); await loadExternalCli(false); }
    catch (e) { setExtMessage(String(e)); }
  }
  async function externalCliLogout(provider) {
    try {
      const r = await invoke('external_cli_logout', { provider });
      const m = r.message ?? String(r);
      if (m.includes('已打开终端')) setExtDialog(m); else setExtMessage(m);
      await loadExternalCli(false);
    } catch (e) { setExtMessage(String(e)); }
  }
  async function externalCliInstall(provider) {
    setExtInstalling(provider);
    try {
      const r = await invoke('external_cli_install', { provider });
      setExtMessage(r.message ?? String(r)); await loadExternalCli(true);
    } catch (e) { setExtMessage(String(e)); } finally { setExtInstalling(''); }
  }
  async function externalCliUpdate(provider) {
    setExtUpdating(provider);
    try {
      const r = await invoke('external_cli_update', { provider });
      setExtMessage(r.message ?? String(r)); await loadExternalCli(true);
    } catch (e) { setExtMessage(String(e)); } finally { setExtUpdating(''); }
  }
  async function loadExternalCliFor() { setExtProbing(true); try { await loadExternalCli(true); } finally { setTimeout(() => setExtProbing(false), 350); } }
  async function loadLocalLlm() {
    try {
      const r = await invoke('local_llm_settings');
      if (!r || typeof r !== 'object') return;
      setLocalLlmEnabled(Boolean(r.enabled));
      if (Array.isArray(r.providers) && r.providers.length) {
        setLocalLlmProviders(r.providers.map((p) => ({ ...p, baseUrl: p.base_url ?? p.baseUrl ?? '' })));
      }
      if (r.provider) setLocalLlmProvider(r.provider);
      if (typeof r.base_url === 'string' && r.base_url) setLocalLlmBaseUrl(r.base_url);
      if (typeof r.model === 'string') setLocalLlmModel(r.model);
    } catch { /* 非 Tauri 环境忽略 */ }
  }
  async function persistLocalLlm(enabled, overrides = {}) {
    const provider = overrides.provider ?? localLlmProvider;
    const baseUrl = overrides.baseUrl ?? localLlmBaseUrl;
    const model = overrides.model ?? localLlmModel;
    try {
      const r = await invoke('save_local_llm_settings', { enabled, provider, baseUrl, model });
      if (r?.ok) {
        setLocalLlmEnabled(enabled);
        if (overrides.provider) setLocalLlmProvider(provider);
        if (overrides.baseUrl !== undefined) setLocalLlmBaseUrl(baseUrl);
        if (overrides.model !== undefined) setLocalLlmModel(model);
        return true;
      }
      setLocalLlmMessage(String(r?.message ?? '保存失败'));
      return false;
    } catch (e) { setLocalLlmMessage(String(e)); return false; }
  }
  async function probeLocalLlm({ enable = false } = {}) {
    setLocalLlmBusy(true);
    try {
      const r = await invoke('local_llm_probe', { baseUrl: localLlmBaseUrl });
      if (!r?.ok) {
        setLocalLlmModels([]);
        setLocalLlmMessage(String(r?.message ?? '连接失败'));
        if (enable) setLocalLlmEnabled(false);
        return false;
      }
      const models = Array.isArray(r.models) ? r.models : [];
      setLocalLlmModels(models);
      let nextModel = localLlmModel;
      if (!nextModel && models.length) { nextModel = models[0]; setLocalLlmModel(nextModel); }
      if (enable && !nextModel) {
        setLocalLlmMessage('请填写模型名');
        return false;
      }
      const saved = await persistLocalLlm(enable ? true : localLlmEnabled, { model: nextModel });
      if (saved) setLocalLlmMessage(models.length ? `已连接 · ${models.length} 个模型` : '已连接');
      return saved;
    } catch (e) {
      setLocalLlmMessage(String(e));
      return false;
    } finally { setLocalLlmBusy(false); }
  }
  async function toggleLocalLlm(on) {
    if (!on) {
      await persistLocalLlm(false, {});
      setLocalLlmMessage('');
      return;
    }
    if (!localLlmBaseUrl.trim()) { setLocalLlmMessage('请填写地址'); return; }
    await probeLocalLlm({ enable: true });
  }
  async function changeLocalLlmProvider(id) {
    const p = localLlmPreset(id, localLlmProviders);
    const nextUrl = p.base_url ?? p.baseUrl ?? '';
    setLocalLlmProvider(p.id);
    setLocalLlmBaseUrl(nextUrl);
    setLocalLlmModels([]);
    setLocalLlmMessage('');
    if (localLlmEnabled) {
      setLocalLlmEnabled(false);
      await persistLocalLlm(false, { provider: p.id, baseUrl: nextUrl, model: '' });
    }
  }
  function changeLocalLlmModel(value) {
    setLocalLlmModel(value);
  }

  const filteredSkus = useMemo(() => filterSkus(library?.skus ?? [], skuQuery, roleFilter), [library, skuQuery, roleFilter]);
  const roles = useMemo(() => rolesOf(library?.skus ?? []), [library]);
  const activeQuestions = useMemo(() => ((preview?.questions?.length ? preview.questions : settings?.ask_questions ?? []).slice(0, settings?.ask_max_questions ?? 3)).filter((q) => q.id !== 'q_size' && q.id !== 'q_wifi'), [preview, settings]);
  const activeNetScopes = useMemo(() => {
    const s = [];
    if (refineWiredPoints.trim() !== '') s.push('有线网');
    if (refineCameraCount.trim() !== '') s.push('监控网');
    if ((Number(refinePanelRooms) || 0) > 0 || (Number(refineIndoorZones) || 0) > 0 || (Number(refineOutdoorZones) || 0) > 0) s.push('无线覆盖');
    return s;
  }, [refineWiredPoints, refineCameraCount, refinePanelRooms, refineIndoorZones, refineOutdoorZones]);
  const preferenceSummary = useMemo(() => {
    const set = new Set();
    for (const l of preview?.lines ?? []) for (const e of l.expect ?? []) if (e.slot) set.add(slotLabel(e.slot));
    return set.size ? [...set].join(' · ') : '无软期望（按硬约束选型）';
  }, [preview]);
  const progress = completeness(preview, plan);
  const ready = canRunPlan(preview) && !planError;
  const hasRefineContent = Boolean(
    Object.values(answers).some((v) => String(v ?? '').trim() !== '')
    || [refineScale, refineArea, refineNote, refineWiredPoints, refineCameraCount, refineTier, refineBrand].some((v) => String(v ?? '').trim() !== '')
    || (Number(refinePanelRooms) || 0) > 0 || (Number(refineIndoorZones) || 0) > 0 || (Number(refineOutdoorZones) || 0) > 0
    || broadbandCount > 0 || leasedCount > 0
  );
  const canSaveRefine = ready || hasRefineContent || Boolean(attachmentDemandJson);
  const selectedTier = plan?.tiers?.find((t) => t.tier === activeTier) ?? plan?.tiers?.[0] ?? null;
  const tierGapBlocked = Boolean(selectedTier && selectedTier.deliverable === false);
  const reviewTotal = selectedTier?.rows?.length ?? 0;
  const reviewDone = reviewTotal > 0 && selectedTier.rows.every((r) => confirmed[`${selectedTier.tier}|${r.layer}`]);
  const reviewState = !selectedTier ? null : (reviewDone ? { text: '已核对', tone: 'ok' } : { text: '待人工核对', tone: 'warn' });

  function attachmentDemandSentence() {
    if (!attachmentDemandJson) return '';
    try {
      const lines = JSON.parse(attachmentDemandJson)?.lines ?? [];
      const parts = [];
      for (const line of lines) {
        const cls = String(line.class ?? '').toLowerCase();
        const raw = String(line.label ?? '').trim();
        const qty = Number(line.qty) || 0;
        if (qty <= 0) continue;
        let label = raw;
        if (cls === 'ap') label = raw.includes('面板') ? '面板AP' : '无线AP';
        else if (cls === 'switch') label = raw.toLowerCase().includes('poe') ? 'PoE交换机' : '交换机';
        else if (cls === 'ac') label = 'AC控制器';
        else if (cls === 'gateway' || cls === 'router') label = '出口网关';
        else if (cls === 'firewall') label = '防火墙';
        else if (cls === 'onu') label = 'ONU';
        else if (cls === 'olt') label = 'OLT';
        if (!label) continue;
        const bits = [];
        for (const it of line.hard ?? []) {
          const n = Number(it.at_least ?? it.at_most ?? it.value ?? 0);
          if (!(n > 0)) continue;
          const iv = Math.round(n);
          if (it.slot === 'copper_ports') bits.push(`${iv}个千兆电口`);
          else if (it.slot === 'fiber_ports') bits.push(`${iv}个千兆光口`);
          else if (it.slot === 'fiber_10g_ports') bits.push(`${iv}个万兆光口`);
          else if (it.slot === 'poe_ports') bits.push(`${iv}个PoE口`);
          else if (it.slot === 'poe_budget_w') bits.push(`PoE供电${iv}W`);
          else if (it.slot === 'client_capacity') bits.push(`带机量${iv}台`);
          else if (it.slot === 'wifi_rate_mbps') bits.push(`无线速率${iv}Mbps`);
        }
        parts.push(`${label} ${qty}台${bits.length ? '，' + bits.join('、') : ''}`);
      }
      return parts.join('；');
    } catch { return ''; }
  }
  function externalReparseText() { return draft.trim() || attachmentDemandSentence(); }

  function applyPrefill(prefill) {
    if (!prefill || (!String(prefill.scene ?? '').trim() && !(prefill.scopes ?? []).length && String(prefill.panel_rooms ?? '').trim() === '' && String(prefill.camera_count ?? '').trim() === '')) return;
    setAnswers((a) => {
      const n = { ...a };
      const scene = String(prefill.scene ?? '').trim();
      if (scene) n.q_place = scene; else delete n.q_place;
      return n;
    });
    setRefinePanelRooms(prefill.panel_rooms == null || String(prefill.panel_rooms).trim() === '' ? '0' : String(prefill.panel_rooms));
    if (prefill.camera_count != null) setRefineCameraCount(String(prefill.camera_count).trim());
  }
  // 外部重解析已采用时：同一拍内生成「清空旧确认/改型/子件/删层 + 应用新 prefill」的显式 patch，
  // 避免 runPlan 读到 setState 前的旧闭包值。
  function externalPrefillPatch(prefill) {
    return prefillRefinementPatch(prefill, {
      answers, wiredPoints: refineWiredPoints, indoorZones: refineIndoorZones, outdoorZones: refineOutdoorZones,
    });
  }
  async function parseDemand() {
    invalidateDerivedState();
    setPreviewError(''); setPreview(null);
    try {
      const p = await invoke('parse_demand_preview', { text: draft });
      setPreview(p);
      if (p.lines?.length > 0) {
        applyPrefill(p.prefill);
        setParsedDraft(draft);
        setFlowStage(1);
        setShowRefine(true);
      } else if (p.status === 'clarify' || attachmentDemandJson) {
        setFlowStage(1); setShowRefine(true); applyPrefill(p.prefill);
      } else {
        setFlowStage(0);
      }
    } catch (e) { setPreview(null); setPreviewError(String(e)); }
  }
  async function reparseWithExternal(andPlan = false) {
    if (externalWorking) return;
    const text = externalReparseText();
    if (!text) return;
    const keepBroadband = submittedBroadbandRates;
    const keepLeased = submittedLeasedRates;
    const attachmentOnly = !draft.trim() && Boolean(attachmentDemandJson);
    const hadPlan = Boolean(plan) || flowStage >= 2;
    setExternalWorking(true); setExtMessage('');
    try {
      const p = await invoke('parse_demand_preview_external', { text });
      setPreview(p);
      const lines = p.lines ?? [];
      if (p.status !== 'refused' && lines.length) {
        invalidateDerivedState();
        applyPrefill(p.prefill);
        setSubmittedBroadbandRates(keepBroadband); setSubmittedLeasedRates(keepLeased);
        setParsedDraft(draft); setFlowStage(1); setShowRefine(true);
        const externalOk = p.status === 'external' && String(p.normalization_line ?? '').startsWith('【外部CLI解析】结果=已采用');
        const useExternalAttachment = attachmentOnly && externalOk;
        setExternalOverridesAttachment(useExternalAttachment);
        setExternalOverrideText(useExternalAttachment ? text : '');
        if (externalOk) {
          setExtMessage('外部 CLI 已重新解析并采用（已通过原句数字与证据核对），生成方案与导出口径一致。');
          setAuditLog((l) => [...l, auditEntry('外部 CLI 重新解析', '已采用')]);
        } else {
          const reasonLine = p.normalization_line ? `\n${p.normalization_line}` : '';
          setExtMessage(`外部 CLI 未给出可用结果，已按本地规则/兜底口径解析。${reasonLine}`);
          setAuditLog((l) => [...l, auditEntry('外部 CLI 重新解析', '回退本地口径')]);
        }
        if (andPlan) {
          const planText = useExternalAttachment ? text : draft.trim();
          const freshPatch = externalPrefillPatch(p.prefill);
          await runPlan(planText, !useExternalAttachment, keepBroadband, keepLeased, { patch: freshPatch });
          setFlowStage(2);
        }
      } else if (andPlan || hadPlan) {
        setExtMessage(p.normalization_line || p.message || '外部 CLI 未返回可用结果，已保留当前解析与方案。');
        setAuditLog((l) => [...l, auditEntry('外部 CLI 重新解析', '未采用（保留当前方案）')]);
      } else {
        setExtMessage(p.normalization_line || p.message || '外部 CLI 未返回可用结果，已保留原解析结果。');
        setAuditLog((l) => [...l, auditEntry('外部 CLI 重新解析', '未采用')]);
        if (p.status === 'clarify') {
          invalidateDerivedState();
          applyPrefill(p.prefill);
          setSubmittedBroadbandRates(keepBroadband); setSubmittedLeasedRates(keepLeased);
          setParsedDraft(draft); setFlowStage(1); setShowRefine(true);
        } else {
          setFlowStage(0);
        }
      }
    } catch (e) {
      if (andPlan || hadPlan) {
        setExtMessage(`外部 CLI 未返回可用结果，已保留当前解析与方案。${String(e)}`);
      } else {
        setExtMessage(`外部 CLI 未返回可用结果：${String(e)}`);
        setFlowStage(0);
      }
    } finally { setExternalWorking(false); }
  }
  function refinementPayload(omitAttachment = false, patch = {}) {
    const conf = patch.confirmed ?? confirmed;
    const ro = patch.rowOverrides ?? rowOverrides;
    const pop = patch.partOverridePayloads ?? partOverridePayloads;
    const ex = patch.excludedAutoLayers ?? excludedAutoLayers;
    const confirmedRows = Object.keys(conf).filter((k) => conf[k]);
    const overrides = Object.entries(ro).filter(([, sku]) => String(sku ?? '').trim() !== '').map(([k, sku]) => { const [tier, ...rest] = k.split('|'); return { tier, layer: rest.join('|'), sku }; });
    const trim = (v) => String(v ?? '').trim();
    const trimList = (arr) => (arr ?? []).map(trim);
    const ansSrc = patch.answers ?? answers;
    const cameraSrc = patch.cameraCount ?? refineCameraCount;
    const roomsSrc = patch.panelRooms ?? refinePanelRooms;
    const scopeSrc = patch.scopes ?? activeNetScopes;
    const cleanAnswers = Object.fromEntries(Object.entries(ansSrc).map(([k, v]) => [k, trim(v)]).filter(([, v]) => v !== ''));
    const payload = {
      scene: cleanAnswers.q_place ?? '', terminals: trim(refineScale), area: trim(refineArea),
      wireless_tier: refineTier, brand: refineBrand, note: trim(refineNote), scopes: [...scopeSrc].sort(),
      wired_points: trim(refineWiredPoints), camera_count: trim(cameraSrc), panel_rooms: trim(roomsSrc),
      indoor_zones: trim(refineIndoorZones), indoor_people: trimList(refineIndoorPeople), indoor_area: trimList(refineIndoorArea),
      outdoor_zones: trim(refineOutdoorZones), outdoor_people: trimList(refineOutdoorPeople), outdoor_area: trimList(refineOutdoorArea),
      answers: cleanAnswers, excluded_layers: [...ex].sort(),
      demand_json: attachmentDemandJson, demand_human: attachmentHuman, review_unconfirmed: true,
      confirmed_rows: confirmedRows, row_overrides: overrides, part_overrides: Object.values(pop),
    };
    if (omitAttachment) { delete payload.demand_json; delete payload.demand_human; }
    return JSON.stringify(payload);
  }
  async function runPlan(planTextIn = draft, omitAttachment = false, broadbandOverride = null, leasedOverride = null, opts = {}) {
    const text = planTextIn ?? draft;
    const patch = opts.patch ?? {};
    setPlanError(''); setPlan(null); setExportMessage('');
    try {
      const p = await invoke('plan_preview_with_refinement', {
        text,
        broadbandRates: broadbandOverride ?? submittedBroadbandRates,
        leasedRates: leasedOverride ?? submittedLeasedRates,
        refinementJson: refinementPayload(omitAttachment, patch),
      });
      const noTiers = !p || p.status === 'refused' || !(p.tiers?.length);
      const noRows = !noTiers && p.tiers.every((t) => !(t.rows?.length));
      if (noTiers) {
        setPlan(null);
        setPlanError(p?.human || p?.error || '方案没有生成出来：请检查需求里是否写了设备数量或类型');
        return p;
      }
      if (noRows) {
        setPlan(null);
        setPlanError('型号参数还没补齐，暂时选不出设备。请到「型号规格」点「补参」重新抓取官网参数后再生成方案。');
        return p;
      }
      setPlan(p); setPlanTextUsed(text);
      let chosen;
      if (opts.keepTier && activeTier) chosen = p.tiers?.some((t) => t.tier === activeTier) ? activeTier : (p.tiers?.[0]?.tier ?? 'balanced');
      else chosen = p.tiers?.find((t) => t.tier === 'balanced')?.tier ?? p.tiers?.[0]?.tier ?? 'balanced';
      setActiveTier(chosen); setExportPath(exportTargetName(chosen));
      const extra = (p.notices ?? []).filter((n) => n.includes('改型') || n.includes('补型') || n.includes('人工选型') || n.includes('子件') || n.includes('光模块')).map((n) => auditEntry('core 复核', n));
      if (extra.length) setAuditLog((l) => [...l, ...extra]);
      return p;
    } catch (e) { setPlanError(humanizeMessage(String(e))); return null; }
  }
  // A 版同口径：输入/附件或解析条件一改，旧方案、旧确认、旧改型/子件覆盖与旧导出口径全部作废。
  function invalidateDerivedState() {
    setPlan(null); setPlanError(''); setRefineSummary('');
    setSubmittedBroadbandRates([]); setSubmittedLeasedRates([]);
    setExcludedAutoLayers([]); setConfirmed({}); setRowOverrides({});
    setPartOverrides({}); setPartOverridePayloads({});
    setExternalOverrideText(''); setExternalOverridesAttachment(false); setExtMessage('');
    setActiveTier('balanced'); setExportPath(''); setExportMessage('');
    setEditingRow(null); setEditingParts(null);
  }
  function attachmentStateLabel(v) {
    if (v?.status === 'parsed' && v?.demand_json) return '已解析';
    if (v?.status === 'refused') return '仅识别原文 / 无可配单设备行';
    return '解析失败';
  }
  function attachmentDetailText(list) {
    return list.map((item) => `【${item.name}】${attachmentStateLabel(item.view)}\n${item.view?.human ?? ''}`).join('\n\n');
  }
  function firstLine(v) { return String(v?.human ?? '').split('\n')[0] || '无法解析'; }
  function attachmentSummary(v) {
    const rows = String(v?.human ?? '').split('\n').map((x) => x.trim()).filter((x) => x.startsWith('· '));
    if (!rows.length) return firstLine(v);
    if (rows.length === 1) return rows[0].replace(/^·\s*/, '');
    const head = rows.slice(0, 2).map((x) => x.replace(/^·\s*/, '')).join('；');
    return `${head} 等 ${rows.length} 项`;
  }
  async function rebuildAttachmentState(nextList) {
    const list = nextList ?? attachments;
    invalidateDerivedState();
    setAttachmentDetail(attachmentDetailText(list));
    const parsedList = list.filter((v) => v.view?.status === 'parsed' && v.view?.demand_json);
    const failed = list.filter((v) => !(v.view?.status === 'parsed' && v.view?.demand_json));
    if (!parsedList.length) {
      setAttachmentDemandJson(''); setAttachmentSourceTableJson(''); setAttachmentSourceName(''); setAttachmentSourcePath(''); setAttachmentSourceBytesB64(''); setAttachmentHuman('');
      if (list.length) {
        const last = list[list.length - 1];
        setAttachmentMessage(`附件 ${last.name} 未解析：${last.view?.error || firstLine(last.view)}`);
        setFlowStage(0);
      } else setAttachmentMessage('');
      return;
    }
    try {
      let merged = { demand_json: parsedList[0].view.demand_json, human: parsedList[0].view.human };
      if (parsedList.length > 1) merged = await invoke('merge_demand_jsons', { jsons: parsedList.map((u) => u.view.demand_json) });
      setAttachmentDemandJson(String(merged.demand_json ?? ''));
      const sourceAttachment = parsedList.find((u) => {
        const raw = String(u.view?.table_json ?? '').trim();
        return raw && raw !== '[]';
      });
      setAttachmentSourceTableJson(sourceAttachment ? String(sourceAttachment.view.table_json) : '');
      setAttachmentSourceName(sourceAttachment ? sourceAttachment.name : '');
      setAttachmentSourcePath(sourceAttachment ? String(sourceAttachment.path ?? '') : '');
      setAttachmentSourceBytesB64(sourceAttachment ? String(sourceAttachment.bytesB64 ?? '') : '');
      const human = parsedList.map((u) => `【${u.name}】\n${u.view.human ?? ''}`).join('\n\n');
      setAttachmentHuman(human);
      if (parsedList.length === 1) setAttachmentMessage(`已解析附件 ${parsedList[0].name}：${attachmentSummary(parsedList[0].view)}`);
      else setAttachmentMessage(`已合并 ${parsedList.length} 个附件：${String(merged.human ?? '').trim()}`);
      if (failed.length) {
        const f = failed[0];
        setAttachmentMessage((m) => `${m}；${f.name} 未解析：${f.view?.error || firstLine(f.view)}`);
      }
      setParsedDraft(draft); setFlowStage(1); setShowRefine(true);
    } catch (e) { setAttachmentMessage(`附件合并失败：${String(e)}`); }
  }
  async function registerDroppedPaths(paths) {
    const list = Array.from(paths ?? []).filter(Boolean);
    if (!list.length) return;
    setAttachmentsParsing(true);
    try {
      const added = [];
      for (const fullPath of list) {
        const name = String(fullPath).split(/[\\/]/).filter(Boolean).pop() || String(fullPath);
        try {
          const view = await invoke('parse_demand_file', { path: fullPath });
          added.push({ id: `${Date.now()}-${Math.random().toString(36).slice(2)}`, name, path: fullPath, view });
          setAuditLog((l) => [...l, auditEntry('附件解析', `${name} · ${view.status} · ${String(view.human ?? '').split('\n').slice(0, 2).join(' / ')}`)]);
        } catch (e) { added.push({ id: `${Date.now()}-${Math.random().toString(36).slice(2)}`, name, view: { status: 'error', human: String(e) } }); }
      }
      const next = [...attachmentsRef.current, ...added];
      attachmentsRef.current = next;
      setAttachments(next); await rebuildAttachmentState(next);
    } finally { setAttachmentsParsing(false); }
  }
  dropHandlerRef.current = registerDroppedPaths;
  async function registerFiles(fileList) {
    const files = Array.from(fileList ?? []);
    if (!files.length) return;
    const prepared = [];
    let hasPending = false;
    for (const f of files) {
      const bytes = new Uint8Array(await f.arrayBuffer());
      const key = `data:${f.name}:${bytes.length}:${hashBytes(bytes)}`;
      prepared.push({ f, bytes, key, cached: parseCacheRef.current.get(key) });
      if (!prepared[prepared.length - 1].cached) hasPending = true;
    }
    if (hasPending) setAttachmentsParsing(true);
    try {
      const added = [];
      for (const { f, bytes, key, cached } of prepared) {
        const id = `${Date.now()}-${Math.random().toString(36).slice(2)}`;
        const fileExtra = {
          path: f.path ?? '',
          bytesB64: /\.(xlsx|xls)$/i.test(f.name) ? bytesToBase64(bytes) : '',
        };
        if (cached) { added.push({ id, name: f.name, ...fileExtra, view: cached }); continue; }
        try {
          const view = await invoke('parse_demand_file_bytes', { name: f.name, bytes: Array.from(bytes) });
          parseCacheRef.current.set(key, view);
          added.push({ id, name: f.name, ...fileExtra, view });
          setAuditLog((l) => [...l, auditEntry('附件解析', `${f.name} · ${view.status} · ${String(view.human ?? '').split('\n').slice(0, 2).join(' / ')}`)]);
        } catch (e) { added.push({ id, name: f.name, view: { status: 'error', human: String(e) } }); }
      }
      const next = [...attachmentsRef.current, ...added];
      attachmentsRef.current = next;
      setAttachments(next); await rebuildAttachmentState(next);
    } finally {
      if (hasPending) setAttachmentsParsing(false);
    }
  }
  function onDragEnter(e) {
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current += 1;
    setDragOver(true);
  }
  function onDragOver(e) {
    e.preventDefault();
    e.stopPropagation();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
  }
  function onDragLeave(e) {
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) setDragOver(false);
  }
  function onDrop(e) {
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current = 0;
    setDragOver(false);
    if (e.dataTransfer?.files?.length) registerFiles(e.dataTransfer.files);
  }
  function onPaste(e) {
    const items = [...(e.clipboardData?.items ?? [])];
    const files = items.filter((it) => it.kind === 'file').map((it) => it.getAsFile()).filter(Boolean);
    if (files.length) { e.preventDefault(); registerFiles(files); }
  }
  function rowKey(tier, row) { return `${tier}|${row.layer}`; }
  function toggleConfirm(tier, row) {
    const key = rowKey(tier.tier, row); const next = !confirmed[key];
    setConfirmed((c) => ({ ...c, [key]: next }));
    setAuditLog((l) => [...l, auditEntry(next ? '人工确认' : '取消确认', `${tier.label} · ${row.layer} · ${row.sku} × ${row.qty}`)]);
  }
  async function addCaseExperience(tier) {
    const solution = (tier.rows ?? []).map((r) => {
      const base = `${r.sku}×${r.qty}`;
      return r.assembly ? `${base}（${r.assembly}）` : base;
    }).join(',');
    const demandText = draft.trim() || attachmentHuman;
    const scene = String(answers.q_place ?? '').trim() || '清单人工修正';
    try {
      const r = await invoke('case_mutate', { action: 'add', caseId: '', scene, demandText, solution, note: `来自 ${tier.label} 清单人工修正后加入` });
      const ok = Boolean(r?.ok);
      setAuditLog((l) => [...l, auditEntry(ok ? '加入案例经验' : '加入案例经验失败', r?.message ?? String(r))]);
      if (ok) await loadLibrary();
    } catch (e) { setAuditLog((l) => [...l, auditEntry('加入案例经验未完成', String(e))]); }
  }
  async function saveOverride(tier, row, withCase = false) {
    const key = rowKey(tier.tier, row); const target = editingRow?.sku;
    if (!target) return;
    const canCase = canAddSkuCase(target, row.sku, rowOverrides[key] != null);
    const nextRowOverrides = { ...rowOverrides, [key]: target };
    setRowOverrides(nextRowOverrides);
    setEditingRow(null);
    setEditSuggestOpen(false);
    setEditWithCase(false);
    setAuditLog((l) => [...l, auditEntry('人工改型号', `${tier.label} · ${row.layer} · ${row.sku} → ${target}（已交 core 按本层硬约束复核）`)]);
    const p = await runPlan(planTextUsed || draft, false, null, null, { keepTier: true, patch: { rowOverrides: nextRowOverrides } });
    const updatedTier = p?.tiers?.find((t) => t.tier === tier.tier);
    const hit = updatedTier?.rows?.some((r) => r.layer === row.layer && r.sku === target);
    if (!hit) setRowOverrides((o) => { const n = { ...o }; delete n[key]; return n; });
    if (withCase) {
      if (!canCase) setAuditLog((l) => [...l, auditEntry('加入案例经验未完成', '系统原配清单未修改，不加入案例经验')]);
      else if (hit && updatedTier) await addCaseExperience(updatedTier);
      else setAuditLog((l) => [...l, auditEntry('加入案例经验未完成', '改型号未通过 core 复核')]);
    }
  }
  async function saveMissingOverride(tier, layer) {
    const target = editingRow?.sku;
    if (!target || !layer) return;
    const nextRowOverrides = { ...rowOverrides };
    // 缺口层人工指定一次，三档都用这台机器，避免用户每档重复选一遍。
    for (const t of (plan?.tiers ?? [tier])) nextRowOverrides[`${t.tier}|${layer}`] = target;
    setRowOverrides(nextRowOverrides);
    setEditingRow(null);
    setEditSuggestOpen(false);
    setEditSuggestIndex(0);
    setAuditLog((l) => [...l, auditEntry('人工指定型号', `${tier.label} · ${layer} → ${target}（人工补型，由 core 标明未满足项）`)]);
    const p = await runPlan(planTextUsed || draft, false, null, null, { keepTier: true, patch: { rowOverrides: nextRowOverrides } });
    const updatedTier = p?.tiers?.find((t) => t.tier === tier.tier);
    const hit = updatedTier?.rows?.some((r) => r.layer === layer && r.sku === target);
    if (!hit) {
      setRowOverrides((o) => {
        const n = { ...o };
        for (const t of (p?.tiers ?? plan?.tiers ?? [tier])) delete n[`${t.tier}|${layer}`];
        return n;
      });
      const why = (p?.notices ?? []).find((n) => n.includes('人工选型未完成') || n.includes('人工补型'));
      setExportMessage(why || `人工选型未生效：${target} 没进方案，请换一台成品型号再试`);
    }
  }
  async function exportExcel() {
    if (!selectedTier || exporting) return;
    setExporting(true);
    setExportMessage('');
    try {
      const now = new Date();
      const ymd = `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, '0')}${String(now.getDate()).padStart(2, '0')}`;
      const hasSourceTable = Boolean(String(attachmentSourceTableJson ?? '').trim() && String(attachmentSourceTableJson).trim() !== '[]');
      const sourceStem = String(attachmentSourceName ?? '').replace(/\.[^.]+$/, '').trim();
      const defaultName = hasSourceTable && sourceStem
        ? `${sourceStem}_${selectedTier.label}_${ymd}.xlsx`
        : `易配单${ymd}.xlsx`;
      const picked = await invoke('pick_save_excel_path', { defaultName });
      if (!picked) return;
      setExportPath(picked);
      const r = await invoke('export_plan_excel_with_refinement', {
        text: planTextUsed,
        tierKey: selectedTier.tier,
        path: picked,
        broadbandRates: submittedBroadbandRates,
        leasedRates: submittedLeasedRates,
        refinementJson: refinementPayload(),
        sourceTableJson: hasSourceTable ? attachmentSourceTableJson : '',
        sourceName: hasSourceTable ? attachmentSourceName : '',
        sourcePath: hasSourceTable ? attachmentSourcePath : '',
        sourceBytesB64: hasSourceTable ? attachmentSourceBytesB64 : '',
      });
      const out = typeof r === 'string' ? JSON.parse(r) : r;
      if (out?.ok) {
        const saved = out.path ?? picked;
        setExportMessage(hasSourceTable
          ? `已按上传原表填好并导出 Excel：${saved}${out.warning ? `（${out.warning}）` : ''}`
          : `已导出 Excel：${saved}${tierGapBlocked ? '（有缺口的层已标成待人工补选）' : ''}`);
        setAuditLog((l) => [...l, auditEntry(hasSourceTable ? '导出对外 Excel（原表填写）' : '导出对外 Excel', saved)]);
      } else {
        setExportMessage(out?.error || '导出失败');
      }
    } catch (e) {
      setExportMessage(`导出失败：${String(e)}`);
    } finally {
      setExporting(false);
    }
  }
  function changePriceSource(slot, value) {
    if (slot === 'unit') setPriceSourceUnit(writePriceSource(localStorage, 'unit', value));
    else setPriceSourceCost(writePriceSource(localStorage, 'cost', value));
  }
  function onDraftInput(e) {
    const v = e.target.value; setDraft(v);
    if (v !== parsedDraft) {
      invalidateDerivedState();
      setFlowStage(0);
    }
  }
  function handleFlowButton() {
    if (flowStage === 0) parseDemand();
    else if (flowStage === 1) reparseWithExternal(false);
    else reparseWithExternal(true);
  }
  function setAnswerNumber(id, e) { setAnswers((a) => ({ ...a, [id]: digitsOnly(e.target.value) })); }
  function setCount(kind, e) {
    const n = Math.max(0, Math.min(16, Number(digitsOnly(e.target.value)) || 0));
    if (kind === 'broadband') { setBroadbandCount(n); setBroadbandRates((r) => Array.from({ length: n }, (_, i) => r[i] ?? '1000')); }
    else { setLeasedCount(n); setLeasedRates((r) => Array.from({ length: n }, (_, i) => r[i] ?? '')); }
  }
  function rateValue(arr, i, def) { return arr[i] ?? def; }
  function setRate(kind, i, e) { const v = digitsOnly(e.target.value); if (kind === 'broadband') setBroadbandRates((a) => { const n = [...a]; n[i] = v; return n; }); else setLeasedRates((a) => { const n = [...a]; n[i] = v; return n; }); }
  function setOpenZoneCount(kind, raw) {
    const n = Math.max(0, Math.min(20, Number(digitsOnly(raw)) || 0));
    if (kind === 'indoor') { setRefineIndoorZones(String(n)); setRefineIndoorPeople((a) => Array.from({ length: n }, (_, i) => a[i] ?? '')); setRefineIndoorArea((a) => Array.from({ length: n }, (_, i) => a[i] ?? '')); }
    else { setRefineOutdoorZones(String(n)); setRefineOutdoorPeople((a) => Array.from({ length: n }, (_, i) => a[i] ?? '')); setRefineOutdoorArea((a) => Array.from({ length: n }, (_, i) => a[i] ?? '')); }
  }
  function setOpenZoneValue(kind, field, i, e) {
    const v = digitsOnly(e.target.value);
    const setter = kind === 'indoor' ? (field === 'people' ? setRefineIndoorPeople : setRefineIndoorArea) : (field === 'people' ? setRefineOutdoorPeople : setRefineOutdoorArea);
    setter((a) => { const n = [...a]; n[i] = v; return n; });
  }
  async function saveRefine() {
    if (generatingPlan) return;
    const s = refineScale.trim(); const a = refineArea.trim(); const n = refineNote.trim();
    const parts = [];
    if (s) parts.push(`终端规模 ${s}`);
    if (a) parts.push(`覆盖面积 ${a}㎡`);
    if (refineTier) parts.push(`无线层级 ${refineTier}`);
    if (refineBrand) parts.push(`品牌偏好 ${refineBrand}`);
    if (n) parts.push(`补充说明 ${n}`);
    let bb = [];
    if (broadbandCount > 0) {
      const rates = Array.from({ length: broadbandCount }, (_, i) => String(broadbandRates[i] ?? '1000').trim() || '1000');
      bb = rates;
      parts.push(`普通宽带 ${broadbandCount} 条（每条速率 ${rates.join(' / ')} Mbps）`);
    }
    let ll = [];
    if (leasedCount > 0) {
      const rates = Array.from({ length: leasedCount }, (_, i) => String(leasedRates[i] ?? '').trim());
      ll = rates;
      const shown = rates.map((v) => (v ? `${v} Mbps` : '未填'));
      parts.push(`专线 ${leasedCount} 条（每条速率 ${shown.join(' / ')}）`);
    }
    const net = [];
    if (activeNetScopes.includes('有线网')) {
      const v = refineWiredPoints.trim();
      net.push('有线网' + (v ? ` 点位数 ${v}` : ''));
    }
    if (activeNetScopes.includes('监控网')) {
      const v = refineCameraCount.trim();
      net.push('监控网' + (v ? ` 摄像头 ${v} 个` : ''));
    }
    if (activeNetScopes.includes('无线覆盖')) {
      const w = [];
      const rooms = refinePanelRooms.trim();
      const iz = Number(refineIndoorZones) || 0;
      const oz = Number(refineOutdoorZones) || 0;
      if (rooms && rooms !== '0') w.push(`单间 ${rooms} 间`);
      if (iz > 0) {
        const zs = Array.from({ length: Math.min(iz, refineIndoorPeople.length) }, (_, i) => `第${i + 1}个 人数 ${String(refineIndoorPeople[i] ?? '').trim()} / 面积 ${String(refineIndoorArea[i] ?? '').trim()}`);
        w.push(`室内开放区域 ${iz} 个（${zs.join('；')}）`);
      }
      if (oz > 0) {
        const zs = Array.from({ length: Math.min(oz, refineOutdoorPeople.length) }, (_, i) => `第${i + 1}个 人数 ${String(refineOutdoorPeople[i] ?? '').trim()} / 面积 ${String(refineOutdoorArea[i] ?? '').trim()}`);
        w.push(`室外开放区域 ${oz} 个（${zs.join('；')}）`);
      }
      net.push('无线覆盖' + (w.length ? ` ${w.join('、')}` : ''));
    }
    if (net.length) parts.push(`网络需求：${net.join('；')}`);
    const answeredCount = Object.values(answers).filter((v) => String(v ?? '').trim() !== '').length;
    if (answeredCount > 0) parts.push(`已答问题 ${answeredCount} 项`);
    const summary = parts.length ? `完善需求已保存：${parts.join('；')}` : '完善需求已保存（未填写补充项）';
    setSubmittedBroadbandRates(bb); setSubmittedLeasedRates(ll);
    setRefineSummary(summary);
    setAuditLog((l) => [...l, auditEntry('完善需求已保存', parts.join('；') || '无补充字段')]);
    const useExternalAttachment = externalOverridesAttachment && !draft.trim() && Boolean(externalReparseText());
    const omitAttachment = useExternalAttachment;
    const planText = useExternalAttachment ? externalReparseText() : draft;
    setGeneratingPlan(true);
    try {
      if (!attachmentDemandJson && draft.trim()) {
        try { const refreshed = await invoke('parse_demand_preview', { text: draft }); if (refreshed) setPreview(refreshed); } catch { /* 保持现有画像 */ }
      }
      const p = await runPlan(planText, omitAttachment, bb, ll);
      if (p) setFlowStage(2);
    } finally { setGeneratingPlan(false); }
  }
  async function deleteAutoRow(row) {
    if (!row.auto_added) return;
    const key = row.layer_key || row.layer;
    const nextExcluded = [...new Set([...excludedAutoLayers, key])];
    const patch = { excludedAutoLayers: nextExcluded, confirmed: {}, rowOverrides: {}, partOverridePayloads: {} };
    setExcludedAutoLayers(nextExcluded);
    setConfirmed({}); setRowOverrides({}); setPartOverrides({}); setPartOverridePayloads({});
    await runPlan(planTextUsed || draft, false, null, null, { keepTier: true, patch });
    setAuditLog((l) => [...l, auditEntry('删除自动补层', key)]);
  }
  function isChassisRow(row) { return String(row.assembly ?? '').startsWith('组合型整机：'); }
  function chassisSummaryText(chassis, engine, boardQty, psu, psuQty) {
    const boards = Object.entries(boardQty).filter(([, q]) => Number(q) > 0).sort(([a], [b]) => a.localeCompare(b));
    const parts = [`${chassis}×1`];
    if (engine) parts.push(`${engine}×1`);
    for (const [sku, q] of boards) parts.push(`${sku}×${q}`);
    if (psu) parts.push(`${psu}×${psuQty}`);
    return parts.join(' + ');
  }
  function chassisSummary() { return chassisSummaryText(chassisSelected, chassisEngine, chassisBoardQty, chassisPsu, chassisPsuQty); }
  async function prepareChassisEditor(tier, row) {
    const items = parseAssemblyItems(row.assembly);
    const chassis = items[0]?.[0] || row.sku;
    let engine = ''; let psu = ''; let psuQty = 1; const boardQty = {};
    try {
      const v = await invoke('chassis_parts', { chassis });
      for (const [sku, qty] of items.slice(1)) {
        if ((v.engines ?? []).some((e) => e.sku === sku)) engine = sku;
        else if ((v.boards ?? []).some((b) => b.sku === sku)) boardQty[sku] = Math.max(0, Math.min(16, Number(qty) || 0));
        else if ((v.psus ?? []).some((p) => p.sku === sku)) { psu = sku; psuQty = Math.max(1, Math.min(8, Number(qty) || 1)); }
      }
      psu = defaultChassisPsu(v.psus, psu);
      setChassisPartsView(v);
      setChassisSelected(chassis); setChassisEngine(engine); setChassisBoardQty(boardQty); setChassisPsu(psu); setChassisPsuQty(psuQty);
      setChassisBaseline(chassisSummaryText(chassis, engine, boardQty, psu, psuQty));
      setEditingParts({ key: rowKey(tier.tier, row), tier, row });
    } catch (e) { setToolMessage(`读取机框子件失败：${String(e)}`); }
  }
  async function onChassisChange(nextChassis) {
    setChassisSelected(nextChassis); setChassisEngine(''); setChassisBoardQty({}); setChassisPsu('');
    try {
      const v = await invoke('chassis_parts', { chassis: nextChassis });
      setChassisPartsView(v);
      // 换机箱后默认选中该机箱的第一个可选电源，用户不必自己想起配电源。
      setChassisPsu(defaultChassisPsu(v.psus, ''));
    } catch (e) { setToolMessage(String(e)); }
  }
  async function saveParts(tier, row, withCase = false) {
    if (!editingParts) return;
    const key = editingParts.key; const summary = chassisSummary();
    const boards = Object.entries(chassisBoardQty).filter(([, q]) => Number(q) > 0).map(([sku, qty]) => ({ sku, qty: Math.max(0, Math.min(16, Number(qty) || 0)) }));
    const payloadEntry = { tier: tier.tier, layer: row.layer, chassis: chassisSelected, engine: chassisEngine, boards, psu: chassisPsu, psu_qty: Math.max(1, Math.min(8, Number(chassisPsuQty) || 1)) };
    const nextPayloads = { ...partOverridePayloads, [key]: payloadEntry };
    setPartOverrides((o) => ({ ...o, [key]: summary }));
    setPartOverridePayloads(nextPayloads);
    setEditingParts(null);
    setAuditLog((l) => [...l, auditEntry('人工改子件', `${tier.label} · ${row.layer} · ${summary}（已交 core 校验组合边并重算成本）`)]);
    const p = await runPlan(planTextUsed || draft, false, null, null, { keepTier: true, patch: { partOverridePayloads: nextPayloads } });
    const notes = (p?.notices ?? []).filter((x) => x.includes('子件'));
    if (notes.length) setAuditLog((l) => [...l, ...notes.map((n) => auditEntry('core 复核', n))]);
    const rejected = notes.some((x) => x.includes('被拒') || x.includes('未生效'));
    if (rejected) {
      setPartOverrides((o) => { const n = { ...o }; delete n[key]; return n; });
      setPartOverridePayloads((o) => { const n = { ...o }; delete n[key]; return n; });
    }
    if (withCase) {
      const updatedTier = p?.tiers?.find((t) => t.tier === tier.tier);
      if (!rejected && updatedTier) await addCaseExperience(updatedTier);
      else setAuditLog((l) => [...l, auditEntry('加入案例经验未完成', '子件修改未通过 core 复核')]);
    }
  }
  async function runOfficialBackfill(sku) {
    if (backfillBusy) return;
    const initial = { phase: 'start', done: 0, total: 0, ok: 0, failed: 0, message: '正在准备从官网抓取参数…' };
    setBackfillBusy(true);
    setBackfillProgress(sku ? null : initial);
    if (sku) setOfficialMessage('正在准备从官网抓取参数…'); else setToolMessage('');
    try {
      const r = await invoke('run_official_backfill', { sku, apiBase: sourceApiBase });
      setBackfillProgress(null);
      if (sku) setOfficialMessage(r.message); else setToolMessage(r.message);
      setExportMessage(r.message);
      setAuditLog((l) => [...l, auditEntry(r.ok ? (sku ? '单型号官网补参' : '一键补参') : '官网补参失败', `${sku || '全部成品'} · ${r.message}`)]);
      if (r.ok) {
        await loadLibrary();
        if (modalSku && modalSku.sku === sku) {
          const op = await invoke('official_params', { sku }); setOfficialParams(op);
          if (!op.length) setOfficialMessage('官网没有返回可用参数');
        }
      }
    } catch (e) {
      setBackfillProgress(null);
      const msg = `补参失败：${String(e)}`;
      if (sku) setOfficialMessage(msg); else setToolMessage(msg);
      setExportMessage(msg);
    }
    finally { setBackfillBusy(false); }
  }
  async function changeSkuRole(sku, role) {
    try {
      const r = await invoke('update_sku_role', { sku, role });
      setToolMessage(r.message || '');
      if (r.ok) {
        setModalSku((m) => (m && m.sku === sku ? { ...m, role } : m));
        await loadLibrary();
      }
    } catch (e) { setToolMessage(`修改角色失败：${String(e)}`); }
  }
  async function openModalSku(s) {
    setModalSku(s); setModalRepairOpen(false); setToolMessage(''); setOfficialMessage(''); setOfficialParams([]);
    try { setOfficialParams(await invoke('official_params', { sku: s.sku })); }
    catch (e) { setOfficialMessage(`官网参数读取失败：${String(e)}`); }
  }
  async function pickQuotePath() {
    try {
      const picked = await invoke('pick_quote_file_path');
      if (picked) setQuotePath(picked);
    } catch (e) { setToolMessage(`选择报价单失败：${String(e)}`); }
  }
  async function runQuoteAutoBackfill(importMessage, newSkus) {
    if (backfillBusy) { setToolMessage(importMessage); setExportMessage(importMessage); return; }
    setBackfillBusy(true);
    setBackfillProgress({ phase: 'start', done: 0, total: 0, ok: 0, failed: 0, message: '报价单已导入，正在准备自动抓取官网参数…' });
    setToolMessage('');
    try {
      const r = await invoke('run_quote_auto_backfill', { newSkus, apiBase: sourceApiBase });
      setBackfillProgress(null);
      const msg = `${importMessage}；${r.message}`;
      setToolMessage(msg);
      setExportMessage(msg);
      setAuditLog((l) => [...l, auditEntry(r.ok ? '导入报价单自动补参' : '导入报价单自动补参中止', r.message)]);
      await loadLibrary();
    } catch (e) {
      setBackfillProgress(null);
      const msg = `${importMessage}；自动补参失败：${String(e)}`;
      setToolMessage(msg);
      setExportMessage(msg);
    } finally { setBackfillBusy(false); }
  }
  async function importQuoteFromPath() {
    const p = quotePath.trim(); if (!p) { setToolMessage('请先选择报价单文件'); return; }
    if (backfillBusy) { setToolMessage('官网补参进行中，请等完成后再导入报价单'); return; }
    try {
      const r = await invoke('import_quote_file', { path: p });
      if (r.ok) {
        setShowQuote(false);
        setQuotePath('');
        await loadLibrary();
        await runQuoteAutoBackfill(r.message, r.new_skus ?? []);
      } else {
        setToolMessage(r.message);
        setExportMessage(r.message);
      }
    } catch (e) {
      const msg = String(e);
      setToolMessage(msg);
      setExportMessage(msg);
    }
  }
  async function addSubstitutionRow() {
    try {
      const r = await invoke('add_substitution', { fromModel: subFrom, toModel: subTo, relation: subRelation, scope: subScope, note: subNote, confidence: 0, source: subSource });
      setSubMessage(r.message); if (r.ok) { setSubFrom(''); setSubTo(''); setSubNote(''); setSubSuggestOpen(false); setShowSubForm(false); await loadLibrary(); }
    } catch (e) { setSubMessage(String(e)); }
  }
  async function archiveSubstitutionRow(fromModel, toModel) {
    try {
      const r = await invoke('archive_substitution', { fromModel, toModel });
      setSubMessage(r.ok ? `已删除：${fromModel} → ${toModel}` : (r.message ?? String(r)));
      if (r.ok) await loadLibrary();
    } catch (e) { setSubMessage(String(e)); }
  }
  async function confirmDeleteSub() {
    const target = confirmSub; setConfirmSub(null);
    if (target) await archiveSubstitutionRow(target.from, target.to);
  }
  async function importSubstitutionsFile(e) {
    const f = e.currentTarget.files?.[0]; if (!f) return;
    try {
      const r = f.name.toLowerCase().endsWith('.xlsx')
        ? await invoke('import_substitutions_xlsx', { bytes: Array.from(new Uint8Array(await f.arrayBuffer())) })
        : await invoke('import_substitutions_csv', { csv: await f.text() });
      setSubMessage(r.message); if (r.ok) await loadLibrary();
    }
    catch (err) { setSubMessage(String(err)); } finally { e.currentTarget.value = ''; }
  }
  async function downloadSubstitutionTemplate() {
    try {
      const saved = await invoke('save_substitution_template_with_dialog', { defaultName: '替代关系模板.xlsx' });
      if (saved) setSubMessage(`模板已保存：${saved}`);
    } catch (e) { setSubMessage(`模板保存失败：${String(e)}`); }
  }
  async function pickSubstitutionNoticeFiles() {
    if (noticeBusy) return;
    setNoticeBusy(true);
    try {
      const paths = await invoke('pick_substitution_notice_files');
      if (!paths || paths.length === 0) return;
      const tablePaths = paths.filter((p) => /\.(xlsx|csv)$/i.test(p));
      const noticePaths = paths.filter((p) => !/\.(xlsx|csv)$/i.test(p));
      if (tablePaths.length) {
        const imported = await invoke('import_substitution_table_files', { paths: tablePaths });
        setSubMessage(imported.message);
        if (imported.ok) await loadLibrary();
      }
      if (noticePaths.length) {
        const r = await invoke('parse_substitution_notices', { paths: noticePaths });
        const warnings = r?.warnings ?? [];
        if (r?.candidates?.length) {
          setNoticeRows(r.candidates.map((c) => ({ ...c, checked: true })));
          setNoticeInfo({ message: r.message || `识别到 ${r.candidates.length} 条替代关系，请确认后入库。`, warnings });
          setShowNoticeDialog(true);
        } else {
          setSubMessage([tablePaths.length ? '' : (r?.message || '没有识别到替代关系。'), ...warnings].filter(Boolean).join(' '));
        }
      }
    } catch (e) {
      setSubMessage(`识别失败：${String(e)}`);
    } finally {
      setNoticeBusy(false);
    }
  }
  function updateNoticeRow(index, patch) {
    setNoticeRows((rows) => rows.map((row, i) => (i === index ? { ...row, ...patch } : row)));
  }
  async function confirmNoticeImport() {
    const picked = noticeRows.filter((r) => r.checked);
    if (picked.length === 0) { setSubMessage('请至少勾选一条替代关系。'); return; }
    setNoticeBusy(true);
    try {
      const items = picked.map(({ from_model, to_model, relation, scope, note, source }) => ({ from_model, to_model, relation, scope, note, source }));
      const r = await invoke('import_notice_substitutions', { items });
      setSubMessage(r.message ?? String(r));
      if (r.ok) {
        setShowNoticeDialog(false);
        setNoticeRows([]);
        await loadLibrary();
      }
    } catch (e) {
      setSubMessage(`公告替代关系入库失败：${String(e)}`);
    } finally {
      setNoticeBusy(false);
    }
  }
  async function importRulesFile(e) {
    const f = e.currentTarget.files?.[0]; if (!f) return;
    try {
      const text = await f.text(); let ok = 0; let bad = 0; const errors = [];
      for (const line of text.split(/\r?\n/).slice(1)) {
        const t = line.trim(); if (!t) continue;
        const idx = t.indexOf(','); if (idx <= 0) { bad++; continue; }
        const id = t.slice(0, idx).trim(); const rt = t.slice(idx + 1).trim().replace(/^"|"$/g, '');
        const r = await invoke('rule_mutate', { action: 'add', ruleId: id, text: rt });
        if (r.ok) ok++; else { bad++; errors.push(r.message); }
      }
      setRuleFileMessage(`规则导入：成功 ${ok} 条，失败 ${bad} 条${errors.length ? `（${errors[0]}）` : ''}`); await loadLibrary();
    } catch (err) { setRuleFileMessage(`规则导入失败：${String(err)}`); } finally { e.currentTarget.value = ''; }
  }
  async function saveOfficialSourceConfig() {
    try { const r = await invoke('save_official_source', { brandDomains: sourceDomains, apiBase: sourceApiBase }); setSourceMessage(r.message); if (r.ok) await loadSettings(); }
    catch (e) { setSourceMessage(String(e)); }
  }
  async function submitRule(action) {
    let ruleId = '';
    if (action === 'archive') {
      const text = ruleDraft.trim(); const hit = (library?.rules ?? []).find((r) => String(r.text ?? '').trim() === text);
      if (!hit) { setRuleMessage(text ? '未找到与输入内容完全一致的规则，无法归档' : '请先输入要归档的规则原文'); return; }
      ruleId = hit.rule_id;
    }
    try {
      const r = await invoke('rule_mutate', { action, ruleId, text: ruleDraft });
      setRuleMessage(r.message);
      if (action === 'validate') setValidatedRuleText(r.ok ? ruleDraft.trim() : '');
      if (action === 'add' && r.ok) setValidatedRuleText('');
      if (r.ok) await loadLibrary();
    } catch (e) { setRuleMessage(String(e)); }
  }
  async function deleteCaseRow(caseId) {
    if (!window.confirm(`删除后不可恢复，确定删除案例 ${caseId} 吗？`)) return;
    try { const r = await invoke('case_mutate', { action: 'delete', caseId, scene: '', demandText: '', solution: '', note: '' }); setRuleMessage(r.message); if (r.ok) await loadLibrary(); }
    catch (e) { setRuleMessage(String(e)); }
  }
  async function deleteRuleRow(ruleId) {
    if (!window.confirm(`删除后不可恢复，确定删除规则 ${ruleId} 吗？`)) return;
    try { const r = await invoke('rule_mutate', { action: 'delete', ruleId, text: '' }); setRuleMessage(r.message); if (r.ok) await loadLibrary(); }
    catch (e) { setRuleMessage(String(e)); }
  }
  async function adoptCase(caseId) {
    try { const r = await invoke('case_mutate', { action: 'adopt', caseId, scene: '', demandText: '', solution: '', note: '' }); setRuleMessage(r.message); if (r.ok) await loadLibrary(); }
    catch (e) { setRuleMessage(String(e)); }
  }
  function toggleMotion() { setMotion(writeFlag(localStorage, MOTION_KEY, !motion)); }
  async function runStrictValidation() {
    await loadSettings();
    let ok = settings?.model_integrity_ok;
    try { const s = await invoke('settings_snapshot'); ok = s?.model_integrity_ok; setSettings(s); } catch { /* ignore */ }
    if (ok) setValidateMessage('严格校验通过：内置本地模型完整可用，无需回落。');
    else { setValidateMessage('严格校验失败：已回落内置最小模型并记录本机审计。'); setAuditLog((l) => [...l, auditEntry('严格校验失败', '回落内置最小模型')]); }
    setStrict(true);
  }
  function toggleStrict() {
    const next = !strict; setStrict(next);
    if (next) runStrictValidation(); else setValidateMessage('严格校验已暂停（仅本机界面状态，不改变 core 口径）。');
  }
  function switchTab(next) {
    setTab(next);
    if (LIBRARY_TABS.includes(next) && !library) loadLibrary();
    if (next === 'settings' && !settings) loadSettings();
  }
  function persistSidebarWidth(width) {
    const next = Math.max(156, Math.min(320, Math.round(width)));
    setSidebarWidth(next);
    try { localStorage.setItem(SIDEBAR_WIDTH_KEY, String(next)); } catch { /* 本地记忆不可用 */ }
  }
  function startResize(e) {
    e.preventDefault();
    const startX = e.clientX; const startWidth = sidebarWidth;
    let latest = startWidth;
    const move = (ev) => { latest = Math.max(156, Math.min(320, startWidth + (ev.clientX - startX))); setSidebarWidth(latest); };
    const up = () => {
      window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up);
      try { localStorage.setItem(SIDEBAR_WIDTH_KEY, String(Math.round(latest))); } catch { /* 本地记忆不可用 */ }
    };
    window.addEventListener('pointermove', move); window.addEventListener('pointerup', up);
  }
  async function onBackgroundPicked(file) {
    if (!file) return;
    setBgMessage('');
    try {
      const dataUrl = await new Promise((resolve, reject) => {
        const fr = new FileReader();
        fr.onload = () => resolve(String(fr.result ?? ''));
        fr.onerror = () => reject(fr.error ?? new Error('读取图片失败'));
        fr.readAsDataURL(file);
      });
      if (!dataUrl.startsWith('data:image/')) throw new Error('请选择图片文件');
      const mime = dataUrl.slice(5, dataUrl.indexOf(';'));
      const ext = ({ 'image/png': 'png', 'image/jpeg': 'jpg', 'image/webp': 'webp', 'image/gif': 'gif', 'image/bmp': 'bmp' })[mime];
      if (!ext) throw new Error('仅支持 PNG / JPEG / WebP / GIF / BMP 图片');
      const saved = await invoke('save_custom_background', { dataUrl, ext });
      setCustomBg(String(saved ?? dataUrl));
      setBgMessage('背景已保存到本机，重启后保留。');
    } catch (e) { setBgMessage(`背景保存失败：${String(e)}`); }
  }
  async function clearBackground() {
    setBgMessage('');
    try { await invoke('clear_custom_background'); setCustomBg(''); setBgMessage('背景已清除。'); }
    catch (e) { setBgMessage(`清除背景失败：${String(e)}`); }
  }
  useEffect(() => {
    loadExternalCli(true); loadCore(); loadSettings(); loadLibrary(); loadLocalLlm();
    let alive = true;
    invoke('load_custom_background').then((bg) => { if (alive && bg) setCustomBg(String(bg)); }).catch(() => { /* 无已存背景 */ });
    setPriceSourceUnit(readPriceSource(localStorage, 'unit')); setPriceSourceCost(readPriceSource(localStorage, 'cost'));
    setMotion(readFlag(localStorage, MOTION_KEY, true));
    try {
      const cw = JSON.parse(localStorage.getItem(COL_WIDTHS_KEY) || 'null');
      if (cw && typeof cw === 'object') setColWidths({ ...DEFAULT_COLS, ...cw });
    } catch { /* 本地记忆不可用 */ }
    const onKey = (ev) => {
      if (!(ev.metaKey || ev.ctrlKey)) return;
      if (ev.key === '1') { ev.preventDefault(); switchTab('plan'); }
      else if (ev.key === '2') { ev.preventDefault(); switchTab('specs'); }
      else if (ev.key === '3') { ev.preventDefault(); switchTab('subs'); }
      else if (ev.key === '4') { ev.preventDefault(); switchTab('cases'); }
      else if (ev.key === '5') { ev.preventDefault(); switchTab('settings'); }
    };
    window.addEventListener('keydown', onKey);
    return () => { alive = false; window.removeEventListener('keydown', onKey); };
  }, []);
  useEffect(() => {
    let disposed = false;
    let unlisten = null;
    listen('official-backfill-progress', (event) => {
      const p = event?.payload || {};
      if (String(p.sku ?? '').trim()) {
        if (p.message) setOfficialMessage(p.message);
      } else {
        setBackfillProgress(p);
      }
    }).then((off) => { if (disposed) off(); else unlisten = off; }).catch(() => { /* 非 Tauri 环境不订阅进度 */ });
    return () => { disposed = true; if (unlisten) unlisten(); };
  }, []);
  useEffect(() => {
    let disposed = false;
    let unlisten = null;
    listen('open-about', () => setAboutOpen(true))
      .then((off) => { if (disposed) off(); else unlisten = off; })
      .catch(() => { /* 非 Tauri 环境不订阅菜单事件 */ });
    return () => { disposed = true; if (unlisten) unlisten(); };
  }, []);
  useEffect(() => {
    let disposed = false;
    let unlisten = null;
    getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === 'leave') { setDragOver(false); return; }
      if (tabsRef.current?.tab !== 'plan') { setDragOver(false); return; }
      if (p.type === 'enter' || p.type === 'over') { setDragOver(true); return; }
      if (p.type === 'drop') {
        setDragOver(false);
        if (p.paths?.length) dropHandlerRef.current?.(p.paths);
      }
    }).then((off) => { if (disposed) off(); else unlisten = off; }).catch(() => { /* 非 Tauri 环境不启用原生拖放 */ });
    return () => { disposed = true; if (unlisten) unlisten(); };
  }, []);
  useLayoutEffect(() => {
    const host = primaryNavRef.current;
    // 玻璃模式一级导航每项为独立官方 GlassButton（原生动效与官方选中色过渡），不叠自绘滑动指示器；仅关闭玻璃（flat）保留。
    if (!host || surface !== 'flat') {
      setNavIndicator((prev) => (prev.opacity === 0 ? prev : { ...prev, opacity: 0 }));
      return undefined;
    }
    const measure = () => {
      const target = tab === 'settings' ? null : host.querySelector(`[data-nav-key="${tab}"]`);
      if (!target) {
        setNavIndicator((prev) => (prev.opacity === 0 ? prev : { ...prev, opacity: 0 }));
        return;
      }
      const hostRect = host.getBoundingClientRect();
      const rect = target.getBoundingClientRect();
      const next = {
        x: Math.round((rect.left - hostRect.left) * 100) / 100,
        y: Math.round((rect.top - hostRect.top) * 100) / 100,
        width: Math.round(rect.width * 100) / 100,
        height: Math.round(rect.height * 100) / 100,
        opacity: 1,
      };
      setNavIndicator((prev) => (prev.x === next.x && prev.y === next.y && prev.width === next.width && prev.height === next.height && prev.opacity === next.opacity ? prev : next));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    host.querySelectorAll('[data-nav-key]').forEach((el) => observer.observe(el));
    window.addEventListener('resize', measure);
    const raf = requestAnimationFrame(measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measure);
      cancelAnimationFrame(raf);
    };
  }, [tab, collapsed, surface, sidebarWidth]);

  // D-915 残余：官方 GlassTabs 不透传 title；折叠玻璃态由外层补原生 tooltip（与 flat 对齐，不改官方组件）。
  useLayoutEffect(() => {
    const host = primaryNavRef.current;
    if (!host || surface !== 'glass') return;
    host.querySelectorAll('.ui-nav-tabs > button').forEach((btn, i) => {
      const item = NAV_ITEMS[i];
      if (item) btn.setAttribute('title', item.label);
    });
  }, [tab, collapsed, surface, sidebarWidth]);
  useEffect(() => {
    if (!editingRow) return undefined;
    const onDown = (ev) => { if (editAcRef.current && !editAcRef.current.contains(ev.target)) setEditSuggestOpen(false); };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [editingRow]);
  function startColResize(key, e) {
    e.preventDefault(); e.stopPropagation();
    const startX = e.clientX; const startW = colWidths[key] ?? 120; const [min, max] = COL_LIMITS[key] ?? [60, 420];
    const move = (ev) => setColWidths((cw) => ({ ...cw, [key]: Math.max(min, Math.min(max, startW + ev.clientX - startX)) }));
    const up = () => { window.removeEventListener('pointermove', move); window.removeEventListener('pointerup', up); };
    window.addEventListener('pointermove', move); window.addEventListener('pointerup', up);
  }
  useEffect(() => { try { localStorage.setItem(COL_WIDTHS_KEY, JSON.stringify(colWidths)); } catch { /* ignore */ } }, [colWidths]);

  const flowTitle = externalWorking ? '正在重构…' : flowStage === 0 ? '解析需求' : flowStage === 1 ? '外部模型重构' : '智能重构方案';
  const flowDisabled = externalWorking || (flowStage === 0 ? !(draft.trim() || attachmentDemandJson) : !((externalCli?.active || localLlmEnabled) && externalReparseText()));
  const topState = plan ? `清单 ${selectedTier?.rows?.length ?? 0} 行 · ${tierGapBlocked ? '有缺口' : '可核对'}` : preview?.lines?.length ? `需求 ${statusLabel(preview.status)}` : '等待解析';
  const extParts = (line) => String(line ?? '').split(/(【[^】]+】)/g).map((p, i) => (p.startsWith('【') && p.endsWith('】') ? <span key={i} className="step-key">{p.slice(1, -1)}</span> : <span key={i}>{p}</span>));
  const extProviders = [
    { id: 'doubao', name: '豆包 CLI', logo: doubaoLogo },
    { id: 'workbuddy', name: 'WorkBuddy CLI', logo: workbuddyLogo },
  ];
  const externalProviderStatus = (id) => {
    const p = externalCli?.providers?.find?.((x) => x.id === id || x.provider === id) ?? externalCli?.[id] ?? null;
    const installed = p?.installed ?? externalCli?.[`${id}_installed`] ?? false;
    const loggedIn = p?.logged_in ?? p?.loggedIn ?? externalCli?.[`${id}_logged_in`] ?? false;
    const version = p?.version ?? externalCli?.[`${id}_version`] ?? '';
    const statusText = p?.status_text ?? p?.statusText ?? externalCli?.[`${id}_status_text`] ?? '';
    const name = p?.name ?? '';
    return { installed, loggedIn, version, statusText, name };
  };
  const edgeTier = selectedTier;
  const editCandidates = fuzzyFilterSkus((library?.skus ?? []).filter((s) => (s.role ?? 'finished') === 'finished'), editQuery, '', 10000);
  const pickEditSku = (s) => {
    setEditQuery(s.sku);
    setEditingRow((r) => (r ? { ...r, sku: s.sku, picked: true } : r));
    setEditSuggestOpen(false);
    setEditSuggestIndex(0);
  };
  const subToMatches = fuzzyFilterSkus(library?.skus ?? [], subTo, '', 10000);
  const subToCandidates = subToMatches.slice(0, 20);
  const pickSubToSku = (s) => {
    setSubTo(s.sku);
    setSubSuggestOpen(false);
    setSubSuggestIndex(0);
  };
  const skuRows = filteredSkus;
  const quotableCount = (library?.skus ?? []).filter((s) => Number(s.price) > 0).length;
  useEffect(() => {
    const el = libTableRef.current;
    if (!el) return undefined;
    const update = () => setLibTableW(el.clientWidth);
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [tab, library?.available]);
  const specFixedW = colWidths.sku + colWidths.role + colWidths.unit + colWidths.cost + colWidths.status + colWidths.manual + colWidths.hot;
  const specNameW = libTableW > 0 ? Math.max(colWidths.name, libTableW - specFixedW) : colWidths.name;
  const specTableW = specFixedW + specNameW;
  const totalManual = (library?.skus ?? []).filter((s) => hasManualEntry(s)).length;
  const missingOfficial = (library?.skus ?? []).filter((s) => s.role === 'finished' && !s.official_param_count).length;

  return (
    <div className={`app ${motion ? '' : 'reduce-motion'}`} data-ui="UI-S10">
      {customBg && (
        <div className="ambient custom" aria-hidden="true" style={{ backgroundImage: `url(${customBg})` }} />
      )}

      <div role="complementary" aria-label="侧边导航" className={`sidebar rounded-[16px] ${collapsed ? 'collapsed' : ''}`} data-ui="UI-G02" style={{ width: collapsed ? 62 : sidebarWidth }}>
        <div className="side-head">
          {!collapsed && <span className="brand-name">ICT WorkBench</span>}
          <button type="button" className="side-nav-btn side-collapse" onClick={() => setCollapsed((c) => !c)} aria-label="折叠侧栏" title="折叠侧栏">
            <Icon name={collapsed ? 'sidebar-right' : 'sidebar-left'} size={collapsed ? 18 : 14} />
          </button>
        </div>
        <nav className="side-nav" data-ui="UI-G01" aria-label="一级导航">
          <div className={`side-primary ${collapsed ? 'is-collapsed' : ''}`} ref={primaryNavRef}>
            {surface === 'glass' ? (
              <UITabs
                aria-label="一级导航项"
                className="ui-nav-tabs"
                orientation="vertical"
                size={collapsed ? 'md' : 'lg'}
                highlightClassName="bg-[var(--app-accent)]!"
                value={tab === 'settings' ? null : tab}
                onValueChange={switchTab}
                options={NAV_ITEMS.map((item) => ({
                  value: item.id,
                  label: collapsed ? '' : item.label,
                  icon: <Icon name={item.icon} size={20} />,
                  'aria-label': item.label,
                  title: item.label,
                }))}
              />
            ) : (
              <UINavGroup orientation="vertical" aria-label="一级导航项">
                {NAV_ITEMS.map((item) => (
                  <UINavItem key={item.id} active={tab === item.id} data-nav-key={item.id} onClick={() => switchTab(item.id)} aria-current={tab === item.id ? 'page' : undefined} aria-label={item.label} title={item.label}>
                    <Icon name={item.icon} size={20} />{!collapsed && <span className="side-label">{item.label}</span>}
                  </UINavItem>
                ))}
              </UINavGroup>
            )}
            {surface === 'flat' && (
              <span className="side-indicator primary-indicator" aria-hidden="true" data-active={tab === 'settings' ? 'none' : tab} style={{ transform: `translate3d(${navIndicator.x}px, ${navIndicator.y}px, 0)`, width: navIndicator.width, height: navIndicator.height, opacity: navIndicator.opacity }} />
            )}
          </div>
        </nav>
        <div className="sidebar-foot">
          <div className="foot-info">
            <div className="foot-model" data-ui="UI-G06" title={localLlmEnabled ? `本机大模型：${localLlmModel}（本机地址，无云端调用）` : '内置模型随软件提供，不需要联网，也不用填账号口令'}><span className={`status-dot ${settings?.model_integrity_ok === true || localLlmEnabled ? 'ok' : 'warn'}`} /><span>{localLlmEnabled ? `模型：本机 ${localLlmModel || '大模型'}` : '模型：内置 Qwen3.5-0.8B'}</span></div>
            {!collapsed && <div className="copyright">© 姜同学 · v{settings?.core_version ?? '0.1.0'} · <a href={PROJECT_SITE_URL} onClick={openProjectSite} title={PROJECT_SITE_URL}>项目官网</a></div>}
          </div>
          <button type="button" className={`side-nav-btn gear-btn ${tab === 'settings' ? 'active' : ''}`} data-ui="UI-G05" onClick={() => switchTab('settings')} title="设置" aria-label="设置"><Icon name="settings" size={collapsed ? 25 : 21} /></button>
        </div>
        {!collapsed && (
          <div className="sidebar-resizer" role="separator" aria-orientation="vertical" aria-label="拖动调整侧栏宽度" title="拖动调整侧栏宽度；双击恢复默认"
            onPointerDown={startResize} onDoubleClick={() => persistSidebarWidth(DEFAULT_SIDEBAR_WIDTH)} />
        )}
      </div>

      <main className="main">
        {tab === 'plan' && (
          <div className="plan-page">
            <div className="topbar rounded-[13px]" role="banner" data-ui="UI-G04">
              <div className="top-left">
                <span className="top-check"><Icon name="check" size={7} /></span>
                <span className="top-strong">需求</span>
                <span className="top-pill">{plan ? '已生成' : flowStage >= 1 ? '已解析' : '待解析'}</span>
                <span className="top-sep">›</span>
                <span className="top-blue-dot" />
                <span className="top-strong mint">清单 {selectedTier?.rows?.length ?? 0} 行</span>
                <span className="top-sub">{plan ? (tierGapBlocked ? '有缺口' : '可核对') : flowStage >= 1 ? '待完善' : '等待解析'}</span>
              </div>
              <div className="top-right">
                <Icon name="clock" size={12} />
                <span>{plan ? '解析完成' : flowStage >= 1 ? '待完善' : '等待解析'}</span>
                {reviewState && <span className={`top-pill ${reviewState.tone}`}>{reviewState.text}</span>}
                <Btn className="top-export" data-ui="UI-P08" data-ready={selectedTier ? 'true' : 'false'} disabled={!selectedTier || exporting} title={tierGapBlocked ? '有缺口也能导出，表里会把缺口层标成待人工补选' : undefined} onClick={exportExcel}><Icon name="upload" size={10} />{exporting ? '导出中…' : '导出 Excel'}</Btn>
              </div>
            </div>

            <div className="plan-body">
              <section className="ingest-col">
                <h2 className="col-title">需求接入</h2>
                <div
                  className="ingest-card rounded-[14px]"
                  data-ui="UI-P01"
                  onDragEnter={onDragEnter}
                  onDragOver={onDragOver}
                  onDragLeave={onDragLeave}
                  onDrop={onDrop}
                >
                  <div className="attach-row">
                    <Icon name="doc" size={14} />
                    <span className="attach-text">粘贴或拖拽文本 / 图片 / 文件</span>
                    <UIButton asChild material="tinted" size="sm" className={`lg-btn glass-file-btn ${externalWorking ? 'disabled' : ''}`}>
                      <label>
                        选择文件
                        <input type="file" multiple onChange={(e) => { registerFiles(e.target.files); e.currentTarget.value = ''; }} aria-label="选择图片或文件" />
                      </label>
                    </UIButton>
                  </div>
                  <div className={`demand-box ${dragOver ? 'drag' : ''}`} onDragEnter={onDragEnter} onDragOver={onDragOver} onDragLeave={onDragLeave} onDrop={onDrop}>
                    <textarea
                      value={draft}
                      onChange={onDraftInput}
                      onPaste={onPaste}
                      onDragEnter={onDragEnter}
                      onDragOver={onDragOver}
                      onDragLeave={onDragLeave}
                      onDrop={onDrop}
                      aria-label="需求文本"
                      placeholder="例如：24 口千兆接入交换机 2 台，需 PoE 供电，端口数不少于 24，带机量约 30…"
                    />
                  </div>
                  {attachments.length > 0 && (
                    <div className="file-chips">
                      {attachments.map((item) => (
                        <span className="chip" key={item.id}>
                          <span className={`chip-dot ${item.view?.status === 'parsed' ? 'ok' : 'warn'}`} />
                          {item.name}
                          <button type="button" className="chip-del" onClick={async () => { const next = attachments.filter((a) => a.id !== item.id); attachmentsRef.current = next; setAttachments(next); await rebuildAttachmentState(next); }} aria-label="移除附件">×</button>
                        </span>
                      ))}
                    </div>
                  )}
                  {attachmentsParsing && <div className="attach-parsing"><span className="spinner" />正在解析附件…</div>}
                  {attachmentMessage && <p className="hintline tight">{humanizeMessage(attachmentMessage)}</p>}
                  {previewError && <p className="blocker" role="alert">解析调用失败：{humanizeMessage(previewError)}</p>}
                  <div className="hairline" />
                  <div className="flow-row">
                    <div className="gate-block">
                      {plan ? (
                        <div className="gate-done">方案已生成；不满意可点右侧 <Icon name="play" size={10} /></div>
                      ) : (
                        <div className="gate-text">{flowStage >= 1 ? '解析结果已填入下方完善需求；确认后可直接生成方案，也可用外部模型重构' : '配单前置条件未满足：请先粘贴并解析需求'}</div>
                      )}
                      <div className="gate-track"><div className={`gate-fill ${plan || flowStage >= 1 ? 'ok' : ''}`} style={{ width: `${Math.max(4, progress * 100)}%` }} /></div>
                      {refineSummary && <div className="gate-summary">{refineSummary}</div>}
                    </div>
                    <Btn primary className="flow-btn" data-ui={flowStage >= 1 ? 'UI-P10-ext' : 'UI-P10'} disabled={flowDisabled} onClick={handleFlowButton}>{flowTitle}</Btn>
                  </div>
                  {flowStage >= 1 && !externalCli?.active && !localLlmEnabled && (
                    <div className="ext-hint-row">
                      <span data-ui="UI-P10-ext-hint">未启用大模型 CLI 或本机大模型：重新解析暂不可用，请先到设置 → 智能解析中启用，或在「接入本机大模型」中接入。</span>
                      <Btn onClick={() => switchTab('settings')}>去设置开启</Btn>
                    </div>
                  )}
                  {extMessage && <p className="hintline accent">{humanizeMessage(extMessage)}</p>}
                  <div className="hairline" />
                  <div className="refine" data-ui="UI-P04" aria-label="需求补填问题">
                    <div className="refine-title">完善需求 · 补足基本信息</div>
                    <div className="refine-scroll">
                      <div className="refine-question-wrap rounded-[12px]">
                        {activeQuestions.length === 0 && <span className="muted tiny">暂无待补问题。</span>}
                        {activeQuestions.map((q) => (
                          <div className="q-card rounded-[10px]" key={q.id}>
                            {(q.options ?? []).length === 0 ? (
                              <div className="inline-field"><span>{q.text}</span><GInput value={answers[q.id] ?? ''} onChange={(e) => setAnswerNumber(q.id, e)} aria-label={q.text} /></div>
                            ) : (
                              <>
                                <div className="q-title">{q.id === 'q_place' ? '场景' : q.text}</div>
                                <div className="qopts">
                                  {q.options.map((opt) => (
                                    <UIButton key={opt} size="sm" material={answers[q.id] === opt ? 'tinted' : 'clear'} className={`lg-btn qopt ${answers[q.id] === opt ? 'active' : ''}`} onClick={() => setAnswers((a) => ({ ...a, [q.id]: opt }))}>{opt}</UIButton>
                                  ))}
                                </div>
                              </>
                            )}
                          </div>
                        ))}
                        <div className="net-card rounded-[10px]">
                          <div className="inline-row">
                            <div className="inline-field flex1 between"><span>有线点位</span><GInput className="tiny" placeholder="120" value={refineWiredPoints} onChange={(e) => setRefineWiredPoints(digitsOnly(e.target.value))} aria-label="有线点位" /></div>
                            <div className="inline-field flex1 between"><span>摄像头个数</span><GInput className="tiny" placeholder="24" value={refineCameraCount} onChange={(e) => setRefineCameraCount(digitsOnly(e.target.value))} aria-label="摄像头个数" /></div>
                          </div>
                          <div className="inline-row">
                            <div className="inline-field flex1 between"><span>总终端数</span><GInput className="tiny" placeholder="200" value={refineScale} onChange={(e) => setRefineScale(digitsOnly(e.target.value))} aria-label="总终端数" /></div>
                            <div className="inline-field flex1 between"><span>单间数</span><NumStepper textOnly value={refinePanelRooms} onChange={setRefinePanelRooms} suffix="间" max={9999} ariaLabel="单间数" /></div>
                          </div>
                          <div className="zone-cols">
                              <div className="zone-col">
                                <div className="inline-field between"><span>室内开放区域</span><NumStepper textOnly value={refineIndoorZones} onChange={(v) => setOpenZoneCount('indoor', v)} suffix="个" max={20} ariaLabel="室内开放区域个数" /></div>
                                {refineIndoorPeople.map((_, i) => (
                                  <div className="zone-entry" key={i}>
                                    <div className="zone-entry-label">第{i + 1}个覆盖人数和面积</div>
                                    <div className="zone-entry-inputs">
                                      <span className="unit-input"><GInput className="tiny" placeholder="80" value={refineIndoorPeople[i]} onChange={(e) => setOpenZoneValue('indoor', 'people', i, e)} /><em>人</em></span>
                                      <span className="unit-input"><GInput className="tiny" placeholder="300" value={refineIndoorArea[i]} onChange={(e) => setOpenZoneValue('indoor', 'area', i, e)} /><em>㎡</em></span>
                                    </div>
                                  </div>
                                ))}
                              </div>
                              <div className="zone-col">
                                <div className="inline-field between"><span>室外开放区域</span><NumStepper textOnly value={refineOutdoorZones} onChange={(v) => setOpenZoneCount('outdoor', v)} suffix="个" max={20} ariaLabel="室外开放区域个数" /></div>
                                {refineOutdoorPeople.map((_, i) => (
                                  <div className="zone-entry" key={i}>
                                    <div className="zone-entry-label">第{i + 1}个覆盖人数和面积</div>
                                    <div className="zone-entry-inputs">
                                      <span className="unit-input"><GInput className="tiny" placeholder="50" value={refineOutdoorPeople[i]} onChange={(e) => setOpenZoneValue('outdoor', 'people', i, e)} /><em>人</em></span>
                                      <span className="unit-input"><GInput className="tiny" placeholder="500" value={refineOutdoorArea[i]} onChange={(e) => setOpenZoneValue('outdoor', 'area', i, e)} /><em>㎡</em></span>
                                    </div>
                                  </div>
                                ))}
                              </div>
                            </div>
                          <div className="hairline" />
                          <div className="zone-cols">
                            <div className="zone-col">
                              <div className="inline-field between"><span>普通宽带</span><NumStepper textOnly value={String(broadbandCount)} onChange={(v) => setCount('broadband', { target: { value: v } })} suffix="条" max={16} ariaLabel="普通宽带条数" /></div>
                              {broadbandRates.slice(0, broadbandCount).map((r, i) => (
                                <div className="rate-row" key={i}><span>{i + 1} 条</span><span className="unit-input"><GInput className="tiny" value={r} onChange={(e) => setRate('broadband', i, e)} /><em>M</em></span></div>
                              ))}
                            </div>
                            <div className="zone-col">
                              <div className="inline-field between"><span>专线</span><NumStepper textOnly value={String(leasedCount)} onChange={(v) => setCount('leased', { target: { value: v } })} suffix="条" max={16} ariaLabel="专线条数" /></div>
                              {leasedRates.slice(0, leasedCount).map((r, i) => (
                                <div className="rate-row" key={i}><span>{i + 1} 条</span><span className="unit-input"><GInput className="tiny" value={r} placeholder="100" onChange={(e) => setRate('leased', i, e)} /><em>M</em></span></div>
                              ))}
                            </div>
                          </div>
                          <div className="hairline" />
                          <div className="note-field"><label>补充说明</label><GInput placeholder="如：核心层需冗余、楼层信息点各 20 个…" value={refineNote} onChange={(e) => setRefineNote(e.target.value)} /></div>
                        </div>
                      </div>
                    </div>
                    <div className="refine-foot">
                      <Btn primary disabled={!canSaveRefine || generatingPlan} onClick={saveRefine} title={!canSaveRefine ? '请先解析需求，或在下方填写至少一项补充内容' : ''}>{generatingPlan ? '正在生成方案…' : '保存并生成方案'}</Btn>
                    </div>
                  </div>
                </div>
              </section>

              <section className="result-col">
                <div className="col-title">配单结果与待确认事项 {reviewState && <span className={`pill ${reviewState.tone}`}>{reviewState.text}</span>}</div>
                <div className="result-card rounded-[14px]" data-ui="UI-P05" aria-label="三档方案">
                  <div className="tier-block">
                    <div className="tier-cards">
                      {(plan?.tiers?.length ? plan.tiers : [
                        { tier: 'economy', label: '经济方案' },
                        { tier: 'balanced', label: '均衡方案' },
                        { tier: 'performance', label: '性能方案' },
                      ]).map((t) => {
                        const selected = plan ? activeTier === t.tier : t.tier === 'balanced';
                        return (
                          <UIButton key={t.tier} size="lg" material={selected ? 'tinted' : 'clear'} className={`lg-btn tier-card ${selected ? 'selected' : ''}`} onClick={() => { if (plan) { setActiveTier(t.tier); setExportPath(exportTargetName(t.tier)); } }} disabled={!plan}>
                            <span className="tier-card-content">
                              <span className="tier-name">{t.label}{selected && <span className="current-badge">当前</span>}</span>
                              <span className="tier-cost">{plan ? `成本价 ¥ ${money(t.total_cost ?? t.totalCost)}` : '¥ — · 待解析'}</span>
                            </span>
                          </UIButton>
                        );
                      })}
                    </div>
                    {plan && selectedTier && (
                      <>
                        {selectedTier.blockers?.length > 0 && <div className="tier-note warn">阻断：{selectedTier.blockers.join('；')}</div>}
                        {selectedTier.missing?.length > 0 && (
                          <div className="tier-note gap-note">
                            <span className="gap-title">缺口：</span>
                            {(selectedTier.missing_lines?.length ? selectedTier.missing_lines : selectedTier.missing.map((layer) => ({ layer, qty: null }))).map((m) => {
                              const mk = `missing|${selectedTier.tier}|${m.layer}`;
                              const editing = editingRow?.key === mk;
                              return (
                                <span className="gap-line" key={m.layer}>
                                  <span>{m.layer}{m.qty != null ? ` ×${m.qty}` : ''}</span>
                                  <button
                                    type="button"
                                    className={`gap-pick ${editing ? 'on-blue' : ''}`}
                                    title="从报价单里人工指定一台成品型号补进这一层"
                                    onClick={() => {
                                      if (editing) { setEditingRow(null); setEditSuggestOpen(false); return; }
                                      setEditingRow({ key: mk, sku: '', picked: false, missing: true, layer: m.layer });
                                      setEditQuery('');
                                      setEditSuggestIndex(0);
                                      setEditSuggestOpen(true);
                                    }}
                                  >{editing ? '收起' : '人工选型'}</button>
                                </span>
                              );
                            })}
                          </div>
                        )}
                        {editingRow?.missing && editingRow.key === `missing|${selectedTier.tier}|${editingRow.layer}` && (
                          <div className="edit-panel gap-edit-panel">
                            <div className="edit-row">
                              <div className="ac-wrap" ref={editAcRef}>
                                <GInput
                                  className="ac-input"
                                  value={editQuery}
                                  placeholder="搜索型号 / 系列 / 描述（支持模糊匹配）"
                                  autoComplete="off"
                                  spellCheck={false}
                                  autoFocus
                                  role="combobox"
                                  aria-expanded={editSuggestOpen}
                                  aria-controls="missing-sku-suggestions"
                                  aria-autocomplete="list"
                                  onChange={(e) => {
                                    const v = e.target.value;
                                    setEditQuery(v);
                                    setEditingRow((r) => (r ? { ...r, sku: '', picked: false } : r));
                                    setEditSuggestOpen(true);
                                    setEditSuggestIndex(0);
                                  }}
                                  onFocus={(e) => { setEditSuggestOpen(true); setEditSuggestIndex(0); e.currentTarget.select(); }}
                                  onKeyDown={(e) => {
                                    if (e.key === 'ArrowDown') {
                                      e.preventDefault(); setEditSuggestOpen(true);
                                      setEditSuggestIndex((i) => Math.min(i + 1, Math.max(0, editCandidates.length - 1)));
                                    } else if (e.key === 'ArrowUp') {
                                      e.preventDefault(); setEditSuggestIndex((i) => Math.max(i - 1, 0));
                                    } else if (e.key === 'Enter') {
                                      if (editSuggestOpen && editCandidates[editSuggestIndex]) { e.preventDefault(); pickEditSku(editCandidates[editSuggestIndex]); }
                                    } else if (e.key === 'Escape') {
                                      setEditSuggestOpen(false);
                                    }
                                  }}
                                />
                                {editSuggestOpen && (
                                  <div className="ac-list rounded-[10px]" id="missing-sku-suggestions" role="listbox">
                                    <div className="ac-count">共 {editCandidates.length} 个成品型号{editingRow.picked ? ` · 当前：${editingRow.sku}` : ''}</div>
                                    {editCandidates.length === 0 ? (
                                      <div className="ac-empty">没有匹配的型号</div>
                                    ) : (
                                      <>
                                        <div className="ac-head" aria-hidden="true"><span>型号</span><span>成本价</span></div>
                                        {editCandidates.map((s, i) => (
                                          <button
                                            type="button"
                                            role="option"
                                            aria-selected={i === editSuggestIndex}
                                            key={s.sku}
                                            className={`ac-item ${i === editSuggestIndex ? 'active' : ''} ${editingRow.sku === s.sku ? 'selected' : ''}`}
                                            onMouseEnter={() => setEditSuggestIndex(i)}
                                            onMouseDown={(e) => e.preventDefault()}
                                            onClick={() => pickEditSku(s)}
                                          >
                                            <span className="ac-sku">{s.sku}</span>
                                            <span className="ac-cost">{s.cost != null ? money(s.cost) : '—'}</span>
                                          </button>
                                        ))}
                                      </>
                                    )}
                                  </div>
                                )}
                              </div>
                              <Btn primary disabled={!editingRow.picked || !editingRow.sku} onClick={() => saveMissingOverride(selectedTier, editingRow.layer)}>保存指定型号</Btn>
                              <Btn onClick={() => { setEditingRow(null); setEditSuggestOpen(false); }}>取消</Btn>
                            </div>
                            <div className="gap-edit-hint">人工指定不会要求满足全部硬约束，但方案行里会写明哪几项没达到；保存后三档都会换上这台型号。</div>
                          </div>
                        )}
                        {selectedTier.orphans?.length > 0 && <div className="tier-note">孤儿件：{selectedTier.orphans.join('；')}</div>}
                      </>
                    )}
                  </div>
                  <div className="hairline" />
                  <div className="result-head">
                    <span className="flex1">层 / 型号</span>
                    <span className="col-qty">数量 / 成本单价</span>
                    <span className="col-act">操作</span>
                  </div>
                  {selectedTier ? (
                    <div className="result-list" data-ui="UI-P06" aria-label="配单结果与人工核对">
                      {selectedTier.rows.map((row, index) => {
                        const key = rowKey(selectedTier.tier, row);
                        const isEditing = editingRow?.key === key;
                        const isChassis = isChassisRow(row);
                        const done = Boolean(confirmed[key]);
                        return (
                          <div className="plan-row-wrap" key={`${key}-${index}`}>
                            <div className="plan-row">
                              <div className="row-main">
                                <div className="row-line">
                                  <span className="layer-badge">{row.layer_title || row.layer || '设备'}</span>
                                  <span className="row-sku">{row.sku}</span>
                                  {rowOverrides[key] && rowOverrides[key] !== row.sku && <span className="row-override">→ {rowOverrides[key]}</span>}
                                  {row.auto_added && <span className="layer-badge subtle">自动补层</span>}
                                </div>
                                {row.note && <div className="row-note">{row.note}{String(row.note).includes('假设') ? '（这是按常见情况假设的，可改）' : ''}</div>}
                                {partOverrides[key] && <div className="row-override">子件（人工修改）：{partOverrides[key]}（core 已校验组合边并重算成本）</div>}
                                {(row.assembly || row.auto_note) && (
                                  <div className="row-meta">
                                    {row.assembly && <span>{row.assembly}</span>}
                                    {row.auto_note && <span className="row-auto-note">{row.auto_note}</span>}
                                  </div>
                                )}
                              </div>
                              <div className="row-price">
                                <div className="row-qty">×{row.qty}</div>
                                <div className="row-unit">{money(row.unit_cost)}</div>
                              </div>
                              <div className="row-actions">
                                <button className={`row-icon ${isEditing ? 'on-blue' : ''}`} title="改型号" aria-label="改型号" onClick={() => { if (isEditing) { setEditingRow(null); setEditSuggestOpen(false); setEditWithCase(false); return; } setEditingRow({ key, sku: row.sku, picked: false }); setEditQuery(row.sku); setEditSuggestIndex(0); setEditSuggestOpen(false); setEditWithCase(false); }}><Icon name="edit" size={11} /></button>
                                {isChassis && <button className="row-icon" title="改子件" aria-label="改子件" onClick={() => prepareChassisEditor(selectedTier, row)}><Icon name="cube" size={11} /></button>}
                                <button className={`row-icon ${done ? 'on-green' : ''}`} title={done ? '取消确认' : '确认'} aria-label={done ? '取消确认' : '确认'} onClick={() => toggleConfirm(selectedTier, row)}><Icon name="check" size={11} /></button>
                                {row.auto_added && <button className="row-icon on-warn" title="删除这层自动补的配置" aria-label="删除这层自动补的配置" onClick={() => deleteAutoRow(row)}><Icon name="trash" size={11} /></button>}
                              </div>
                            </div>
                            {isEditing && (
                              <div className="edit-panel">
                                <div className="edit-row">
                                  <div className="ac-wrap" ref={editAcRef}>
                                    <GInput
                                      className="ac-input"
                                      value={editQuery}
                                      placeholder="搜索型号 / 系列 / 描述（支持模糊匹配）"
                                      autoComplete="off"
                                      spellCheck={false}
                                      autoFocus
                                      role="combobox"
                                      aria-expanded={editSuggestOpen}
                                      aria-controls="edit-sku-suggestions"
                                      aria-autocomplete="list"
                                      onChange={(e) => {
                                        const v = e.target.value;
                                        setEditQuery(v);
                                        setEditingRow((r) => (r ? { ...r, sku: '', picked: false } : r));
                                        setEditSuggestOpen(true);
                                        setEditSuggestIndex(0);
                                      }}
                                      onFocus={(e) => { setEditSuggestOpen(true); setEditSuggestIndex(0); e.currentTarget.select(); }}
                                      onKeyDown={(e) => {
                                        if (e.key === 'ArrowDown') {
                                          e.preventDefault(); setEditSuggestOpen(true);
                                          setEditSuggestIndex((i) => Math.min(i + 1, Math.max(0, editCandidates.length - 1)));
                                        } else if (e.key === 'ArrowUp') {
                                          e.preventDefault();
                                          setEditSuggestIndex((i) => Math.max(i - 1, 0));
                                        } else if (e.key === 'Enter') {
                                          if (editSuggestOpen && editCandidates[editSuggestIndex]) { e.preventDefault(); pickEditSku(editCandidates[editSuggestIndex]); }
                                        } else if (e.key === 'Escape') {
                                          setEditSuggestOpen(false);
                                        }
                                      }}
                                    />
                                    {editSuggestOpen && (
                                      <div className="ac-list rounded-[10px]" id="edit-sku-suggestions" role="listbox">
                                        <div className="ac-count">共 {editCandidates.length} / {library?.skus?.length ?? 0} 个型号{editingRow.picked ? ` · 当前：${editingRow.sku}` : ''}</div>
                                        {editCandidates.length === 0 ? (
                                          <div className="ac-empty">没有匹配的型号</div>
                                        ) : (
                                          <>
                                            <div className="ac-head" aria-hidden="true"><span>型号</span><span>成本价</span></div>
                                            {editCandidates.map((s, i) => (
                                              <button
                                                type="button"
                                                role="option"
                                                aria-selected={i === editSuggestIndex}
                                                key={s.sku}
                                                className={`ac-item ${i === editSuggestIndex ? 'active' : ''} ${editingRow.sku === s.sku ? 'selected' : ''}`}
                                                onMouseEnter={() => setEditSuggestIndex(i)}
                                                onMouseDown={(e) => e.preventDefault()}
                                                onClick={() => pickEditSku(s)}
                                              >
                                                <span className="ac-sku">{s.sku}</span>
                                                <span className="ac-cost">{s.cost != null ? money(s.cost) : '—'}</span>
                                              </button>
                                            ))}
                                          </>
                                        )}
                                      </div>
                                    )}
                                  </div>
                                  <label className={`edit-case ${(!editingRow.picked || !editingRow.sku || !canAddSkuCase(editingRow.sku, row.sku, rowOverrides[rowKey(selectedTier.tier, row)] != null)) ? 'disabled' : ''}`} title={(!editingRow.picked || !editingRow.sku || !canAddSkuCase(editingRow.sku, row.sku, rowOverrides[rowKey(selectedTier.tier, row)] != null)) ? '系统原配清单不加入案例经验；请先改型号' : '清单已人工修正；加入后供后续相似需求参考，不改硬规则'}>
                                    <input type="checkbox" disabled={!editingRow.picked || !editingRow.sku || !canAddSkuCase(editingRow.sku, row.sku, rowOverrides[rowKey(selectedTier.tier, row)] != null)} checked={editWithCase && Boolean(editingRow.picked && editingRow.sku && canAddSkuCase(editingRow.sku, row.sku, rowOverrides[rowKey(selectedTier.tier, row)] != null))} onChange={(e) => setEditWithCase(e.target.checked)} />
                                    <span className="edit-case-box" aria-hidden="true"><Icon name="check" size={8} /></span>
                                    <span>加入案例经验</span>
                                  </label>
                                  <Btn primary disabled={!editingRow.picked || !editingRow.sku} onClick={() => saveOverride(selectedTier, row, editWithCase)}>保存改型</Btn>
                                  <Btn onClick={() => { setEditingRow(null); setEditSuggestOpen(false); setEditWithCase(false); }}>取消</Btn>
                                </div>
                              </div>
                            )}
                          </div>
                        );
                      })}
                      <div className="total-row" data-ui="UI-P07">
                        <div className="total-left"><strong>合计</strong><span>数量 {selectedTier.total_qty}</span></div>
                        <div className="total-right"><span>成本价</span><strong>{money(selectedTier.total_cost)}</strong></div>
                      </div>
                      <div className="result-foot-note">未确认项导出时保留待复核标识；有缺口的层可点「人工选型」补型号，也可直接导出（缺口会标成待人工补选）。</div>
                    </div>
                  ) : (
                    <div className="result-empty-body" />
                  )}
                  {planError && <div className="blocker" role="alert">方案生成失败：{humanizeMessage(planError)}</div>}
                  <span hidden data-ui="UI-P03" aria-hidden="true" />
                  <span hidden data-ui="UI-P04b" aria-hidden="true" />
                  <span hidden data-ui="UI-P09" aria-hidden="true" />
                </div>
              </section>
            </div>
          </div>
        )}

        {LIBRARY_TABS.includes(tab) && (
          <div className="library-page rounded-[16px]" data-ui="UI-L01">
            {libraryError && <p className="blocker inside" role="alert">{humanizeMessage(libraryError)}</p>}
            {!libraryError && !library?.available && <p className="muted inside">{library?.note ?? '正在读取…'}</p>}
            {library?.available && tab === 'specs' && (
              <div className="pq-body" data-ui="UI-L02" aria-label="型号规格">
                <div className="pq-header">
                  <div>
                    <div className="pq-title">型号规格</div>
                    <div className="pq-meta">版本 2 · 设备 {library.total ?? 0} · 可报价 {quotableCount} · 停产 0</div>
                  </div>
                  <div className="pq-actions">
                    <Btn className="text-btn backfill-btn" disabled={backfillBusy} onClick={() => runOfficialBackfill('')}><Icon name="plus-circle" size={13} />{backfillBusy ? (Number(backfillProgress?.total) > 0 ? `补参中 ${Math.min(backfillProgress.done ?? 0, backfillProgress.total)}/${backfillProgress.total}` : '正在准备抓取…') : `一键补参（${missingOfficial}）`}</Btn>
                    <Btn primary disabled={backfillBusy} onClick={() => setShowQuote((v) => !v)}><Icon name="upload" size={12} />导入报价单</Btn>
                  </div>
                </div>
                {showQuote && (
                  <div className="quote-pop rounded-[12px]">
                    <GInput className="flex1" value={quotePath} onChange={(e) => setQuotePath(e.target.value)} placeholder="选择或粘贴报价单文件路径" aria-label="报价单文件路径" />
                    <Btn onClick={pickQuotePath}>选择文件</Btn>
                    <Btn primary disabled={!quotePath.trim()} onClick={async () => { await importQuoteFromPath(); }}>导入</Btn>
                    <Btn onClick={() => setShowQuote(false)}>取消</Btn>
                  </div>
                )}
                {backfillBusy && backfillProgress && (
                  <div className="backfill-progress" role="status" aria-live="polite">
                    <div className="bp-head">
                      <span className="bp-msg">{humanizeMessage(backfillProgress.message || '正在准备从官网抓取参数…')}</span>
                      {Number(backfillProgress.total) > 0 && (
                        <span className="bp-count">进度 {Math.min(backfillProgress.done ?? 0, backfillProgress.total)}/{backfillProgress.total} · 成功 {backfillProgress.ok ?? 0}{Number(backfillProgress.failed) > 0 ? ` · 抓取失败 ${backfillProgress.failed}` : ''}{Number(backfillProgress.missing) > 0 ? ` · 官网暂无 ${backfillProgress.missing}` : ''}</span>
                      )}
                    </div>
                    {Number(backfillProgress.total) > 0 && (
                      <div className="bp-track"><span className="bp-fill" style={{ width: `${Math.max(0, Math.min(100, Math.round(((backfillProgress.done ?? 0) / backfillProgress.total) * 100)))}%` }} /></div>
                    )}
                  </div>
                )}
                {toolMessage && !backfillBusy && <div className={`pq-hint ${/失败|中止/.test(humanizeMessage(toolMessage)) ? 'error' : ''}`}>{humanizeMessage(toolMessage)}</div>}
                {(skuQuery || roleFilter) && <div className="pq-hint filter-hint">已筛选 {filteredSkus.length} 个型号<Btn className="text-btn filter-clear" onClick={() => { setSkuQuery(''); setRoleFilter(''); }}>清除筛选</Btn></div>}
                {showFilter && (
                  <div className="filter-pop rounded-[12px]">
                    <div className="filter-pop-title">筛选型号</div>
                    <GInput value={skuQuery} onChange={(e) => setSkuQuery(e.target.value)} placeholder="型号 / 系列 / 角色" />
                    <div className="filter-pop-row"><span>角色</span>
                      <GSelect className="flex1" value={roleFilter} onChange={(e) => setRoleFilter(e.target.value)} ariaLabel="角色"
                        options={[{ value: '', label: '全部角色' }, ...roles.map((r) => ({ value: r, label: roleLabel(r) }))]} />
                    </div>
                    <div className="filter-pop-actions">
                      <Btn onClick={() => { setSkuQuery(''); setRoleFilter(''); }}>清除</Btn>
                      <Btn primary onClick={() => setShowFilter(false)}>完成</Btn>
                    </div>
                  </div>
                )}
                <div className="lib-table-wrap" ref={libTableRef}>
                  <table className="a-table specs-table" style={{ tableLayout: 'fixed', width: `${specTableW}px`, minWidth: `${specTableW}px` }}>
                    <thead>
                      <tr>
                        <th style={{ width: colWidths.sku }} className="resizable">
                          <span className="th-flex">型号（主键）<UIButton flat size="sm" material="clear" className={`lg-btn th-filter ${skuQuery || roleFilter ? 'on' : ''}`} onClick={() => setShowFilter((v) => !v)} aria-label="筛选型号" title="筛选型号"><Icon name="filter" size={11} /></UIButton></span>
                          <span className="col-resizer" onPointerDown={(e) => startColResize('sku', e)} />
                        </th>
                        <th style={{ width: specNameW }}>名称<span className="col-resizer" onPointerDown={(e) => startColResize('name', e)} /></th>
                        <th style={{ width: colWidths.role }}>型号角色<span className="col-resizer" onPointerDown={(e) => startColResize('role', e)} /></th>
                        <th style={{ width: colWidths.unit }} className="resizable">
                          <PriceHead label="单价" value={priceSourceUnit} onChange={(v) => changePriceSource('unit', v)} />
                          <span className="col-resizer" onPointerDown={(e) => startColResize('unit', e)} />
                        </th>
                        <th style={{ width: colWidths.cost }} className="resizable">
                          <PriceHead label="成本价" value={priceSourceCost} onChange={(v) => changePriceSource('cost', v)} />
                          <span className="col-resizer" onPointerDown={(e) => startColResize('cost', e)} />
                        </th>
                        <th style={{ width: colWidths.status }}>校验状态<span className="col-resizer" onPointerDown={(e) => startColResize('status', e)} /></th>
                        <th style={{ width: colWidths.manual }}>人工补录<span className="col-resizer" onPointerDown={(e) => startColResize('manual', e)} /></th>
                        <th style={{ width: colWidths.hot }} className="center">主推<span className="col-resizer" onPointerDown={(e) => startColResize('hot', e)} /></th>
                      </tr>
                    </thead>
                    <tbody>
                      {skuRows.map((s) => {
                        const unit = priceForSource(s, 'unit', priceSourceUnit);
                        const cost = priceForSource(s, 'cost', priceSourceCost);
                        const verified = (s.params ?? []).length > 0 && (s.params ?? []).every((p) => p.verified);
                        const starred = starOverrides[s.sku] ?? s.hot;
                        return (
                          <Fragment key={s.sku}>
                            <tr className="sku-row" data-ui="UI-L04" onMouseEnter={() => setHoverSku(s.sku)} onMouseLeave={() => setHoverSku((h) => (h === s.sku ? null : h))} onDoubleClick={() => openModalSku(s)} title={`双击查看官网参数、修改型号角色（当前：${roleLabel(s.role)}）`}>
                              <td className="mono sku-cell">{s.sku}</td>
                              <td className="clip name-cell"><span>{skuDisplayName(s)}</span></td>
                              <td className="role-cell">{roleLabel(s.role)}</td>
                              <td className="mono num-cell">{money(unit)}</td>
                              <td className="mono num-cell">{money(cost)}</td>
                              <td>{verified ? '校验通过' : '待校验'}</td>
                              <td><span data-ui="UI-L05">{hasManualEntry(s) ? '是' : '否'}</span></td>
                              <td className="center">
                                <button className={`star-btn ${starred ? 'on' : ''}`} onClick={() => setStarOverrides((o) => ({ ...o, [s.sku]: !starred }))} aria-label="主推" data-ui="UI-L06"><Icon name="star" size={13} /></button>
                              </td>
                            </tr>
                            {hoverSku === s.sku && (
                              <tr className="sku-desc-row" data-ui="UI-L03">
                                <td colSpan={8}><span className="desc-label">产品描述</span><span>{s.note || '—'}</span></td>
                              </tr>
                            )}
                          </Fragment>
                        );
                      })}
                      {skuRows.length === 0 && <tr><td colSpan={8} className="empty-cell">{(library.total ?? 0) === 0 ? '暂无型号数据，请先点击右上角「导入报价单」。' : '没有匹配的型号，请调整筛选条件。'}</td></tr>}
                    </tbody>
                  </table>
                </div>
              </div>
            )}

            {library?.available && tab === 'subs' && (
              <div className="pq-body" data-ui="UI-L08">
                <div className="pq-header">
                  <div>
                    <div className="pq-title">替代图谱</div>
                    <div className="pq-meta">节点 {new Set((library.substitutions ?? library.subs ?? []).flatMap((r) => [r.from_model ?? r.from ?? r.old_sku ?? '', r.to_model ?? r.to ?? r.new_sku ?? ''])).size} · 关系边 {(library.substitutions ?? library.subs ?? []).length}</div>
                  </div>
                  <div className="pq-actions">
                    <Btn className="text-btn" onClick={downloadSubstitutionTemplate}><Icon name="download" size={13} />下载模板</Btn>
                    <Btn className="text-btn" onClick={pickSubstitutionNoticeFiles} disabled={noticeBusy} title="支持官网公告 PDF / 图片，以及替代关系表格 XLSX / CSV"><Icon name="upload" size={13} />{noticeBusy ? '识别中…' : '上传文件'}</Btn>
                    <Btn primary onClick={() => { setSubFrom(''); setSubTo(''); setSubSuggestOpen(false); setSubSuggestIndex(0); setSubRelation('equivalent'); setSubScope('auto'); setSubNote(''); setSubSource('用户新增'); setShowSubForm(true); }}><Icon name="plus" size={12} />新增</Btn>
                  </div>
                </div>
                {subMessage && <div className="pq-hint">{humanizeMessage(subMessage)}</div>}
                <div className="subs-scroll">
                  <div className="grid-table subs-grid" style={{ '--cols': `max(150px, ${Math.max(0, ...(library.substitutions ?? []).map((r) => String(r.from_model ?? r.from ?? '').length)) * 7.2 + 16}px) max(150px, ${Math.max(0, ...(library.substitutions ?? []).map((r) => String(r.to_model ?? r.to ?? '').length)) * 7.2 + 16}px) 100px minmax(180px, 1fr) 112px 52px` }}>
                    <div className="gt-head"><span>原型号</span><span>替代型号</span><span>关系类型</span><span>差异说明</span><span>来源</span><span className="right">操作</span></div>
                    <div className="gt-body">
                      {(library.substitutions ?? library.subs ?? []).map((row, i) => {
                        const from = row.from_model ?? row.from ?? row.old_sku ?? '';
                        const to = row.to_model ?? row.to ?? row.new_sku ?? '';
                        return (
                          <div className="gt-row" key={`${from}-${to}-${i}`}>
                            <span className="mono">{from}</span>
                            <span className="mono">{to}</span>
                            <span>{relationLabel(row.relation)}</span>
                            <span>{row.note || scopeLabel(row.scope)}</span>
                            <span>{row.source || '—'}</span>
                            <Btn className="text-btn link-danger" onClick={() => setConfirmSub({ from, to })}>删除</Btn>
                          </div>
                        );
                      })}
                      {(library.substitutions ?? library.subs ?? []).length === 0 && <div className="empty-block">暂无替代关系记录。</div>}
                    </div>
                  </div>
                </div>
              </div>
            )}

            {library?.available && tab === 'cases' && (
              <div className="pq-body" data-ui="UI-L09">
                <div className="pq-header rule-header">
                  <div>
                    <div className="pq-title">规则经验</div>
                    <div className="pq-meta">规则建议 {library.rules?.length ?? 0} · 案例经验 {library.cases?.length ?? 0}</div>
                  </div>
                  <div className="rule-actions">
                    <GInput className="rule-input" value={ruleDraft} onChange={(e) => { const v = e.target.value; setRuleDraft(v); setRuleMessage(''); if (validatedRuleText && validatedRuleText !== v.trim()) setValidatedRuleText(''); }} placeholder="输入自然语言规则，如：端口数必须不少于 24 口" aria-label="规则文本" />
                    <Btn primary={Boolean(ruleDraft.trim() && !validatedRuleText)} disabled={!ruleDraft.trim()} onClick={() => submitRule('validate')}><Icon name="play" size={11} />解析并验证</Btn>
                  </div>
                </div>
                {(ruleMessage || ruleFileMessage || validatedRuleText) && (
                  <div className="rule-tool-row">
                    <span className="pq-hint inline">{humanizeMessage(ruleMessage || ruleFileMessage)}</span>
                    <span className="flex1" />
                    {validatedRuleText && <Btn primary onClick={() => submitRule('add')}>{rcTier === 'case' ? '经验入库' : '规则入库'}</Btn>}
                  </div>
                )}
                <UITabs aria-label="规则经验分类" value={rcTier} onValueChange={setRcTier} size="sm" className="rc-tabs-glass"
                  options={[{ value: 'case', label: '案例经验（默认）' }, { value: 'iron', label: '规则建议' }]} />
                {rcTier === 'case' ? (
                  <div className="grid-table case-grid" style={{ '--cols': '56px minmax(120px, 1.8fr) minmax(120px, 1.2fr) 132px 100px 110px 132px' }}>
                    <div className="gt-head"><span>案例 ID</span><span>场景 / 参数</span><span>人工配单结果</span><span>通道 / 校验结果</span><span>使用级别</span><span>置信度 / 来源</span><span className="center">操作</span></div>
                    <div className="gt-body">
                      {(library.cases ?? []).map((c) => {
                        const ch = String(c.channel ?? '').toLowerCase();
                        const chLabel = ch === 'verified' ? 'A 客观校验' : ch === 'weak' ? 'B 弱信号' : ch === 'audit' ? 'C 仅留痕' : (ch || '—');
                        const chClass = ch === 'verified' ? 'blue' : ch === 'weak' ? 'orange' : 'gray';
                        const level = ch === 'verified' ? '次级决胜偏好' : ch === 'weak' ? '次级决胜偏好（永不升级硬规则）' : '仅审计（不参与选型）';
                        return (
                          <div className="gt-row" key={c.case_id}>
                            <span className="mono">{c.case_id}</span>
                            <span className="clip3">{c.scene || '—'}</span>
                            <span className="mono clip3">{c.solution || '—'}</span>
                            <span className="case-channel"><span className={`channel-pill ${chClass}`}>{chLabel}</span><span className="verify-result">{chLabel.startsWith('A') ? '通过' : '—'}</span></span>
                            <span className="clip2">{level}</span>
                            <span className="clip2">{c.source || '—'}</span>
                            <span className="case-actions">{c.adopted ? <span className="adopt-done">已采纳</span> : <Btn sm primary className="case-act-btn" onClick={() => adoptCase(c.case_id)}>采纳</Btn>}<Btn className="case-act-btn text-btn link-danger" onClick={() => deleteCaseRow(c.case_id)}>删除</Btn></span>
                          </div>
                        );
                      })}
                      {(library.cases ?? []).length === 0 && <div className="empty-block">暂无案例经验。</div>}
                    </div>
                  </div>
                ) : (
                  <div className="grid-table rule-grid" data-ui="UI-L10" style={{ '--cols': '100px minmax(140px, 1.2fr) minmax(180px, 2fr) 80px 100px 48px' }}>
                    <div className="gt-head"><span>规则 ID</span><span>自然语言原文</span><span>DSL（结构化可执行规范）</span><span>语义保真分数</span><span>版本 / 生效状态</span><span className="right">操作</span></div>
                    <div className="gt-body">
                      {(library.rules ?? []).map((r) => (
                        <div className="gt-row" key={r.rule_id}>
                          <span className="mono">{r.rule_id}</span>
                          <span className="clip3">{r.text || '—'}</span>
                          <span className="mono clip3">when {r.when_json || '—'} → prefer {r.prefer || '—'}</span>
                          <span className="mono">—</span>
                          <span>v{r.version ?? 1} / {r.enabled ? '生效' : (r.status || '停用')}</span>
                          <Btn className="text-btn link-danger" onClick={() => deleteRuleRow(r.rule_id)}>删除</Btn>
                        </div>
                      ))}
                      {(library.rules ?? []).length === 0 && <div className="empty-block">暂无规则。</div>}
                    </div>
                  </div>
                )}
              </div>
            )}
            <UIDialog open={showNoticeDialog && noticeRows.length > 0} onOpenChange={(open) => { if (!open) { setShowNoticeDialog(false); setNoticeRows([]); } }}>
              <UIDialogContent aria-label="识别官网公告" className="glass-modal wide">
                <div className="modal-head"><UIDialogTitle>识别官网公告</UIDialogTitle></div>
                <p className="step-line">{humanizeMessage(noticeInfo?.message || `识别到 ${noticeRows.length} 条替代关系，请确认后入库。`)}</p>
                {(noticeInfo?.warnings ?? []).length > 0 && (
                  <div className="notice-warnings">{(noticeInfo.warnings ?? []).map((w, i) => <div key={i}>· {w}</div>)}</div>
                )}
                <div className="notice-table-wrap">
                  <table className="notice-table" data-ui="UI-L08-NOTICE">
                    <colgroup>
                      <col style={{ width: 40 }} />
                      <col style={{ width: '24%' }} />
                      <col style={{ width: '23%' }} />
                      <col style={{ width: 152 }} />
                      <col style={{ width: 150 }} />
                      <col style={{ width: '22%' }} />
                    </colgroup>
                    <thead>
                      <tr><th className="center">入库</th><th>原型号</th><th>替代型号</th><th>关系类型</th><th>适用范围</th><th>公告日期 / 来源</th></tr>
                    </thead>
                    <tbody>
                      {noticeRows.map((row, i) => (
                        <tr key={`${row.from_model}-${row.to_model}-${i}`}>
                          <td className="center"><input type="checkbox" checked={row.checked} onChange={(e) => updateNoticeRow(i, { checked: e.target.checked })} aria-label={`入库 ${row.from_model} 到 ${row.to_model}`} /></td>
                          <td className="mono">{row.from_model}</td>
                          <td>
                            <div className="mono">{row.to_model}</div>
                            {!row.in_library && <div className="notice-warn">不在产品库，可先保存待核对</div>}
                          </td>
                          <td>
                            <GSelect className="notice-select" value={row.relation} onChange={(e) => updateNoticeRow(i, { relation: e.target.value })} ariaLabel="关系" options={[{ value: 'equivalent', label: '等价' }, { value: 'successor', label: '升级 / 后继' }, { value: 'discontinued', label: '停产（可填待定）' }, { value: 'foreign_brand', label: '友商对应' }]} />
                          </td>
                          <td>
                            <GSelect className="notice-select" value={row.scope} onChange={(e) => updateNoticeRow(i, { scope: e.target.value })} ariaLabel="适用范围" options={[{ value: 'ask', label: '仅做提示' }, { value: 'auto', label: '自动替换' }]} />
                          </td>
                          <td>
                            <div>{row.announcement_date || '未识别日期'}</div>
                            <div className="notice-source">{row.note} · {row.source}</div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                <div className="modal-foot">
                  <Btn onClick={() => { setShowNoticeDialog(false); setNoticeRows([]); }}>取消</Btn>
                  <Btn primary disabled={noticeBusy || !noticeRows.some((r) => r.checked)} onClick={confirmNoticeImport}>{noticeBusy ? '入库中…' : `确认入库（${noticeRows.filter((r) => r.checked).length}）`}</Btn>
                </div>
              </UIDialogContent>
            </UIDialog>
            <UIDialog open={showSubForm} onOpenChange={(open) => { if (!open) { setShowSubForm(false); setSubSuggestOpen(false); } }}>
              <UIDialogContent aria-label="新增替代关系" className="glass-modal narrow">
                  <div className="modal-head"><UIDialogTitle>新增替代关系</UIDialogTitle></div>
                  <div className="form-field"><label>原型号</label><GInput size="lg" value={subFrom} onChange={(e) => setSubFrom(e.target.value)} placeholder="原型号" /></div>
                  <div className="form-field">
                    <label htmlFor="sub-to-input">替代型号</label>
                    <div className="ac-wrap">
                      <GInput
                        id="sub-to-input"
                        size="lg"
                        className="ac-input"
                        value={subTo}
                        placeholder="搜索库内型号（支持模糊匹配）"
                        autoComplete="off"
                        spellCheck={false}
                        role="combobox"
                        aria-expanded={subSuggestOpen}
                        aria-controls="sub-sku-suggestions"
                        aria-autocomplete="list"
                        aria-activedescendant={subSuggestOpen && subToCandidates[subSuggestIndex] ? `sub-sku-option-${subSuggestIndex}` : undefined}
                        onChange={(e) => { const v = e.target.value; setSubTo(v); setSubSuggestOpen(true); setSubSuggestIndex(0); }}
                        onFocus={() => { setSubSuggestOpen(true); setSubSuggestIndex(0); }}
                        onBlur={() => setSubSuggestOpen(false)}
                        onKeyDown={(e) => {
                          if (e.key === 'ArrowDown') {
                            e.preventDefault(); setSubSuggestOpen(true);
                            setSubSuggestIndex((i) => Math.min(i + 1, Math.max(0, subToCandidates.length - 1)));
                          } else if (e.key === 'ArrowUp') {
                            e.preventDefault(); setSubSuggestIndex((i) => Math.max(i - 1, 0));
                          } else if (e.key === 'Enter') {
                            if (subSuggestOpen && subToCandidates[subSuggestIndex]) { e.preventDefault(); pickSubToSku(subToCandidates[subSuggestIndex]); }
                          } else if (e.key === 'Escape' && subSuggestOpen) {
                            e.preventDefault(); e.stopPropagation(); setSubSuggestOpen(false);
                          }
                        }}
                      />
                      {subSuggestOpen && (
                        <div className="ac-list rounded-[10px]" id="sub-sku-suggestions" role="listbox">
                          <div className="ac-count">共 {subToMatches.length} 个匹配型号{subToMatches.length > subToCandidates.length ? `（显示前 ${subToCandidates.length} 个）` : ''} / 库内 {library?.skus?.length ?? 0} 个</div>
                          {subToCandidates.length === 0 ? (
                            <div className="ac-empty">没有匹配的型号</div>
                          ) : (
                            <>
                              <div className="ac-head" aria-hidden="true"><span>型号</span><span>成本价</span></div>
                              {subToCandidates.map((s, i) => (
                                <button
                                  type="button"
                                  role="option"
                                  id={`sub-sku-option-${i}`}
                                  aria-selected={i === subSuggestIndex}
                                  key={s.sku}
                                  className={`ac-item ${i === subSuggestIndex ? 'active' : ''} ${subTo === s.sku ? 'selected' : ''}`}
                                  onMouseEnter={() => setSubSuggestIndex(i)}
                                  onMouseDown={(e) => e.preventDefault()}
                                  onClick={() => pickSubToSku(s)}
                                >
                                  <span className="ac-sku">{s.sku}</span>
                                  <span className="ac-cost">{s.cost != null ? money(s.cost) : '—'}</span>
                                </button>
                              ))}
                            </>
                          )}
                        </div>
                      )}
                    </div>
                  </div>
                  <div className="form-field"><label>关系</label><GSelect value={subRelation} onChange={(e) => setSubRelation(e.target.value)} ariaLabel="关系" options={[{ value: 'equivalent', label: '等价' }, { value: 'successor', label: '升级 / 后继' }, { value: 'discontinued', label: '停产（可填待定）' }, { value: 'foreign_brand', label: '友商对应' }]} /></div>
                  <div className="form-field"><label>适用范围</label><GSelect value={subScope} onChange={(e) => setSubScope(e.target.value)} ariaLabel="适用范围" options={[{ value: 'ask', label: '仅做提示' }, { value: 'auto', label: '自动替换' }]} /></div>
                  <div className="form-field"><label>差异说明</label><GInput size="lg" value={subNote} onChange={(e) => setSubNote(e.target.value)} placeholder="差异说明" /></div>
                  <div className="form-field"><label>来源</label><GInput size="lg" value={subSource} onChange={(e) => setSubSource(e.target.value)} /></div>
                  {subMessage && <div className="pq-hint">{humanizeMessage(subMessage)}</div>}
                  <div className="modal-foot"><Btn onClick={() => setShowSubForm(false)}>取消</Btn><Btn primary onClick={addSubstitutionRow}>保存</Btn></div>
              </UIDialogContent>
            </UIDialog>
            <UIDialog open={Boolean(confirmSub)} onOpenChange={(open) => { if (!open) setConfirmSub(null); }}>
              <UIDialogContent aria-label="删除替代关系" className="glass-modal narrow">
                <div className="modal-head"><UIDialogTitle>删除替代关系</UIDialogTitle></div>
                <p className="step-line">删除后不可恢复，确认要删除下面这条替代关系吗？</p>
                {confirmSub && <p className="step-line mono">{confirmSub.from} → {confirmSub.to}</p>}
                <div className="modal-foot"><Btn onClick={() => setConfirmSub(null)}>取消</Btn><Btn primary onClick={confirmDeleteSub}>删除</Btn></div>
              </UIDialogContent>
            </UIDialog>
          </div>
        )}

        {tab === 'settings' && (
          <div className="settings-page">
            <div className="settings-card rounded-[16px]">
              <h3 className="card-title">本机模型与云兜底</h3>
              <div className="model-check-card rounded-[10px]" data-ui="UI-M03">
                <div className="mc-left">
                <div className="mc-head-row">
                  <span className="subhead">模型校验</span>
                </div>
                <div className="mc-strict-row" data-ui="UI-S08">
                  <label className="check-line">
                    <span className="lg-checkbox"><UICheckbox checked={strict} size="sm" onChange={(v) => { if (!v) toggleStrict(); else { setStrict(true); runStrictValidation(); } }} label="" color="#0a7aff" /></span>
                    <span>严格校验</span>
                  </label>
                  <div className="default-line">默认：{(settings?.strict_validation_default ?? settings?.strictValidationDefault ?? true) ? '开启' : '关闭'}</div>
                  <Btn primary className="mc-validate-btn" onClick={runStrictValidation} title="内置模型随包提供，只读说明：不提供下载、导入、卸载或切换">重新校验内置模型</Btn>
                </div>
              </div>
              <div className="mc-right local-llm-panel" data-ui="UI-S09">
                <div className="llm-head">
                  <span className="subhead">接入本机大模型</span>
                  <span className={`status-dot ${localLlmEnabled ? 'ok' : ''}`} />
                  <span className="llm-status">{humanizeMessage(localLlmMessage) || (localLlmEnabled ? '已接入' : '未接入')}</span>
                  <span className="flex1" />
                  <span className="lg-switch"><UISwitch checked={localLlmEnabled} onChange={toggleLocalLlm} size="sm" label="" aria-label="接入本机大模型" /></span>
                </div>
                <div className="llm-row">
                  <UIMenu
                    label="本机大模型方案"
                    value={localLlmProvider}
                    options={localLlmProviders.map((p) => ({ id: p.id, label: p.label }))}
                    onChange={(v) => changeLocalLlmProvider(v)}
                    triggerContent={<><span>{localLlmProviders.find((p) => p.id === localLlmProvider)?.label || localLlmProvider}</span><Icon name="down" size={9} /></>}
                    ariaLabel="切换本机大模型方案"
                    menuAriaLabel="本机大模型方案"
                    groupClassName="llm-preset-group"
                    triggerClassName="llm-preset-trigger"
                    menuClassName="llm-preset-list"
                  />
                  <GInput className="llm-url" value={localLlmBaseUrl} onChange={(e) => setLocalLlmBaseUrl(e.target.value)} onBlur={() => { if (!localLlmEnabled && localLlmBaseUrl.trim()) persistLocalLlm(false, {}); }} placeholder="模型服务地址" aria-label="本机大模型地址" />
                  <GInput className="llm-model" list="local-llm-model-list" value={localLlmModel} onChange={(e) => changeLocalLlmModel(e.target.value)} onBlur={() => { if (localLlmBaseUrl.trim() && localLlmModel.trim()) persistLocalLlm(localLlmEnabled, {}); }} placeholder="模型" aria-label="本机模型名" />
                  <datalist id="local-llm-model-list">{localLlmModels.map((m) => <option value={m} key={m} />)}</datalist>
                  <Btn className="llm-detect-btn" disabled={localLlmBusy} onClick={() => probeLocalLlm({ enable: localLlmEnabled })}>{localLlmBusy ? '检测中…' : '检测'}</Btn>
                </div>
              </div>
              </div>
              {validateMessage && <div className="validate-msg">{humanizeMessage(validateMessage)}</div>}
              <div className="ext-section" data-ui="UI-EXT-CLI">
                <div className="ext-head">
                  <div className="ext-head-copy">
                    <div className="ext-title-row">
                      <strong className="subhead">智能解析</strong>
                      <span className={`ext-state ${externalCli?.active ? 'on' : ''}`}>{externalCli?.active ? '已启用' : '未启用'}</span>
                      {extMessage && <span className="ext-msg">{humanizeMessage(extMessage)}</span>}
                    </div>
                    <p className="desc">请勿在需求句里填写客户名称等敏感标识；自动脱敏只能识别带标签的客户名、电话、邮箱、证件与金额。</p>
                  </div>
                  <Btn primary disabled={extProbing} onClick={loadExternalCliFor}>{extProbing ? '检测中…' : '检测登录状态'}</Btn>
                </div>
                {extProviders.map((p) => {
                  const st = externalProviderStatus(p.id);
                  const on = extEnabled && extProvider === p.id;
                  const line2 = [st.version, !st.installed ? '未安装' : st.loggedIn ? '已登录' : (extProbing ? '检测中…' : (st.statusText && st.statusText !== '已安装' ? st.statusText : '待检测'))].filter(Boolean).join(' · ');
                  const actLabel = !st.installed ? (extInstalling === p.id ? '安装中…' : '安装') : (extUpdating === p.id ? '更新中…' : '更新');
                  return (
                    <div className="ext-row rounded-[10px]" key={p.id}>
                      <div className="ext-logo"><img src={p.logo} alt={p.name} /></div>
                      <div className="ext-main">
                        <strong>{st.name || p.name}</strong>
                        <div className="ext-status"><span className={`status-dot ${st.installed ? (st.loggedIn ? 'ok' : 'warn') : ''}`} /><span>{line2 || '—'}</span></div>
                      </div>
                      <span className="ext-switch lg-switch"><UISwitch checked={on} onChange={(v) => toggleExtProvider(p.id, v)} size="sm" label="" aria-label={`启用 ${p.name}`} /></span>
                      {/* 以文案作 key：安装/更新状态切换时重建按钮，绕开官方玻璃按钮逐字淡入的透明首帧，避免「更新」短暂空白 */}
                      <Btn key={`${p.id}-${actLabel}`} className="ext-act" primary={!st.installed} disabled={extInstalling === p.id || extUpdating === p.id} onClick={() => (st.installed ? externalCliUpdate(p.id) : externalCliInstall(p.id))}>{actLabel}</Btn>
                      <Btn key={`${p.id}-auth-${st.loggedIn ? 'out' : 'in'}`} className="ext-act" primary={Boolean(st.installed && !st.loggedIn)} disabled={!st.installed} onClick={() => (st.loggedIn ? externalCliLogout(p.id) : externalCliLogin(p.id))}>{st.loggedIn ? '退出' : '登录'}</Btn>
                    </div>
                  );
                })}
              </div>
            </div>
            <div className="settings-card rounded-[16px]" data-ui="UI-S05">
              <h3 className="card-title">官网数据源</h3>
              <div className="source-row"><label>品牌官网网址</label><GInput value={sourceDomains} onChange={(e) => setSourceDomains(e.target.value)} placeholder="可填完整网址或域名，多个用逗号分隔（本机保存）" /></div>
              <div className="source-row"><label>官网补参地址</label><GInput value={sourceApiBase} onChange={(e) => setSourceApiBase(e.target.value)} placeholder="可填基地址或粘贴完整接口网址（本机保存）" /></div>
              <div className="source-row save-row">
                <Btn primary style={{ width: 110, flex: '0 0 110px' }} onClick={saveOfficialSourceConfig}>保存官网数据源</Btn>
                <span className="desc source-hint">官网补参时按这里填的地址抓取型号参数；会自动识别完整网址，官网网址与补参地址只保存在本机。</span>
                {sourceMessage && <span className="source-msg">{humanizeMessage(sourceMessage)}</span>}
              </div>
            </div>
            <div className="settings-card rounded-[16px]" data-ui="UI-S06">
              <h3 className="card-title">显示与外观</h3>
              <div className="display-row">
                <UITabs aria-label="外观" value={appearance} onValueChange={setAppearance} size="sm" className="seg-glass"
                  options={[{ value: 'light', label: '浅色模式' }, { value: 'system', label: '跟随系统' }, { value: 'dark', label: '深色模式' }]} />
                <label className="check-line inline">
                  <span className="lg-checkbox"><UICheckbox checked={reducedTransparency} size="sm" onChange={(v) => setReducedTransparency(v)} label="" /></span>
                  <span>减少透明度</span>
                </label>
                <label className="check-line inline">
                  <span className="lg-checkbox"><UICheckbox checked={!motion} size="sm" onChange={(v) => setMotion(writeFlag(localStorage, MOTION_KEY, !v))} label="" color="#0a7aff" /></span>
                  <span>减少动态效果</span>
                </label>
                <span className="flex1" />
                <UIButton asChild material="clear" size="sm" className="lg-btn glass-file-plain">
                  <label>
                    {customBg ? '更换背景' : '上传背景'}
                    <input type="file" accept="image/*" onChange={(e) => { const f = e.currentTarget.files?.[0]; if (f) onBackgroundPicked(f); e.currentTarget.value = ''; }} aria-label="上传背景" />
                  </label>
                </UIButton>
                {customBg && <Btn onClick={clearBackground}>清除背景</Btn>}
              </div>
              {bgMessage && <div className="pq-hint">{humanizeMessage(bgMessage)}</div>}
              <span hidden data-ui="UI-D01" aria-hidden="true" />
            </div>
          </div>
        )}
      </main>

      <UIDialog open={Boolean(extDialog)} onOpenChange={(open) => { if (!open) setExtDialog(null); }}>
        <UIDialogContent aria-label="外部 CLI 登录提示" className="glass-modal narrow">
            <div className="modal-head"><UIDialogTitle>外部 CLI 登录 / 退出</UIDialogTitle><Btn sm onClick={() => setExtDialog(null)}>关闭</Btn></div>
            {String(extDialog).split(/\r?\n/).map((line, i) => <p className="step-line" key={i}>{extParts(humanizeMessage(line))}</p>)}
            <div className="modal-foot"><Btn sm onClick={() => { setExtDialog(null); loadExternalCli(true); }}>我已完成，检测状态</Btn><Btn sm onClick={() => setExtDialog(null)}>关闭</Btn></div>
        </UIDialogContent>
      </UIDialog>
      <UIDialog open={Boolean(extConfirm)} onOpenChange={(open) => { if (!open) setExtConfirm(''); }}>
        <UIDialogContent aria-label="启用外部 CLI 确认" className="glass-modal narrow">
            <div className="modal-head"><UIDialogTitle>启用智能解析（外部 CLI）？</UIDialogTitle></div>
            <p className="step-line">启用后，只有你在需求接入区点击「用大模型重新解析」时，才会调用本机已安装并登录的 {extProviders.find((p) => p.id === extConfirm)?.name}。发送前会脱敏电话、邮箱、证件、金额与带标签的客户/联系人信息，只发送当前需求句，不发送文件/附件原文与报价；自动脱敏无法可靠识别未带标签的客户名称等敏感标识，请勿在需求句里填写。</p>
            <div className="modal-foot"><Btn sm onClick={() => setExtConfirm('')}>取消</Btn><Btn sm primary onClick={confirmEnableExternalCli}>同意并启用</Btn></div>
        </UIDialogContent>
      </UIDialog>
      <UIDialog open={aboutOpen} onOpenChange={setAboutOpen}>
        <UIDialogContent aria-label="关于易配单" className="glass-modal narrow">
          <div className="modal-head"><UIDialogTitle>关于易配单</UIDialogTitle><Btn sm onClick={() => setAboutOpen(false)}>关闭</Btn></div>
          <p className="step-line"><strong>易配单</strong> · ICT WorkBench v{settings?.core_version ?? '0.1.0'}</p>
          <p className="step-line">面向 ICT 网络设备配单的本地桌面工具。</p>
          <p className="step-line">© 姜同学 · CyberTrekking</p>
          <p className="step-line">项目官网：<a href={PROJECT_SITE_URL} onClick={openProjectSite}>{PROJECT_SITE_URL.replace(/^https?:\/\//, '')}</a></p>
        </UIDialogContent>
      </UIDialog>
      {editingParts && chassisPartsView && (
        <UIDialog open onOpenChange={(open) => { if (!open) setEditingParts(null); }}>
          <UIDialogContent aria-label="编辑框式子件" className="glass-modal wide">
            <div className="modal-head"><UIDialogTitle>编辑框式子件 · {editingParts.row.layer}</UIDialogTitle><Btn sm onClick={() => setEditingParts(null)}>关闭</Btn></div>
            <p className="muted">{chassisPartsView.note}</p>
            <div className="form-grid two">
              <div className="form-field"><label>机箱</label><GSelect value={chassisSelected} onChange={(e) => onChassisChange(e.target.value)} ariaLabel="机箱" options={(chassisPartsView.chassis ?? []).map((o) => ({ value: o.sku, label: o.sku }))} /></div>
              <div className="form-field"><label>引擎</label><GSelect value={chassisEngine} onChange={(e) => setChassisEngine(e.target.value)} ariaLabel="引擎" options={[{ value: '', label: '不配（免独立主控）' }, ...(chassisPartsView.engines ?? []).map((o) => ({ value: o.sku, label: o.sku }))]} /></div>
            </div>
            <div className="field-block"><strong style={{ fontSize: 11 }}>板卡（可多选，按块配）</strong>
              {(chassisPartsView.boards ?? []).length === 0 && <p className="muted">该机箱没有可配板卡。</p>}
              <div className="board-grid">{(chassisPartsView.boards ?? []).map((o) => {
                const q = chassisBoardQty[o.sku] ?? 0;
                const costText = o.cost == null ? '—' : money(o.cost);
                return (
                  <div className={`board-row rounded-[7px] ${q > 0 ? 'selected' : ''}`} key={o.sku}>
                    <span className="board-label" title={`${o.sku}（成本 ${costText}）`}>
                      <span className="board-sku">{o.sku}</span>
                      <span className="board-cost">成本 {costText}</span>
                    </span>
                    <GInput className="qty-stepper" type="number" min="0" max="16" value={String(q)} aria-label={`${o.sku} 数量`} onChange={(e) => setChassisBoardQty((b) => ({ ...b, [o.sku]: Math.max(0, Math.min(16, Number(digitsOnly(e.target.value) || 0))) }))} />
                  </div>
                );
              })}</div>
            </div>
            <div className="form-grid two">
              <div className="form-field"><label>电源</label><GSelect value={chassisPsu} onChange={(e) => setChassisPsu(e.target.value)} ariaLabel="电源" options={[{ value: '', label: '不配' }, ...(chassisPartsView.psus ?? []).map((o) => ({ value: o.sku, label: o.sku }))]} /></div>
              <div className="form-field"><label>电源数量</label><GInput size="lg" type="number" min="1" max="8" value={String(chassisPsuQty)} onChange={(e) => setChassisPsuQty(Math.min(8, Math.max(1, Number(digitsOnly(e.target.value) || 1))))} /></div>
            </div>
            <div className="hintline">当前子件：{chassisSummary()}</div>
            <p className="muted">子件组合由系统按需求与规则生成，仅在拿不准时人工修正；子件价格不逐项显示，修改须审计留痕。保存后由 core 校验组合边并按子件库存成本重算合计。</p>
            <div className="modal-foot">
              <Btn sm onClick={() => setEditingParts(null)}>取消</Btn>
              <Btn sm disabled={chassisSummary() === chassisBaseline && !partOverrides[editingParts.key]} onClick={() => saveParts(editingParts.tier, editingParts.row, true)}>保存并加入案例经验</Btn>
              <Btn sm primary onClick={() => saveParts(editingParts.tier, editingParts.row)}>保存子件</Btn>
            </div>
            <p className="muted">系统原配清单不加入案例经验；先人工修正子件后才可保存并加入，供后续相似需求参考（只作参考旁证，不改硬规则）。</p>
          </UIDialogContent>
        </UIDialog>
      )}
      {exportMessage && (
        <div className={`export-toast ${humanizeMessage(exportMessage).includes('失败') ? 'error' : ''}`} role="status" data-ui="UI-P08-toast">{humanizeMessage(exportMessage)}</div>
      )}
      {modalSku && (() => {
        const params = modalSku.params ?? [];
        const verified = params.length > 0 && params.every((p) => p.verified);
        const missing = params.filter((p) => !String(p.value ?? '').trim());
        const officialBadge = officialParams.length === 0 ? '官网参数未抓取' : `官网已抓取 ${officialParams.length} 项`;
        return (
          <UIDialog open onOpenChange={(open) => { if (!open) setModalSku(null); }}>
            <UIDialogContent aria-label="型号参数详情" className="glass-modal wide sku-modal" data-ui="UI-M01">
              <div className="modal-head">
                <UIDialogTitle>{modalSku.sku} · 型号参数详情</UIDialogTitle>
                <div className="modal-head-actions">
                  <Btn sm data-ui="UI-M02-trigger" onClick={() => setModalRepairOpen((v) => !v)}>{modalRepairOpen ? '收起补参' : '官网补参'}</Btn>
                  <Btn sm onClick={() => setModalSku(null)}>关闭</Btn>
                </div>
              </div>
              <div className="meta-chips">
                <span className="meta-chip"><em>官网参数</em><strong>{officialParams.length} 项</strong></span>
                <span className="meta-chip"><em>受控槽位</em><strong>{params.length} 项</strong></span>
                <span className="meta-chip"><em>校验状态</em><strong>{verified ? '完整性校验通过' : '待校验'}</strong></span>
                <span className="meta-chip"><em>人工补录</em><strong>{hasManualEntry(modalSku) ? '是' : '否'}</strong></span>
                <span className="meta-chip"><em>型号角色</em>
                  <select className="role-edit-select" value={modalSku.role || 'unknown'} aria-label="型号角色"
                    onChange={(e) => changeSkuRole(modalSku.sku, e.target.value)}>
                    {Object.entries(ROLE_LABELS).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
                  </select>
                </span>
              </div>
              {modalRepairOpen && (
                <div className="supplement-panel" data-ui="UI-M02">
                  <span hidden data-ui="UI-L07" aria-hidden="true" />
                  <div className="supplement-head">
                    <strong>官网补参 · 仅针对当前型号</strong>
                    <span className={`supplement-badge ${officialParams.length === 0 ? 'warn' : ''}`}>{officialBadge}</span>
                  </div>
                  <p className="muted">从官网规格页抓取当前型号全部参数并留痕；仅补齐官网原值展示，不改动受控槽位证据等级。</p>
                  <p className="supplement-missing">受控槽位待补项（{missing.length} 项）：{missing.length === 0 ? '当前受控槽位均有值' : missing.map((p) => slotLabel(p.slot)).join('、')}</p>
                  <div className="supplement-actions">
                    <Btn sm primary disabled={backfillBusy} onClick={() => runOfficialBackfill(modalSku.sku)} title="点击后从官网抓取这个型号的参数并保存，不会自动替换型号">{backfillBusy ? '正在抓取…' : '从官网抓取并补参'}</Btn>
                    {officialMessage && <span className="muted">{humanizeMessage(officialMessage)}</span>}
                  </div>
                </div>
              )}
              <div className="detail-block">
                <div className="detail-block-head"><strong>官网全部参数（{officialParams.length} 项）</strong><span className="muted">官网原值原样展示 · 不参与选型</span></div>
                {officialParams.length === 0 ? (
                  <p className="muted detail-empty">本机还没有抓到这个型号的官网参数，点上方「官网补参」从官网抓取。</p>
                ) : (
                  <div className="table-wrap" style={{ maxHeight: 230 }}>
                    <table className="grid param-grid official-grid">
                      <colgroup><col style={{ width: '16%' }} /><col style={{ width: '29%' }} /><col /></colgroup>
                      <thead><tr><th>分类</th><th>官网参数名</th><th>官网原值</th></tr></thead>
                      <tbody>{officialParams.map((o, i) => (
                        <tr key={o.seq ?? i}><td>{o.category || '—'}</td><td>{o.name ?? '—'}</td><td>{o.value ?? '—'}</td></tr>
                      ))}</tbody>
                    </table>
                  </div>
                )}
              </div>
              <div className="detail-block">
                <div className="detail-block-head"><strong>受控槽位（{params.length} 项，参与配单选型）</strong><span className="muted">仅展示命中槽位映射的官网参数</span></div>
                {params.length === 0 ? (
                  <p className="muted detail-empty">该型号没有命中槽位映射的受控参数。</p>
                ) : (
                  <div className="table-wrap" style={{ maxHeight: 230 }}>
                    <table className="grid param-grid spec-grid">
                      <colgroup><col style={{ width: '19%' }} /><col style={{ width: '12%' }} /><col style={{ width: '20%' }} /><col style={{ width: '8%' }} /><col style={{ width: '8%' }} /><col style={{ width: '8%' }} /><col style={{ width: '25%' }} /></colgroup>
                      <thead><tr><th>槽位</th><th>归一值</th><th>原值</th><th>证据</th><th>已验</th><th>人工</th><th>来源</th></tr></thead>
                      <tbody>{params.map((p) => (
                        <tr key={p.slot}><td>{slotLabel(p.slot)}</td><td>{String(p.value ?? '').trim() === '' ? '待补' : p.value}</td><td>{String(p.raw ?? '').trim() === '' ? '—' : p.raw}</td><td>{p.grade || '—'}</td><td>{p.verified ? '是' : '否'}</td><td>{p.manual_entry ? '是' : '否'}</td><td className="clip" title={p.source_url ?? ''}>{p.source_url ?? '—'}</td></tr>
                      ))}</tbody>
                    </table>
                  </div>
                )}
              </div>
            </UIDialogContent>
          </UIDialog>
        );
      })()}
    </div>
  );
}

function FragmentRow({ s, unit, cost, selected, hovered, onEnter, onLeave, onOpen, roles }) {
  const [open, setOpen] = useState(false);
  const missing = (s.params ?? []).filter((p) => !String(p.value ?? '').trim());
  return (
    <>
      <tr className={selected ? 'selected' : ''} onMouseEnter={onEnter} onMouseLeave={onLeave} onDoubleClick={onOpen} title="双击查看官网参数和选型用到的参数">
        <td className="model" rowSpan={open ? 2 : 1}>{s.sku}</td>
        <td>{s.name || s.series || '—'}</td>
        <td><span className="tag">{roles.roleLabel(s.role)}</span></td>
        <td>{unit != null ? roles.money(unit) : '—'}</td>
        <td>{cost != null ? roles.money(cost) : '—'}</td>
        <td>{s.hot ? <span className="star">★</span> : <span style={{ color: 'var(--ink3)' }}>—</span>}</td>
        <td>{missing.length > 0 ? <span className="tag warn">待补 {missing.length}</span> : '已补全'}
          <Btn sm className="mini-btn" style={{ marginLeft: 4 }} onClick={() => setOpen((o) => !o)}>{open ? '收起' : '参数'}</Btn>
        </td>
      </tr>
      {open && (
        <tr className="param-line">
          <td colSpan={6}>
            {(s.params ?? []).length === 0 ? '暂无受控槽位' : (s.params ?? []).slice(0, 10).map((p) => `${slotLabel(p.slot)}：${p.value ?? '—'}`).join(' · ')}
            <Btn sm className="accent-link" style={{ marginLeft: 8 }} onClick={onOpen}>查看完整详情</Btn>
          </td>
        </tr>
      )}
    </>
  );
}
