/**
 * 展示层辅助函数：只做排版、筛选显示、本地记忆读写；不解析需求、不选型、不打分。
 */
export const PRICE_SOURCE_KEYS = {
  unit: 'ictwb.library.priceSource.unit',
  cost: 'ictwb.library.priceSource.cost',
};
export const TRANSPARENCY_KEY = 'ictwb.display.transparency';
export const MOTION_KEY = 'ictwb.display.motion';

export const NAV_ITEMS = [
  { id: 'plan', label: '出方案', icon: 'plan' },
  { id: 'specs', label: '型号规格', icon: 'cube' },
  { id: 'subs', label: '替代图谱', icon: 'refresh' },
  { id: 'cases', label: '规则经验', icon: 'doc' },
];

export const TABS = [
  ...NAV_ITEMS.map((item, index) => ({ ...item, key: `⌘${index + 1}` })),
  { id: 'settings', label: '设置', icon: 'settings', key: '⌘5' },
];

export const LIBRARY_TABS = ['specs', 'subs', 'cases'];

/** 本机大模型常见方案（默认地址由后端 `local_llm_settings.providers` 下发，壳层不内置网址）。 */
export const LOCAL_LLM_PROVIDERS = [
  { id: 'ollama', label: 'Ollama' },
  { id: 'lmstudio', label: 'LM Studio' },
  { id: 'llamacpp', label: 'llama.cpp' },
  { id: 'vllm', label: 'vLLM' },
  { id: 'custom', label: '自定义' },
];

export function localLlmPreset(id, providers = LOCAL_LLM_PROVIDERS) {
  const list = Array.isArray(providers) && providers.length ? providers : LOCAL_LLM_PROVIDERS;
  return list.find((p) => p.id === id) ?? list[0];
}

export function tierLabel(key) {
  if (key === 'economy') return '经济';
  if (key === 'balanced') return '均衡';
  if (key === 'performance') return '性能';
  return key ?? '';
}

export function money(value) {
  if (typeof value !== 'number' || Number.isNaN(value)) return '—';
  return value.toFixed(2);
}

export function percent(value) {
  const n = Math.max(0, Math.min(100, Number(value) || 0));
  return `${Math.round(n)}%`;
}

export function completeness(demandPreview, plan) {
  if (plan) return plan.tiers.length > 0 ? 100 : 0;
  if (!demandPreview) return 0;
  if (demandPreview.status === 'refused') return 0;
  return demandPreview.lines.length > 0 ? 60 : 0;
}

export function canRunPlan(demandPreview) {
  return Boolean(demandPreview && demandPreview.status !== 'refused' && demandPreview.lines.length > 0);
}

export function statusLabel(status) {
  if (status === 'parsed') return '已解析';
  if (status === 'normalized') return '归一化后解析';
  if (status === 'semantic') return '语义兜底后解析';
  if (status === 'external') return '外部 CLI 解析';
  if (status === 'local_llm') return '本机大模型解析';
  if (status === 'clarify') return '需补充数量';
  if (status === 'refused') return '未解析';
  if (status === 'error') return '调用失败';
  return status ?? '';
}

export function filterSkus(skus, query, role) {
  const q = String(query ?? '').trim().toLowerCase();
  return (skus ?? []).filter((s) => {
    if (role && s.role !== role) return false;
    if (!q) return true;
    return [s.sku, s.series, s.role, s.note]
      .filter(Boolean)
      .some((field) => String(field).toLowerCase().includes(q));
  });
}

function compactSearchText(value) {
  return String(value ?? '').toLowerCase().replace(/[^a-z0-9\u4e00-\u9fff]+/g, '');
}

function subsequenceScore(text, needle) {
  let ti = 0;
  let ni = 0;
  let lastHit = -2;
  let weight = 0;
  while (ti < text.length && ni < needle.length) {
    if (text[ti] === needle[ni]) {
      weight += lastHit === ti - 1 ? 4 : 1;
      if (ti === 0) weight += 3;
      lastHit = ti;
      ni += 1;
    }
    ti += 1;
  }
  return ni === needle.length ? weight : null;
}

// 改型搜索建议：先做子串匹配（型号 > 系列 > 描述 > 角色），再做连续/非连续子序列模糊匹配并排序。
export function fuzzyFilterSkus(skus, query, role = '', limit = 40) {
  const raw = String(query ?? '').trim().toLowerCase();
  const tokens = raw.split(/\s+/).filter(Boolean);
  if (!tokens.length) return filterSkus(skus, '', role).slice(0, limit);
  const compactQuery = compactSearchText(raw);
  const fieldWeights = [120, 70, 26, 34]; // sku、series、note、角色标签
  const scored = [];
  for (const s of skus ?? []) {
    if (role && s.role !== role) continue;
    const fields = [s.sku, s.series, s.note, roleLabel(s.role)]
      .map((v) => String(v ?? '').toLowerCase());
    const compactFields = fields.map(compactSearchText);
    let total = 0;
    let matchedAll = true;
    for (const token of tokens) {
      const nTok = compactSearchText(token);
      if (!nTok) continue;
      let best = -1;
      for (let fi = 0; fi < fields.length; fi += 1) {
        const idx = fields[fi].indexOf(token);
        if (idx >= 0) {
          const base = idx === 0 ? fieldWeights[fi] : fieldWeights[fi] * 0.62;
          best = Math.max(best, base - Math.min(idx, 24) * 0.4);
        }
      }
      if (best < 0) {
        // 模糊子序列只用于型号与系列，避免长描述偶然凑字母把网关/交换机混入 AP 候选。
        for (let fi = 0; fi < 2; fi += 1) {
          const sub = subsequenceScore(compactFields[fi], nTok);
          if (sub != null) best = Math.max(best, fieldWeights[fi] * 0.38 + Math.min(sub, 36) * 0.6);
        }
      }
      if (best < 0) { matchedAll = false; break; }
      total += best;
    }
    if (!matchedAll) continue;
    const skuLower = String(s.sku ?? '').toLowerCase();
    if (skuLower === raw || compactSearchText(skuLower) === compactQuery) total += 500;
    else if (skuLower.startsWith(raw)) total += 80;
    total += Math.max(0, 50 - skuLower.length) * 0.3;
    scored.push({ s, score: total });
  }
  scored.sort((a, b) => b.score - a.score || String(a.s.sku).localeCompare(String(b.s.sku)));
  return scored.slice(0, limit).map((x) => x.s);
}

export function rolesOf(skus) {
  return [...new Set((skus ?? []).map((s) => s.role).filter(Boolean))];
}

export const ROLE_LABELS = {
  finished: '成品整机',
  accessory: '配件',
  license: '授权',
  subassembly: '子件',
  bundle: '组合包',
  cable: '线缆',
  unknown: '未分类',
};

export const CLASS_LABELS = {
  switch: '交换机',
  chassis: '框式交换机',
  gateway: '出口网关',
  router: '路由器',
  firewall: '防火墙',
  ap: '无线 AP',
  ac: '无线控制器',
  bridge: '网桥',
  olt: 'OLT',
  onu: 'ONU',
  splitter: '分光器',
  controller: '控制器',
  poe_switch: 'PoE 交换机',
  out_of_scope: '库外物料',
};

export const SLOT_LABELS = {
  copper_ports: '电口数',
  copper_gige_ports: '千兆电口数',
  copper_2_5g_ports: '2.5G 电口数',
  fiber_ports: '光口数',
  fiber_10g_ports: '万兆光口数',
  fiber_40g_ports: '40G 光口数',
  combo_ports: '光电复用口数',
  form: '设备形态',
  poe: 'PoE 供电',
  poe_budget_w: 'PoE 供电预算（W）',
  poe_in_w: '受电功率（W）',
  power_max_w: '整机最大功耗（W）',
  poe_port_w: '单口 PoE 功率（W）',
  poe_in_ports: '受电口数',
  uplink_media: '上联介质',
  uplink_speed: '上联速率',
  uplink_split: '上联分光',
  uplink_sfp_ports: '上联 SFP 口数',
  load_type: '负载类型',
  need_wireless: '无线需求',
  need_ac: '无线控制器需求',
  ap_capacity: 'AP 带机量',
  wifi_rate_mbps: 'Wi-Fi 速率（Mbps）',
  wifi_standard: 'Wi-Fi 制式',
  pon_split_ports: '分光口数',
  pon_ethernet_adaptive: '分光口以太网自适应',
  splitter_downlink_ports: '分光器下联口数',
  onu_port_max: 'ONU 端口上限',
  onu_card_max: 'ONU 单卡上限',
  onu_access_max: 'ONU 接入上限',
  onu_access_max_with_gateway: '带网关 ONU 接入上限',
  layer3: '三层能力',
  switch_capacity_gbps: '交换容量（Gbps）',
  forwarding_mpps: '包转发率（Mpps）',
  fw_throughput_gbps: '防火墙吞吐量（Gbps）',
  mesh_managed_devices: '最大可管理设备数',
  card_slots: '业务槽位数',
  client_capacity: '整机带机量',
  ports: '端口数',
  switch_ports: '交换机端口数',
  terminals: '终端数',
  people: '人数',
  rooms: '房间数',
  aps: 'AP 数',
  scene: '场景',
};

export function roleLabel(role) {
  return ROLE_LABELS[role] ?? role ?? '';
}

export function classLabel(cls) {
  return CLASS_LABELS[cls] ?? cls ?? '';
}

export function slotLabel(slot) {
  return SLOT_LABELS[slot] ?? slot ?? '';
}

const RELATION_LABELS = {
  equivalent: '等价',
  successor: '升级 / 后继',
  discontinued: '停产',
  foreign_brand: '友商对应',
};

const SCOPE_LABELS = {
  auto: '自动替换',
  ask: '仅做提示',
};

export function relationLabel(relation) {
  return RELATION_LABELS[relation] ?? relation ?? '';
}

export function scopeLabel(scope) {
  return SCOPE_LABELS[scope] ?? scope ?? '';
}

export function missingParams(sku) {
  return (sku?.params ?? []).filter((p) => !String(p.value ?? '').trim());
}

export function hasManualEntry(sku) {
  return (sku?.params ?? []).some((p) => p.manual_entry);
}

export const PRICE_SOURCES = [
  { id: 'user', label: '用户参考价' },
  { id: 'core', label: '核心分销渠道参考价' },
  { id: 'normal', label: '普通渠道参考价' },
  { id: 'engineer', label: '工程商参考价' },
];

export function defaultPriceSource(slot) {
  return slot === 'cost' ? 'engineer' : 'user';
}

export function readPriceSource(storage, slot) {
  const def = defaultPriceSource(slot);
  try {
    const v = storage?.getItem(PRICE_SOURCE_KEYS[slot]);
    return PRICE_SOURCES.some((s) => s.id === v) ? v : def;
  } catch {
    return def;
  }
}

export function writePriceSource(storage, slot, value) {
  const v = PRICE_SOURCES.some((s) => s.id === value) ? value : defaultPriceSource(slot);
  try {
    storage?.setItem(PRICE_SOURCE_KEYS[slot], v);
  } catch {
    /* 本地记忆不可用时本次会话仍生效 */
  }
  return v;
}

export function priceForSource(sku, slot, sourceId) {
  if (slot === 'unit') return sourceId === 'user' ? sku?.price ?? null : null;
  return sourceId === 'engineer' || sourceId === 'normal' ? sku?.cost ?? null : null;
}

export function readFlag(storage, key, fallback = true) {
  try {
    const raw = storage?.getItem(key);
    if (raw === '0') return false;
    if (raw === '1') return true;
  } catch {
    /* 忽略 */
  }
  return fallback;
}

export function writeFlag(storage, key, value) {
  try {
    storage?.setItem(key, value ? '1' : '0');
  } catch {
    /* 忽略 */
  }
  return Boolean(value);
}

export function exportTargetName(tierKey) {
  return `ictwb-${tierKey}-external.csv`;
}

export function auditEntry(action, detail) {
  return {
    at: new Date().toISOString(),
    action,
    detail,
  };
}

export function formatAudit(entry) {
  return `${entry.at} · ${entry.action} · ${entry.detail}`;
}
// 外部重解析并生成方案：同一拍内清空旧派生覆盖并应用新 prefill（避免 runPlan 读旧闭包状态）。
export function prefillRefinementPatch(prefill, ctx = {}) {
  const answers = ctx.answers ?? {};
  const wiredPoints = String(ctx.wiredPoints ?? '');
  const indoorZones = String(ctx.indoorZones ?? '');
  const outdoorZones = String(ctx.outdoorZones ?? '');
  const scene = String(prefill?.scene ?? '').trim();
  const scopesIn = Array.isArray(prefill?.scopes) ? prefill.scopes : [];
  const rawRooms = prefill?.panel_rooms == null ? '' : String(prefill.panel_rooms).trim();
  const rawCamera = prefill?.camera_count == null ? '' : String(prefill.camera_count).trim();
  const active = Boolean(scene || scopesIn.length || rawRooms || rawCamera);
  const patch = { confirmed: {}, rowOverrides: {}, partOverridePayloads: {}, excludedAutoLayers: [] };
  if (!active) return patch;
  const answersNext = { ...answers };
  if (scene) answersNext.q_place = scene; else delete answersNext.q_place;
  const cameraCount = prefill?.camera_count == null ? '' : String(prefill.camera_count).trim();
  const panelRooms = rawRooms === '' ? '0' : rawRooms;
  const scopes = [];
  if (wiredPoints.trim() !== '') scopes.push('有线网');
  if (cameraCount !== '') scopes.push('监控网');
  if ((Number(panelRooms) || 0) > 0 || (Number(indoorZones) || 0) > 0 || (Number(outdoorZones) || 0) > 0) scopes.push('无线覆盖');
  return { ...patch, answers: answersNext, cameraCount, panelRooms, scopes };
}

/** 解析框式整机装配说明（自动格式与人工改子件格式都兼容）。 */
export function parseAssemblyItems(assembly) {
  const s = String(assembly ?? '').replace(/^组合型整机：/, '').split('；')[0];
  return s.split(' + ').map((part) => {
    let t = part.trim().replace(/（人工改子件）.*$/, '').trim();
    t = t.replace(/^(机箱|引擎|板卡|电源)\s+/, '').trim();
    const idx = t.lastIndexOf('×');
    if (idx < 0) return [t, 1];
    return [t.slice(0, idx).trim(), Number(t.slice(idx + 1)) || 1];
  });
}

/** 框式子件编辑：保留已有且可选的电源；没有就默认选第一个可选电源，避免默认「不配」漏配。 */
export function defaultChassisPsu(psus, current = '') {
  const skus = (psus ?? [])
    .map((o) => (typeof o === 'string' ? o : o?.sku))
    .filter(Boolean);
  if (current && skus.includes(current)) return current;
  return skus[0] ?? '';
}

// 改型加入案例经验防护：系统原配清单未修改时不得写入案例（与 A 版 canAddSkuCase 对齐）。
export function canAddSkuCase(targetSku, rowSku, hasOverride = false) {
  const target = String(targetSku ?? '').trim();
  return Boolean(target) && (target !== rowSku || Boolean(hasOverride));
}

/** 把技术报错翻译成用户能看懂的大白话：不暴露表名、字段名、错误码或键值。 */
export function humanizeMessage(raw) {
  let s = String(raw ?? '').trim();
  if (!s) return '';
  s = s.replace(/UNIQUE constraint failed:[^；。\n]*/gi, '数据重复了，可能已经存在同样的记录');
  s = s.replace(/FOREIGN KEY constraint failed/gi, '关联的数据不存在，操作没有完成');
  s = s.replace(/NOT NULL constraint failed/gi, '有必填内容没填，操作没有完成');
  s = s.replace(/database is locked/gi, '本地数据正被占用，请稍后再试');
  s = s.replace(/quote_file/gi, '报价单记录');
  s = s.replace(/sku_param_live|sku_param/gi, '型号参数');
  s = s.replace(/sku_official_param|official-params\.db/gi, '官网参数');
  s = s.replace(/spec-dump[^\s，。；]*/gi, '抓取记录');
  s = s.replace(/SPEC_API_BASE|ICTWB_[A-Z_]+/g, '官网补参地址');
  s = s.replace(/请求失败\s*@?\s*https?:\/\/\S+/gi, '连不上官网，请检查网络或设置里的官网补参地址');
  s = s.replace(/HTTP\s*\d+\s*@?\s*https?:\/\/\S+/gi, '官网暂时打不开，请稍后再试');
  s = s.replace(/HTTP\s*[45]\d\d/gi, '官网暂时打不开，请稍后再试');
  s = s.replace(/:?\s*http status:\s*\d+/gi, '');
  s = s.replace(/请求失败\s*@?/g, '连不上官网');
  s = s.replace(/响应非\s*JSON/gi, '官网返回的内容看不懂，可能是补参地址填错了');
  s = s.replace(/响应顶层非对象/gi, '官网返回的内容格式不对');
  s = s.replace(/响应读取失败/gi, '读取官网返回内容失败');
  s = s.replace(/空\s*specItems|specItems/gi, '官网参数');
  s = s.replace(/空\s*data|data\s*为空/gi, '官网没有返回可用参数');
  s = s.replace(/code\s*非\s*0/gi, '官网返回异常');
  s = s.replace(/sqlite|rusqlite/gi, '本地数据库'); // m5-shells-allow: ui-redaction
  s = s.replace(/\bsku\b/gi, '型号');
  s = s.replace(/\bunknown\b/gi, '未分类');
  s = s.replace(/E1-s/gi, '官网参考');
  s = s.replace(/\bToken\b/gi, '账号口令');
  s = s.replace(/\bempty_rewrite\b/gi, '没有从需求里识别出可配单的设备，请检查设备名称、数量和类型是否写清楚');
  s = s.replace(/\bno_[a-z][a-z0-9_]*\b/gi, '需求内容不完整');
  s = s.replace(/\b[a-z]+_[a-z0-9_]+\b/g, (m) => (/^[a-z_]+$/.test(m) ? '相关内容' : m));
  s = s.replace(/(TypeError|ReferenceError|Error):\s*/g, '');
  s = s.replace(/退出码\s*\d+/g, '执行失败');
  s = s.replace(/[（(]\s*[）)]/g, '');
  s = s.replace(/\s{2,}/g, ' ');
  s = s.replace(/：\s*：/g, '：').replace(/；\s*；/g, '；');
  s = s.replace(/^[：；，\s]+|[：；，\s]+$/g, '');
  if (!s || /^(undefined|null|\[object Object\])$/i.test(s)) return '操作没有成功，请稍后再试';
  return s;
}
