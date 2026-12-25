'use strict';

// Tauri içinde değilsek (tarayıcıda önizleme) mock.js'teki sahte arka ucu kullan.
const inTauri = !!(window.__TAURI__ && window.__TAURI__.core);
const invoke = inTauri ? window.__TAURI__.core.invoke : window.mockInvoke;

const $ = (id) => document.getElementById(id);
const SVGNS = 'http://www.w3.org/2000/svg';
function svgEl(tag, attrs = {}) {
  const e = document.createElementNS(SVGNS, tag);
  for (const k in attrs) e.setAttribute(k, attrs[k]);
  return e;
}
const clone = (o) => JSON.parse(JSON.stringify(o));
const esc = (t) => String(t).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
function loadJSON(k) { try { return JSON.parse(localStorage.getItem(k)) || null; } catch (_) { return null; } }
function save(k, v) { try { localStorage.setItem(k, typeof v === 'string' ? v : JSON.stringify(v)); } catch (_) { /* yoksay */ } }

// ───────── Kilitler: sağ tık, seçim ve sürükleme kapalı ─────────
for (const ev of ['contextmenu', 'selectstart', 'dragstart']) {
  addEventListener(ev, (e) => e.preventDefault());
}

const state = {
  tab: 'home', st: null, live: null, info: null,
  curve: null, userFan: false, dirty: false, viewKey: null, dragging: false,
  lastFan: loadJSON('lastFan'), customCurve: loadJSON('customCurve'),
  ledBright: 2, zoneBright: 2, ledType: 'keyboard', ledInit: false,
  cpuEditing: false,
};

// ───────── Küçük yardımcılar ─────────
function setTxt(id, v) { const e = $(id), s = String(v); if (e.textContent !== s) e.textContent = s; }
const ghz = (mhz) => (mhz == null ? '--' : (mhz / 1000).toFixed(2));
const gb = (mib) => (mib == null ? '--' : (mib / 1024).toFixed(1));
function setTemp(id, t) {
  const e = $(id);
  setTxt(id, t == null ? '--' : Math.round(t));
  e.classList.toggle('warn', t >= 80 && t < 90);
  e.classList.toggle('hot', t >= 90);
}
function setActive(container, pred) {
  container.querySelectorAll('button').forEach((b) => {
    const on = pred(b);
    b.classList.toggle('active', on);
    b.setAttribute('aria-pressed', on);
  });
}
const hex = (c) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16));
const rgbHex = (a) => '#' + a.map((v) => v.toString(16).padStart(2, '0')).join('');

let toastTimer;
function toast(msg, err = false) {
  const t = $('toast');
  t.textContent = msg;
  t.className = 'toast' + (err ? ' err' : '');
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 2600);
}

// onOk: servis kabul ettikten sonra, ekran yenilenmeden önce çalışır (yerel kaydı güncellemek için).
async function act(cmd, args, okMsg, onOk) {
  statusGen++; // uygulama başlamadan önce yola çıkmış durum yanıtları atılır
  try {
    await invoke(cmd, args);
    if (onOk) onOk();
    if (okMsg) toast(okMsg);
    await refreshStatus();
    return true;
  } catch (e) {
    toast(String(e), true);
    return false;
  }
}

// ───────── Temalar ─────────
const THEMES = [
  ['kobalt', 'Kobalt'], ['kor', 'Kor'], ['zumrut', 'Zümrüt'], ['ametist', 'Ametist'], ['sakayik', 'Şakayık'],
  ['buzul', 'Buzul'], ['kizilcik', 'Kızılcık'], ['kehribar', 'Kehribar'], ['grafit', 'Grafit'], ['gunisigi', 'Gün Işığı'],
];
function applyTheme(id) {
  if (!THEMES.some((t) => t[0] === id)) id = 'kobalt';
  document.documentElement.dataset.theme = id;
  save('theme', id);
  document.querySelectorAll('#themes .theme').forEach((b) => b.setAttribute('aria-pressed', b.dataset.id === id));
}
function buildThemes() {
  $('themes').innerHTML = THEMES.map(([id, name]) =>
    `<button class="theme" data-theme="${id}" data-id="${id}" aria-pressed="false" aria-label="${tr(name)}" title="${tr(name)}"></button>`).join('');
  $('themes').addEventListener('click', (e) => { const b = e.target.closest('.theme'); if (b) applyTheme(b.dataset.id); });
  applyTheme(localStorage.getItem('theme') || 'kobalt');
}

// ───────── Sekmeler ─────────
const TITLES = { home: tr('Ana Sayfa'), gpu: tr('Ekran kartı'), cpu: tr('İşlemci'), rgb: tr('RGB klavye'), fan: tr('Fanlar'), history: tr('Geçmiş'), settings: tr('Ayarlar') };
const LIVE_TABS = ['home', 'gpu', 'cpu'];

function go(tab) {
  if (!TITLES[tab]) tab = 'home';
  state.tab = tab;
  document.querySelectorAll('.page').forEach((p) => (p.hidden = p.id !== 'page-' + tab));
  document.querySelectorAll('#rail .tab').forEach((b) => {
    const on = b.dataset.tab === tab;
    b.classList.toggle('active', on);
    b.setAttribute('aria-selected', on);
    b.tabIndex = on ? 0 : -1;
  });
  $('title').textContent = TITLES[tab];
  save('tab', tab);
  renderAll();
  if (tab === 'fan') requestAnimationFrame(() => { resizeCurve(); drawCurve(); });
  pollLive();
  if (tab === 'history') pollHistory();
}
$('rail').addEventListener('click', (e) => { const b = e.target.closest('.tab'); if (b) go(b.dataset.tab); });
$('rail').addEventListener('keydown', (e) => {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
  const tabs = [...document.querySelectorAll('#rail .tab')];
  const i = tabs.findIndex((b) => b.dataset.tab === state.tab);
  const n = tabs[(i + (e.key === 'ArrowDown' ? 1 : tabs.length - 1)) % tabs.length];
  go(n.dataset.tab); n.focus(); e.preventDefault();
});

// ───────── Halka gösterge (dilimli) ve çizgi grafik ─────────
function makeRing(svg, n = 48) {
  svg.setAttribute('viewBox', '0 0 140 140');
  const segs = [];
  for (let i = 0; i < n; i++) {
    const a = ((135 + (270 * i) / (n - 1)) * Math.PI) / 180;
    const l = svgEl('line', { class: 'seg-l', x1: 70 + 50 * Math.cos(a), y1: 70 + 50 * Math.sin(a), x2: 70 + 63 * Math.cos(a), y2: 70 + 63 * Math.sin(a) });
    svg.appendChild(l); segs.push(l);
  }
  let last = -1;
  return {
    set(pct) {
      const k = pct == null ? 0 : Math.round((Math.max(0, Math.min(100, pct)) / 100) * n);
      if (k === last) return;
      last = k;
      segs.forEach((s, i) => s.classList.toggle('on', i < k));
    },
  };
}

const HIST_N = 60;
function makeSpark(svg) {
  svg.setAttribute('viewBox', '0 0 100 40');
  svg.setAttribute('preserveAspectRatio', 'none');
  for (const y of [10, 20, 30]) svg.appendChild(svgEl('line', { class: 'g', x1: 0, x2: 100, y1: y, y2: y }));
  const area = svgEl('path', { class: 'area' }), line = svgEl('path', { class: 'line' });
  svg.append(area, line);
  return {
    draw(arr, min = 0, max = 100) {
      if (arr.length < 2) { line.setAttribute('d', ''); area.setAttribute('d', ''); return; }
      const step = 100 / (HIST_N - 1), span = max - min || 1;
      const pts = arr.map((v, i) => [100 - (arr.length - 1 - i) * step, 38 - Math.max(0, Math.min(1, (v - min) / span)) * 36]);
      const d = 'M' + pts.map((p) => p[0].toFixed(2) + ' ' + p[1].toFixed(2)).join('L');
      line.setAttribute('d', d);
      area.setAttribute('d', d + `L100 40L${pts[0][0].toFixed(2)} 40Z`);
    },
  };
}

const hist = { cpow: [], cpu: [], core: {}, coreUse: {}, g3d: [], gtemp: [], gpow: [], gmem: [], genc: [], gdec: [] };
// İşletim sistemi (win_style'dan): Windows'ta Linux'a özgü komut önerileri gösterilmez.
let isWindows = /Windows/i.test(navigator.userAgent);
function push(a, v) { a.push(v); if (a.length > HIST_N) a.shift(); }

const ringCpu = makeRing($('ring-cpu')), ringGpu = makeRing($('ring-gpu'));
const sparkCpow = makeSpark($('spark-cpow')), sparkCpu = makeSpark($('spark-cpu')), sparkGpu = makeSpark($('spark-gpu'));

// Grafik panelleri (Ekran kartı ve İşlemci sekmeleri)
const GCH = [
  { id: 'g3d', t: tr('3D / Grafik'), big: true, f: (v) => pctTxt(Math.round(v)) },
  { id: 'gtemp', t: tr('Sıcaklık'), min: 30, max: 100, f: (v) => `${Math.round(v)} °C` },
  { id: 'gpow', t: tr('Güç çekimi'), auto: true, f: (v) => `${v.toFixed(0)} W` },
  { id: 'gmem', t: tr('Bellek denetleyicisi'), f: (v) => pctTxt(Math.round(v)) },
  { id: 'genc', t: tr('Video kodlama'), f: (v) => pctTxt(Math.round(v)) },
  { id: 'gdec', t: tr('Video çözme'), f: (v) => pctTxt(Math.round(v)) },
];
function buildCharts(box, defs) {
  for (const c of defs) {
    const d = document.createElement('div');
    d.className = 'chart' + (c.big ? ' c-big' : '');
    d.innerHTML = `<header><span class="t">${c.t}</span><b class="val">--</b></header><div class="plot">${c.big ? '<span class="cap">' + tr('Son 60 saniye') + '</span>' : ''}<svg class="spark" aria-hidden="true"></svg></div>`;
    box.appendChild(d);
    c.val = d.querySelector('.val');
    c.spark = makeSpark(d.querySelector('svg'));
  }
}
function drawCharts(defs) {
  for (const c of defs) {
    const arr = hist[c.id];
    const max = c.auto ? Math.max(30, Math.ceil(Math.max(...arr, 0) / 10) * 10) : c.max ?? 100;
    c.spark.draw(arr, c.min ?? 0, max);
    c.val.textContent = arr.length ? c.f(arr[arr.length - 1]) : '--';
  }
}
function buildGpuCharts() {
  buildCharts($('gcharts'), GCH);
  const sl = document.createElement('div');
  sl.className = 'sleep'; sl.id = 'gpu-sleep'; sl.hidden = true;
  sl.textContent = tr('Ekran kartı uykuda. Pil ömrü için uyandırılmıyor; kullanılmaya başlayınca veriler görünür.');
  $('gcharts').appendChild(sl);
}

// ───────── Canlı veri (1 sn) ─────────
let liveBusy = false;
async function pollLive() {
  if (liveBusy || document.hidden || state.trayHidden || !(state.compact || LIVE_TABS.includes(state.tab))) return;
  liveBusy = true;
  try { applyLive(await invoke('live_stats')); } catch (_) { /* servis/GPU yoksa sessiz geç */ } finally { liveBusy = false; }
}

function applyLive(l) {
  state.live = l;
  push(hist.cpu, l.cpu.usage ?? 0);
  push(hist.cpow, state.st?.cpu?.power_w ?? 0);
  for (const c of l.cpu.cores) {
    push((hist.core[c.id] ||= []), c.freq_mhz ?? 0);
    push((hist.coreUse[c.id] ||= []), c.usage ?? 0);
  }
  const g = l.gpu;
  const on = g && g.state === 'active';
  push(hist.g3d, on ? g.util_gpu ?? 0 : 0);
  push(hist.gmem, on ? g.util_mem ?? 0 : 0);
  push(hist.genc, on ? g.util_enc ?? 0 : 0);
  push(hist.gdec, on ? g.util_dec ?? 0 : 0);
  push(hist.gpow, on ? g.power_w ?? 0 : 0);
  push(hist.gtemp, state.st?.telemetry?.gpu_temp_c ?? 0);
  renderAll();
}

// ───────── Çizim: her sekme yalnızca görünürken güncellenir ─────────
function renderAll() {
  if (state.compact) { renderCompact(); return; }
  switch (state.tab) {
    case 'home': renderHome(); break;
    case 'gpu': renderGpu(); break;
    case 'cpu': renderCpuLive(); break;
    case 'fan': if (!state.dragging && state.viewKey) drawCurve(); break;
    case 'history': renderHistory(); break;
    default: break;
  }
}

let coreCount = 0;
function updateCores(cores) {
  const box = $('cores');
  if (cores.length !== coreCount) {
    coreCount = cores.length;
    box.innerHTML = cores.map((c) => `<div class="core" title="${c.kind === 'P' ? trf`Performans çekirdeği, iş parçacığı ${c.id}` : c.kind === 'E' ? trf`Verimlilik çekirdeği, iş parçacığı ${c.id}` : trf`İş parçacığı ${c.id}`}">` +
      `<div class="row"><span class="cl">${c.kind ? `<em>${c.kind}</em>` : ''}${c.id}</span><span class="cf">0<u>GHz</u></span></div><div class="bar"><i></i></div></div>`).join('');
  }
  if (box.hidden) return; // kapalıyken çizme
  [...box.children].forEach((el, i) => {
    const c = cores[i]; if (!c) return;
    el.querySelector('.cf').firstChild.nodeValue = ghz(c.freq_mhz);
    el.querySelector('.bar i').style.width = Math.round(c.usage ?? 0) + '%';
  });
}

function topCore(cores) {
  let best = null;
  for (const c of cores) if (c.freq_mhz != null && (!best || c.freq_mhz > best.freq_mhz)) best = c;
  return best;
}
const coreName = (c) => `${c.kind || ''}${c.id}`;

function shortCpu(n) {
  return (n || '').replace(/\((R|TM)\)/g, '').replace(/^\d+(st|nd|rd|th) Gen Intel\s+/, '').replace(/\s+/g, ' ').trim();
}
const PROFILE_NAME = { turbo: 'Turbo', balanced: tr('Dengeli'), silent: tr('Sessiz') };
function cpuProfileName(st) {
  const s = st?.cpu_setting;
  if (!s) return tr('Varsayılan');
  return s.type === 'preset' ? PROFILE_NAME[s.preset] : s.type === 'custom' ? tr('Özel') : tr('Varsayılan');
}

function renderHome() {
  const st = state.st, l = state.live, tel = st?.telemetry;
  setTemp('h-cpu-temp', tel?.cpu_temp_c);
  setTemp('h-gpu-temp', tel?.gpu_temp_c);
  if (st?.cpu) {
    const lim = st.cpu.limits;
    setTxt('h-cpu-pl', lim ? `${lim.pl1_w} / ${lim.pl2_w}` : '--');
    const pw = st.cpu.power_w;
    setTxt('h-cpu-pow', pw == null ? '--' : pw.toFixed(1));
  }
  if (!l) return;
  const c = l.cpu;
  ringCpu.set(c.usage);
  setTxt('h-cpu-use', c.usage == null ? '--' : Math.round(c.usage));
  $('h-cpu-use').classList.toggle('pct', c.usage != null);
  const top = topCore(c.cores);
  setTxt('h-cpu-freq', top ? ghz(top.freq_mhz) : '--');
  sparkCpu.draw(hist.cpu);
  updateCores(c.cores);

  const g = l.gpu;
  if (!g) {
    setTxt('h-gpu-name', tr('bulunamadı'));
    ringGpu.set(0); setTxt('h-gpu-use', '--'); $('h-gpu-use').classList.remove('pct');
    return;
  }
  if (g.state === 'suspended') {
    ringGpu.set(0); setTxt('h-gpu-use', tr('Uykuda')); $('h-gpu-use').classList.remove('pct');
    setTxt('h-gpu-uselbl', tr('okunmuyor'));
    ['h-gpu-freq', 'h-gpu-vram', 'h-gpu-pow'].forEach((id) => setTxt(id, '--'));
  } else {
    if (g.name) setTxt('h-gpu-name', g.name);
    ringGpu.set(g.util_gpu);
    setTxt('h-gpu-use', g.util_gpu ?? '--'); $('h-gpu-use').classList.toggle('pct', g.util_gpu != null);
    setTxt('h-gpu-uselbl', tr('3D kullanımı'));
    setTxt('h-gpu-freq', ghz(g.clock_gr_mhz));
    setTxt('h-gpu-vram', g.mem_used_mib == null ? '--' : `${gb(g.mem_used_mib)} / ${gb(g.mem_total_mib)}`);
    setTxt('h-gpu-pow', g.power_w == null ? '--' : g.power_w.toFixed(0));
  }
  sparkGpu.draw(hist.g3d);
}

function renderStrip() { // alt şerit: fan, bellek, disk, modlar (Ana Sayfa)
  const st = state.st, l = state.live, i = state.info;
  if (st) {
    for (const k of ['cpu', 'gpu']) {
      const rpm = st.telemetry?.[k + '_fan_rpm'];
      setTxt(`f-${k}-rpm`, rpm ?? '--');
      setTxt(`f-${k}-pct`, st.fan[k + '_percent'] != null ? pctTxt(st.fan[k + '_percent']) : 'EC');
      const ic = $('fi-' + k);
      ic.classList.toggle('run', rpm > 0);
      if (rpm > 0) ic.style.setProperty('--spin', (6000 / rpm).toFixed(2) + 's');
    }
    setTxt('m-power', { turbo: 'Turbo', balanced: tr('Dengeli'), silent: tr('Sessiz') }[st.power_mode] || '--');
    setTxt('m-fan', FAN_LABEL[state.viewKey] || '--');
  }
  const ru = l ? l.ram_used_gb : i?.ram_used_gb, rt = l ? l.ram_total_gb : i?.ram_total_gb;
  if (rt) { setTxt('m-ram', `${ru.toFixed(1)} / ${rt.toFixed(1)}`); $('m-ram-bar').style.width = (ru / rt) * 100 + '%'; }
  renderBattery(l?.battery);
  if (i && i.disk_total_gb) { setTxt('m-disk', `${i.disk_used_gb.toFixed(0)} / ${i.disk_total_gb.toFixed(0)}`); $('m-disk-bar').style.width = (i.disk_used_gb / i.disk_total_gb) * 100 + '%'; }
}


const BAT_STATUS = { 'Charging': tr('Şarj oluyor'), 'Discharging': tr('Pilde'), 'Not charging': tr('Şarj etmiyor'), 'Full': tr('Dolu') };
function renderBattery(b) {
  if (!b) { setTxt('b-pct', '--'); setTxt('b-sub', tr('Batarya yok')); $('b-bar').style.width = '0%'; return; }
  setTxt('b-pct', b.percent ?? '--');
  $('b-bar').style.width = (b.percent ?? 0) + '%';
  const st = BAT_STATUS[b.status] || b.status;
  const w = b.power_w != null && b.power_w > 0.5 ? ` · ${b.power_w.toFixed(0)} W` : '';
  const h = b.health_percent != null ? trf`Sağlık ${pctTxt(b.health_percent.toFixed(0))}` : '';
  setTxt('b-sub', `${st}${w}`);
  $('b-sub').title = h;
}

function renderGpu() {
  const l = state.live, g = l?.gpu, tel = state.st?.telemetry;
  setTemp('g-temp', tel?.gpu_temp_c);
  $('gpu-sleep').hidden = !(g && g.state === 'suspended');
  const act = g && g.state === 'active';
  setTxt('g-clk', act ? ghz(g.clock_gr_mhz) : '--');
  setTxt('g-memclk', act ? ghz(g.clock_mem_mhz) : '--');
  setTxt('g-vram', act && g.mem_used_mib != null ? `${gb(g.mem_used_mib)} / ${gb(g.mem_total_mib)}` : '--');
  $('g-vram-bar').style.width = act && g.mem_total_mib ? (g.mem_used_mib / g.mem_total_mib) * 100 + '%' : '0%';
  setTxt('g-pst', act ? g.pstate || '--' : g && g.state === 'suspended' ? tr('Uykuda') : '--');
  drawCharts(GCH);
}

// İşlemci sekmesi: her iş parçacığı ayrı kutuda; P ve E çekirdekleri ayrı gruplarda.
const coreCells = [];
function buildCoreCells(cores) {
  coreCells.length = 0;
  const hybrid = cores.some((c) => c.kind);
  $('cg-e').hidden = !hybrid;
  setTxt('cg-p-t', hybrid ? tr('Performans çekirdekleri (P)') : tr('Çekirdekler'));
  const html = { P: '', E: '' };
  for (const c of cores) {
    html[c.kind === 'E' ? 'E' : 'P'] += `<div class="cc" id="cc${c.id}"><div class="row"><span class="cl">${c.kind ? `<em>${c.kind}</em>` : ''}${c.id}</span>` +
      `<span class="cf">0<u>GHz</u></span></div><svg class="spark" aria-hidden="true"></svg></div>`;
  }
  $('cg-p-grid').innerHTML = html.P;
  $('cg-e-grid').innerHTML = html.E;
  for (const c of cores) {
    const el = $('cc' + c.id);
    coreCells.push({ id: c.id, el, cf: el.querySelector('.cf'), spark: makeSpark(el.querySelector('svg')) });
  }
}

function renderCpuLive() {
  const l = state.live, st = state.st;
  setTemp('c-temp', st?.telemetry?.cpu_temp_c);
  if (l) {
    const top = topCore(l.cpu.cores);
    setTxt('c-freq', top ? ghz(top.freq_mhz) : '--');
    setTxt('c-freq-u', top ? 'GHz · ' + coreName(top) : 'GHz');
    setTxt('c-use', l.cpu.usage == null ? '--' : Math.round(l.cpu.usage));
    if (coreCells.length !== l.cpu.cores.length) buildCoreCells(l.cpu.cores);
    const max = l.cpu.max_mhz || 4500;
    l.cpu.cores.forEach((c, i) => {
      const cell = coreCells[i]; if (!cell) return;
      // Frekansı bilinmeyen çekirdekte (Windows'ta E çekirdekleri) kullanım yüzdesi gösterilir.
      const byUse = c.freq_mhz == null && c.usage != null;
      cell.cf.firstChild.nodeValue = byUse ? Math.round(c.usage) : ghz(c.freq_mhz);
      cell.cf.lastChild.textContent = byUse ? '%' : 'GHz';
      cell.el.title = byUse ? tr('Bu çekirdeğin frekansı Windows\'ta okunamıyor; kullanım gösteriliyor.') : '';
      cell.el.classList.toggle('top', top && c.id === top.id);
      cell.spark.draw(byUse ? hist.coreUse[c.id] || [] : hist.core[c.id] || [], 0, byUse ? 100 : max);
    });
  }
  const pw = st?.cpu?.power_w;
  setTxt('c-pow', pw == null ? '--' : pw.toFixed(1));
  const pk = Math.max(0, ...hist.cpow);
  sparkCpow.draw(hist.cpow, 0, Math.max(30, Math.ceil(pk / 10) * 10));
  setTxt('c-pow-sub', pw == null ? (state.st ? tr('ölçülüyor…') : tr('servis yok')) : trf`en çok ${pk.toFixed(0)} W`);
  const lim = st?.cpu?.limits;
  setTxt('c-pl', lim ? `${lim.pl1_w} / ${lim.pl2_w}` : '--');
}

// Çekirdek listesini aç / kapat
$('cores-toggle').addEventListener('click', () => {
  const open = $('cores').hidden;
  $('cores').hidden = !open;
  $('cpu-plot').hidden = open;
  $('cores-toggle').setAttribute('aria-expanded', open);
  $('cores-toggle').title = open ? tr('Çekirdekleri gizle') : tr('Tüm çekirdekleri göster');
  renderHome();
});

// ───────── Durum (servis, 2 sn) ─────────
function applyStatus(st) {
  state.st = st;
  setTxt('conn', trf`Servis bağlı · v${st.version}`);
  $('conn').className = 'pill on';
  $('banner').hidden = true;
  $('emergency').hidden = !st.fan.emergency;
  setTxt('a-ver', 'v' + st.version);
  setTxt('last-error', st.last_error || tr('yok'));

  setActive($('power'), (b) => b.dataset.mode === st.power_mode);
  if (!state.userFan) highlightFan(st);
  showCpu(st);
  initLed(st.led);
  profSync('rgb', st.led);

  renderStrip();
  renderAll();
}

let statusGen = 0; // eski (gecikmiş) durum yanıtları yenisinin üstüne yazmasın
async function refreshStatus() {
  if (state.trayHidden) return; // tepside gizliyken yoklama yok (pil)
  const g = ++statusGen;
  try {
    const st = await invoke('status');
    if (g !== statusGen) return;
    applyStatus(st);
  } catch (e) {
    if (g !== statusGen) return;
    state.st = null;
    setTxt('conn', tr('Servis bağlı değil'));
    $('conn').className = 'pill off';
    $('banner').textContent = isWindows
      ? tr('Servise bağlanılamadı: {0} Hizmetler\'de "Xeliburcenter" servisinin çalıştığını kontrol et.', e)
      : tr('Servise bağlanılamadı: {0} Servisi `systemctl status xeliburcenterd`, grubu `groups` komutuyla kontrol et.', e);
    $('banner').hidden = false;
  }
}

async function refreshInfo() {
  try {
    const i = await invoke('system_info');
    state.info = i;
    setTxt('model', `${i.vendor} ${i.model}`.trim());
    setTxt('h-cpu-name', shortCpu(i.cpu_name));
    if (!state.live?.gpu?.name && i.gpu) setTxt('h-gpu-name', i.gpu.name);
    renderStrip();
  } catch (_) { /* bilgi isteğe bağlı */ }
}

// ───────── Ayarlar: sistem özellikleri ve güncelleme ─────────
const specValue = (v) => { const m = /^(.*), (\d+) iş parçacığı$/.exec(v); return m ? trf`${m[1]}, ${m[2]} iş parçacığı` : v; };
async function loadSpecs() {
  try {
    $('a-specs').replaceChildren(...(await invoke('system_specs')).map(({ k, v }) => {
      const row = document.createElement('div'); row.className = 'kv';
      for (const [c, t] of [['k', k], ['v', v]]) { const s = document.createElement('span'); s.className = c; s.textContent = c === 'k' ? tr(t) : specValue(t); if (c === 'v') s.title = s.textContent; row.append(s); }
      return row;
    }));
  } catch (_) { /* bilgi isteğe bağlı */ }
}
loadSpecs();

const upd = { found: null, busy: false };
function updShow(text, button) { $('upd-t').textContent = text; $('upd-b').textContent = button; $('upd-b').disabled = upd.busy; }
/** Güncelleyicinin İngilizce hatasını kullanıcının dilinde kısa bir cümleye çevirir. */
function updErr(e) {
  const s = String(e);
  if (s === 'Yayınlanmış sürüm bulunamadı.' || s === 'İnternete ulaşılamadı.') return tr(s);
  if (/imzası doğrulanamadı/.test(s)) return tr('İndirilen dosyanın imzası tutmadı, kurulmadı.');
  if (/valid release JSON/i.test(s)) return tr('Yayınlanmış sürüm bulunamadı.');
  if (/signature|minisign/i.test(s)) return tr('İndirilen dosyanın imzası tutmadı, kurulmadı.');
  if (/error sending request|dns|connect|network|timed? ?out/i.test(s)) return tr('İnternete ulaşılamadı.');
  return trf`Güncelleme başarısız: ${s}`;
}
/** quiet: kendiliğinden denetim; internet yoksa hata göstermez. */
async function updCheck(quiet) {
  if (upd.busy) return;
  upd.busy = true; updShow(tr('Denetleniyor…'), tr('Denetle'));
  try {
    upd.found = await invoke('update_check');
    upd.busy = false;
    if (upd.found) {
      updShow(trf`Yeni sürüm var: v${upd.found.version}` + (upd.found.notes ? ' · ' + upd.found.notes : ''), tr('Güncelle'));
      if (quiet) toast(trf`Yeni sürüm var: v${upd.found.version}. Ayarlar'dan güncelleyebilirsin.`);
    } else updShow(tr('En güncel sürümü kullanıyorsun.'), tr('Denetle'));
  } catch (e) { upd.busy = false; upd.found = null; updShow(quiet ? tr('Henüz denetlenmedi.') : updErr(e), tr('Denetle')); }
}
async function updInstall() {
  upd.busy = true; updShow(tr('İndiriliyor…'), tr('Güncelle'));
  try { await invoke('update_install'); } catch (e) { upd.busy = false; updShow(updErr(e), tr('Güncelle')); }
}
$('upd-b').addEventListener('click', () => (upd.found ? updInstall() : updCheck(false)));
window.__TAURI__?.event?.listen('update-progress', (e) => updShow(e.payload >= 100 ? tr('Kurulum başlıyor. Sistem izin isterse onayla.') : trf`İndiriliyor… ${pctTxt(e.payload)}`, tr('Güncelle')));
Promise.resolve(invoke('update_enabled')).then((on) => {
  if (!on) return;
  $('upd').hidden = false;
  setTimeout(() => updCheck(true), 10000);
  setInterval(() => { if (!upd.found) updCheck(true); }, 12 * 3600 * 1000);
}).catch(() => {});

// ───────── Güç modu (Ekran kartı sekmesi) ─────────
$('power').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  act('set_power', { mode: b.dataset.mode }, trf`Güç modu: ${b.textContent}`);
});

// ───────── Fanlar ─────────
const PRESET_TEMPS = [40, 50, 55, 60, 70, 75, 85, 95];
const PRESETS = {
  silent: [20, 25, 30, 35, 45, 60, 80, 100],
  balanced: [25, 30, 40, 50, 60, 75, 90, 100],
  turbo: [35, 45, 55, 65, 80, 90, 100, 100],
};
function presetCurve(name) {
  const pts = PRESET_TEMPS.map((t, i) => [t, PRESETS[name][i]]);
  return { cpu: pts, gpu: pts.map((p) => p.slice()), shared_temp: true };
}
function defaultCurve() { const c = presetCurve('balanced'); c.shared_temp = false; return c; }
const FAN_LABEL = { auto: tr('Otomatik'), 'preset:silent': tr('Sessiz'), 'preset:balanced': tr('Dengeli'), 'preset:turbo': 'Turbo', custom: tr('Özel eğri'), manual: tr('Sabit hız') };

function saveCustomCurve(c) { state.customCurve = clone(c); save('customCurve', state.customCurve); }
function saveLastFan(v) { state.lastFan = v; save('lastFan', v); }

function guessPreset(curve) {
  if (!curve || !curve.shared_temp) return null;
  const sig = curve.cpu.map((p) => p[1]).join(',');
  return { '20,25,30,35,45,60,80,100': 'silent', '25,30,40,50,60,75,90,100': 'balanced', '35,45,55,65,80,90,100,100': 'turbo' }[sig] || null;
}

function highlightFan(st) {
  const m = st.fan.mode;
  let serverCurve = st.fan.curve, key = null;
  if (m === 'auto') key = 'auto';
  else if (m === 'manual') key = 'manual';
  else {
    const p = guessPreset(st.fan.curve);
    if (p) key = 'preset:' + p;
    else if (st.fan.curve) key = 'custom';
    else if (state.lastFan?.kind === 'preset') key = 'preset:' + state.lastFan.name; // eski servis: eğri bilgisi yok
    else if (state.lastFan?.kind === 'custom') { key = 'custom'; serverCurve = state.lastFan.curve; }
  }
  showFanPanels(key, serverCurve, !!st.fan.curve);
}

// Hazır profiller salt görüntülenir; noktalar yalnızca "Özel eğri"de düzenlenir.
function showFanPanels(key, serverCurve, fromServer = false) {
  setActive($('fanmode'), (b) => b.dataset.fan === key);
  const isPreset = !!key && key.startsWith('preset:');
  const showCurve = key === 'custom' || isPreset;
  $('curve-box').hidden = !showCurve;
  $('fan-empty').hidden = showCurve;
  $('fan-custom').hidden = key !== 'custom';
  $('fan-manual').hidden = key !== 'manual';
  $('curve-hint').hidden = !showCurve;
  $('curve-hint').textContent = isPreset
    ? tr('Hazır profil, değiştirilemez. Düzenlemek için "Özel eğri"yi seç.')
    : tr('Noktaları sürükle. En düşük hız %20; 90 °C\'de fanlar otomatik %100 olur.');
  if (key === 'manual') { setTxt('fan-empty-t', tr('Sabit hız seçili')); setTxt('fan-empty-s', tr('Sağdaki kaydırıcılarla fan yüzdesini belirle.')); }
  else if (key === 'auto') { setTxt('fan-empty-t', tr('Fanları dizüstünün kendisi yönetiyor')); setTxt('fan-empty-s', tr('Kendi eğrini çizmek için sağdan "Özel eğri"yi seç.')); }
  else if (!key) { setTxt('fan-empty-t', tr('Fan modu bilinmiyor')); setTxt('fan-empty-s', tr('Bir mod seç.')); }

  const changed = state.viewKey !== key;
  state.viewKey = key;
  if (!showCurve) return;
  if (!state.dirty) {
    if (isPreset) state.curve = presetCurve(key.slice(7));
    else {
      if (serverCurve && fromServer) { saveCustomCurve(serverCurve); profSync('fan', serverCurve); } // yalnızca servisten gelen gerçek eğri
      state.curve = clone(serverCurve || state.customCurve || state.curve || defaultCurve());
    }
  }
  if (state.tab === 'fan') { if (changed) requestAnimationFrame(resizeCurve); drawCurve(); }
}

$('fanmode').addEventListener('click', async (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const k = b.dataset.fan;
  state.dirty = false;
  if (k === 'custom') {
    state.userFan = true; // düzenleme başlıyor; durum yoklaması paneli bozmasın
    const base = state.customCurve || state.curve || defaultCurve();
    showFanPanels('custom', { cpu: clone(base.cpu), gpu: clone(base.cpu), shared_temp: false });
  } else if (k === 'manual') {
    state.userFan = true;
    showFanPanels('manual');
  } else if (k === 'auto') {
    state.userFan = false;
    showFanPanels('auto');
    await act('set_fan', { setting: { type: 'auto' } }, tr('Fanlar otomatiğe alındı'), () => saveLastFan({ kind: 'auto' }));
  } else if (k.startsWith('preset:')) {
    state.userFan = false;
    showFanPanels(k);
    await act('set_fan', { setting: { type: 'preset', preset: k.slice(7) } }, trf`Fan profili: ${b.querySelector('b').textContent}`,
      () => saveLastFan({ kind: 'preset', name: k.slice(7) }));
  }
});

for (const [s, v] of [['mc', 'mc-v'], ['mg', 'mg-v']]) $(s).addEventListener('input', () => ($(v).textContent = $(s).value + '%'));
$('manual-apply').addEventListener('click', async () => {
  state.userFan = false; state.dirty = false;
  await act('set_fan', { setting: { type: 'manual', cpu: +$('mc').value, gpu: +$('mg').value } }, tr('Sabit fan hızı uygulandı'));
});

// Eğri editörü: görünüm kutusunun oranına uyar, böylece sürükleme koordinatları bozulmaz.
let W = 600, H = 320;
const PAD = { l: 42, r: 14, t: 16, b: 28 };
const TMIN = 30, TMAX = 100;
const xOf = (t) => PAD.l + ((t - TMIN) / (TMAX - TMIN)) * (W - PAD.l - PAD.r);
const yOf = (p) => PAD.t + (1 - p / 100) * (H - PAD.t - PAD.b);
const tOf = (x) => TMIN + ((x - PAD.l) / (W - PAD.l - PAD.r)) * (TMAX - TMIN);
const pOf = (y) => (1 - (y - PAD.t) / (H - PAD.t - PAD.b)) * 100;

function resizeCurve() {
  const r = $('curve-box').getBoundingClientRect();
  if (!r.width || !r.height) return;
  W = 600; H = Math.max(200, Math.min(900, Math.round((600 * r.height) / r.width)));
  $('curve').setAttribute('viewBox', `0 0 ${W} ${H}`);
}
new ResizeObserver(() => { if (state.tab === 'fan') { resizeCurve(); drawCurve(); } }).observe($('curve-box'));

const PROFILE_COLORS = { silent: '#5aa9ff', balanced: '#ffcf4a', turbo: '#ff7a59', custom: 'var(--accent)' };
const PROFILE_NAMES = { silent: tr('Sessiz'), balanced: tr('Dengeli'), turbo: 'Turbo', custom: tr('Özel') };
const pathOf = (pts) => pts.map((p, i) => (i ? 'L' : 'M') + xOf(p[0]).toFixed(1) + ' ' + yOf(Math.max(20, p[1])).toFixed(1)).join(' ');

function drawCurve() {
  const svg = $('curve');
  const key = state.viewKey;
  if (!state.curve || !key || $('curve-box').hidden) return;
  const isCustom = key === 'custom';
  const sel = isCustom ? 'custom' : key.startsWith('preset:') ? key.slice(7) : null;
  const cur = state.curve.cpu;
  let s = `<rect class="dz" x="${xOf(90)}" y="${PAD.t}" width="${xOf(TMAX) - xOf(90)}" height="${H - PAD.t - PAD.b}"/>`;
  for (let p = 0; p <= 100; p += 20) s += `<line class="grid" x1="${PAD.l}" x2="${W - PAD.r}" y1="${yOf(p)}" y2="${yOf(p)}"/><text class="axis" x="6" y="${yOf(p) + 4}">${pctTxt(p)}</text>`;
  for (let t = 30; t <= 100; t += 10) s += `<line class="grid" y1="${PAD.t}" y2="${H - PAD.b}" x1="${xOf(t)}" x2="${xOf(t)}"/><text class="axis" x="${xOf(t) - 9}" y="${H - 9}">${t}°</text>`;

  // Seçili olmayan profiller soluk ve kesikli.
  for (const name of ['silent', 'balanced', 'turbo']) {
    if (name === sel) continue;
    s += `<path d="${pathOf(presetCurve(name).cpu)}" fill="none" style="stroke:${PROFILE_COLORS[name]}" stroke-width="1.6" stroke-dasharray="5 4" opacity=".45"/>`;
  }
  if (!isCustom && state.customCurve) s += `<path d="${pathOf(state.customCurve.cpu)}" fill="none" style="stroke:var(--accent)" stroke-width="1.6" stroke-dasharray="5 4" opacity=".45"/>`;

  const col = PROFILE_COLORS[sel] || PROFILE_COLORS.custom;
  s += `<path d="${pathOf(cur)} L${xOf(cur[cur.length - 1][0])} ${yOf(0)} L${xOf(cur[0][0])} ${yOf(0)} Z" style="fill:${col}" opacity=".10"/>`;
  s += `<path d="${pathOf(cur)}" fill="none" style="stroke:${col}" stroke-width="3"/>`;
  cur.forEach((p, i) => {
    s += isCustom
      ? `<circle data-i="${i}" cx="${xOf(p[0])}" cy="${yOf(Math.max(20, p[1]))}" r="8"/>`
      : `<circle class="ro" cx="${xOf(p[0])}" cy="${yOf(Math.max(20, p[1]))}" r="4" style="fill:${col}"/>`;
  });

  // Şu anki sıcaklık
  const tel = state.st?.telemetry;
  const now = tel ? Math.max(tel.cpu_temp_c ?? 0, tel.gpu_temp_c ?? 0) : 0;
  if (now >= TMIN) {
    const x = xOf(Math.min(TMAX, now));
    s += `<line class="now" x1="${x}" x2="${x}" y1="${PAD.t}" y2="${H - PAD.b}"/><text class="nowt" x="${Math.min(x + 5, W - 60)}" y="${PAD.t + 11}">${trf`şu an ${Math.round(now)}°`}</text>`;
  }

  // Gösterge
  const items = ['silent', 'balanced', 'turbo', ...(state.customCurve || isCustom ? ['custom'] : [])];
  let ly = H - PAD.b - 12 - (items.length - 1) * 16;
  const lx = W - PAD.r - 112;
  s += `<rect x="${lx - 10}" y="${ly - 14}" width="114" height="${items.length * 16 + 8}" rx="8" style="fill:var(--bg)" opacity=".7"/>`;
  for (const name of items) {
    const on = name === sel;
    s += `<line x1="${lx}" x2="${lx + 18}" y1="${ly - 4}" y2="${ly - 4}" style="stroke:${PROFILE_COLORS[name]}" stroke-width="${on ? 3 : 1.6}" ${on ? '' : 'stroke-dasharray="4 3" opacity=".6"'}/>`;
    s += `<text class="axis" x="${lx + 25}" y="${ly}" style="${on ? 'fill:var(--text);font-weight:700' : ''}">${PROFILE_NAMES[name]}</text>`;
    ly += 16;
  }
  s += `<text class="tip" id="tip" x="${PAD.l + 6}" y="${PAD.t + 14}"></text>`;
  svg.innerHTML = s;
}

(function curveDrag() {
  const svg = $('curve');
  let idx = null;
  const toSvg = (ev) => {
    const pt = svg.createSVGPoint();
    pt.x = ev.clientX; pt.y = ev.clientY;
    const p = pt.matrixTransform(svg.getScreenCTM().inverse());
    return [p.x, p.y];
  };
  svg.addEventListener('pointerdown', (ev) => {
    const c = ev.target.closest('circle'); if (!c || c.classList.contains('ro')) return;
    idx = +c.dataset.i; state.dragging = true; svg.setPointerCapture(ev.pointerId);
  });
  svg.addEventListener('pointermove', (ev) => {
    if (idx === null) return;
    state.dirty = true; state.userFan = true;
    const pts = state.curve.cpu;
    const [x, y] = toSvg(ev);
    const lo = idx === 0 ? TMIN : pts[idx - 1][0] + 1;
    const hi = idx === pts.length - 1 ? 100 : pts[idx + 1][0] - 1;
    const t = Math.round(Math.min(hi, Math.max(lo, tOf(x))));
    // Yüzde komşu noktaların arasında kalır: sıcaklıkla birlikte azalamaz.
    const pLo = idx === 0 ? 20 : Math.max(20, pts[idx - 1][1]);
    const pHi = idx === pts.length - 1 ? 100 : pts[idx + 1][1];
    const p = Math.round(Math.min(pHi, Math.max(pLo, pOf(y))));
    pts[idx] = [t, p];
    state.curve.gpu[idx] = [t, p];
    drawCurve();
    const tip = $('tip'); if (tip) tip.textContent = `${t} °C → ${pctTxt(p)}`;
  });
  const end = () => { idx = null; state.dragging = false; };
  svg.addEventListener('pointerup', end);
  svg.addEventListener('pointercancel', end);
})();

$('curve-apply').addEventListener('click', async () => {
  const c = state.curve;
  const curve = { cpu: c.cpu, gpu: c.gpu, shared_temp: false }; // özel eğri: her fan kendi sensörüne göre
  state.userFan = false; state.dirty = false;
  const applied = await act('set_fan', { setting: { type: 'curve', curve } }, tr('Fan eğrisi uygulandı'),
    () => { saveLastFan({ kind: 'custom', curve: clone(curve) }); saveCustomCurve(curve); });
  if (!applied) { state.userFan = true; state.dirty = true; } // reddedildi: düzenlemeyi kaybetme
});

// ───────── İşlemci güç profili ─────────
const EPP_LABEL = {
  default: tr('Varsayılan'), performance: tr('Maksimum performans'), balance_performance: tr('Dengeli (performans ağırlıklı)'),
  balance_power: tr('Dengeli (tasarruf ağırlıklı)'), power: tr('Maksimum tasarruf'),
};
const eppName = (e) => EPP_LABEL[e] || e;

// Özel ayarda üretici sınırının üstüne bu değere kadar çıkılabilir (servis de aynı tavanı uygular).
const CPU_UI_MAX = 115;
state.customCpu = loadJSON('customCpu');
function saveCustomCpu(s) { state.customCpu = clone(s); save('customCpu', state.customCpu); }

// ───────── Kayıtlı özel profiller (Özel 1, Özel 2 …): işlemci ve fan eğrisi ─────────
// Sunucuya yalnızca seçilen ayar gider; profiller bu cihazda tutulur. Eski tek "özel" kayıt "Özel 1" olur.
const PROF_MAX = 8;
function loadProfiles(kind, legacy) {
  const p = loadJSON('profiles.' + kind);
  if (p && Array.isArray(p.items)) return p;
  return legacy ? { items: [{ id: 1, name: tr('Özel {0}', 1), data: legacy }], active: 1 } : { items: [], active: null };
}
const profs = { cpu: loadProfiles('cpu', state.customCpu), fan: loadProfiles('fan', state.customCurve), rgb: loadProfiles('rgb', null) };
const profEq = {
  cpu: (a, b) => a && b && a.pl1_w === b.pl1_w && a.pl2_w === b.pl2_w && (a.epp ?? null) === (b.epp ?? null) && (a.turbo ?? null) === (b.turbo ?? null),
  fan: (a, b) => a && b && JSON.stringify(a.cpu) === JSON.stringify(b.cpu) && JSON.stringify(a.gpu) === JSON.stringify(b.gpu),
  rgb: (a, b) => {
    if (!a || !b || a.type !== b.type) return false;
    const ks = a.type === 'keyboard' ? ['mode', 'color', 'brightness', 'speed'] : a.type === 'zones' ? ['left', 'center', 'right', 'brightness', 'mode', 'speed'] : [];
    const g = (o, k) => (o[k] ?? (k === 'speed' ? 1 : k === 'mode' ? 'static' : null));
    return ks.every((k) => JSON.stringify(g(a, k)) === JSON.stringify(g(b, k)));
  },
};
const profBars = {};
const profActive = (kind) => profs[kind].items.find((i) => i.id === profs[kind].active) || null;
function profSave(kind) { save('profiles.' + kind, profs[kind]); }

// Servisteki gerçek ayar bir profille aynıysa onu etkin göster.
let profHold = 0;
function profSync(kind, data) {
  if (Date.now() < profHold) return; // profil az önce seçildi/kaydedildi: eski durum geri yazmasın
  const P = profs[kind];
  const hit = P.items.find((i) => profEq[kind](i.data, data));
  const id = hit ? hit.id : null;
  if (P.active !== id) { P.active = id; profSave(kind); }
  profBars[kind]?.render();
}
function makeProfileBar(kind, box, o) {
  const P = profs[kind];
  let confirmDel = false, delTimer = 0, last = '', saving = false;
  const nextName = () => { for (let n = 1; ; n++) if (!P.items.some((i) => i.name === tr('Özel {0}', n))) return tr('Özel {0}', n); };
  const retitle = () => { const el = $(o.titleEl); if (el) el.textContent = profActive(kind)?.name || o.title; };

  function render(force) {
    if (box.querySelector('input')) return; // yeniden adlandırırken bozma
    const sig = JSON.stringify([P, confirmDel, saving]);
    retitle();
    if (!force && sig === last) return;
    last = sig;
    const act_ = profActive(kind);
    let h = saving ? `<span class="plabel">${tr('Hangisinin üzerine yazılsın?')}</span>` : '';
    h += P.items.map((i) => `<button class="pchip${i.id === P.active && !saving ? ' active' : ''}${saving ? ' pick' : ''}" type="button" data-id="${i.id}" aria-pressed="${i.id === P.active}">${esc(i.name)}</button>`).join('');
    if (P.items.length < PROF_MAX) h += `<button class="pchip add" type="button" data-a="add" title="${tr('Şu anki ayarı yeni profil olarak kaydet')}">${tr('+ Yeni profil')}</button>`;
    if (saving) h += `<button class="pico" type="button" data-a="cancel">${tr('İptal')}</button>`;
    else {
      if (P.items.length) h += `<button class="pico strong" type="button" data-a="save" title="${tr('Şu anki ayarı seçeceğin profilin üzerine yaz')}">${tr('Profile kaydet')}</button>`;
      if (act_) h += `<button class="pico" type="button" data-a="ren">${tr('Adını değiştir')}</button><button class="pico${confirmDel ? ' danger' : ''}" type="button" data-a="del">${confirmDel ? tr('Silinsin mi?') : tr('Sil')}</button>`;
    }
    box.innerHTML = h;
  }

  function rename() {
    const it = profActive(kind); if (!it) return;
    const chip = box.querySelector('.pchip.active'); if (!chip) return;
    const inp = document.createElement('input');
    inp.className = 'pname'; inp.maxLength = 14; inp.value = it.name; inp.setAttribute('aria-label', tr('Profil adı'));
    chip.replaceWith(inp); inp.focus(); inp.select();
    let done = false;
    const end = (ok) => {
      if (done) return; done = true;
      const v = inp.value.trim();
      if (ok && v && !P.items.some((x) => x !== it && x.name === v)) { it.name = v; profSave(kind); }
      else if (ok && v && v !== it.name) toast(tr('Bu ad zaten var'), true);
      inp.remove(); render(true);
    };
    inp.addEventListener('keydown', (e) => { if (e.key === 'Enter') end(true); else if (e.key === 'Escape') end(false); });
    inp.addEventListener('blur', () => end(true));
  }

  box.addEventListener('click', async (e) => {
    const b = e.target.closest('button'); if (!b) return;
    const a = b.dataset.a;
    if (a !== 'del') { confirmDel = false; clearTimeout(delTimer); }
    const hold = () => { profHold = Date.now() + 2500; };
    if (a === 'add') {
      const data = o.current(); if (!data) return;
      const it = { id: Date.now(), name: nextName(), data: clone(data) };
      P.items.push(it); P.active = it.id; saving = false; profSave(kind); hold(); render(true);
      await o.load(clone(data), trf`${it.name} kaydedildi ve uygulandı`);
    } else if (a === 'save') { saving = true; render(true); }
    else if (a === 'cancel') { saving = false; render(true); }
    else if (a === 'ren') rename();
    else if (a === 'del') {
      if (!confirmDel) { confirmDel = true; delTimer = setTimeout(() => { confirmDel = false; render(true); }, 3000); render(true); return; }
      clearTimeout(delTimer); confirmDel = false;
      const it = profActive(kind); if (!it) return;
      P.items = P.items.filter((x) => x !== it); P.active = null; profSave(kind); render(true);
      toast(trf`${it.name} silindi`);
    } else if (b.dataset.id) {
      const it = P.items.find((x) => String(x.id) === b.dataset.id); if (!it) return;
      if (saving) { // seçilen profilin üzerine yaz
        const data = o.current(); if (!data) return;
        it.data = clone(data); P.active = it.id; saving = false; profSave(kind); hold(); render(true);
        await o.load(clone(data), trf`${it.name} güncellendi ve uygulandı`);
      } else {
        P.active = it.id; profSave(kind); hold(); render(true);
        await o.load(clone(it.data), trf`Profil: ${it.name}`);
      }
    }
  });
  profBars[kind] = { render };
  render(true);
  return profBars[kind];
}

// Seçili özel ayarı denetimlere yazar.
function fillCustomCpu(s) {
  $('pl1').value = s.pl1_w; $('pl2').value = s.pl2_w;
  $('pl1-v').textContent = s.pl1_w + ' W'; $('pl2-v').textContent = s.pl2_w + ' W';
  if (s.epp && [...$('cpu-epp').options].some((o) => o.value === s.epp)) $('cpu-epp').value = s.epp;
  $('cpu-turbo').value = s.turbo == null ? 'keep' : s.turbo ? 'on' : 'off';
  updateCpuWarn();
}

// Üretici sınırının üstündeki değerlerde uyarı göster.
function updateCpuWarn() {
  const d = state.st?.cpu?.default_limits || state.st?.cpu?.limits;
  const over = d && (+$('pl1').value > d.pl1_w || +$('pl2').value > d.pl2_w);
  $('cpu-warn').hidden = !over;
  if (over) $('cpu-warn').textContent = trf`Üretici sınırının (${d.pl1_w} / ${d.pl2_w} W) üstündesin. İşlemci çok ısınabilir; fan profilini Turbo yapman önerilir.`;
}

function cpuKey(st) {
  const s = st.cpu_setting;
  if (!s) return 'default';
  return s.type === 'preset' ? 'preset:' + s.preset : s.type;
}

function showCpu(st) {
  const c = st.cpu;
  $('cpu-block').hidden = !c;
  $('cpu-nosupport').hidden = !!c; // eski servis CPU desteği vermez
  if (!c) return;
  if (!state.cpuEditing) {
    const key = cpuKey(st);
    setActive($('cpumode'), (b) => b.dataset.cpu === key);
    $('cpu-custom').hidden = key !== 'custom';
  }
  const l = c.limits, d = c.default_limits || l;
  if (d) {
    setTxt('cp-turbo', trf`${d.pl1_w} W / ${d.pl2_w} W, tam performans`);
    // Donanım tavanı (Windows: BIOS'un MMIO kopyası) bildirildiyse PL1 çubuğu onun üstüne çıkmaz.
    const pl1Max = c.pl1_ceiling_w || Math.max(d.pl1_w, CPU_UI_MAX);
    $('pl1').max = pl1Max; $('pl2').max = Math.max(d.pl2_w, CPU_UI_MAX);
    if (!state.cpuEditing && l) {
      $('pl1').value = l.pl1_w; $('pl2').value = l.pl2_w;
      $('pl1-v').textContent = l.pl1_w + ' W'; $('pl2-v').textContent = l.pl2_w + ' W';
    }
  }
  const epp = $('cpu-epp');
  if (!state.cpuEditing && epp.options.length !== c.epp_available.length) {
    epp.innerHTML = c.epp_available.map((e) => `<option value="${e}">${eppName(e)}</option>`).join('');
  }
  if (!state.cpuEditing && c.epp) epp.value = c.epp;
  const cs = st.cpu_setting;
  if (cs && cs.type === 'custom') {
    saveCustomCpu(cs); // servisteki gerçek özel ayarı hatırla
    if (!state.cpuEditing) fillCustomCpu(cs);
    profSync('cpu', cs);
  } else if (profs.cpu.active != null) profSync('cpu', null);
  updateCpuWarn();
  $('cpu-hint').hidden = !$('cpu-custom').hidden;
  $('page-cpu').classList.toggle('editing', !$('cpu-custom').hidden);
  $('cpu-hint').textContent = (c.ppd_profile ? trf`Sistemin güç profili yöneticisi de etkin (şu an: ${c.ppd_profile}); performans/tasarruf tercihini o da değiştirebilir.` + ' ' : '') +
    (c.pl1_ceiling_w
      ? trf`PL1 en çok ${c.pl1_ceiling_w} W (BIOS sınırı, üstü işlemcide etkisiz), PL2 en çok 140 W. Servis kapanınca ilk durum geri yüklenir.`
      : tr('Üretici varsayılanının üstüne çıkabilirsin (PL1 en çok 115 W, PL2 en çok 140 W). Servis kapanınca ilk durum geri yüklenir.'));
}

$('cpumode').addEventListener('click', async (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const k = b.dataset.cpu;
  if (k === 'custom') {
    const saved = state.customCpu;
    if (saved) { // kayıtlı özel ayarı geri getir ve uygula
      fillCustomCpu(saved);
      $('cpu-custom').hidden = false;
      $('cpu-hint').hidden = true;
      $('page-cpu').classList.add('editing');
      await act('set_cpu', { setting: saved }, tr('Özel işlemci ayarı yüklendi'), () => { state.cpuEditing = false; });
      return;
    }
    state.cpuEditing = true; // henüz kayıtlı özel ayar yok: düzenleme başlar
    setActive($('cpumode'), (x) => x === b);
    $('cpu-custom').hidden = false;
    $('cpu-hint').hidden = true;
    $('page-cpu').classList.add('editing');
    updateCpuWarn();
    return;
  }
  state.cpuEditing = false;
  const setting = k === 'default' ? { type: 'default' } : { type: 'preset', preset: k.slice(7) };
  await act('set_cpu', { setting }, trf`İşlemci profili: ${b.querySelector('b').textContent}`);
});
for (const s of ['pl1', 'pl2']) {
  $(s).addEventListener('input', () => {
    state.cpuEditing = true;
    if (+$('pl2').value < +$('pl1').value) $('pl2').value = $('pl1').value; // PL2, PL1'den küçük olamaz
    $('pl1-v').textContent = $('pl1').value + ' W';
    $('pl2-v').textContent = $('pl2').value + ' W';
    updateCpuWarn();
  });
}
$('cpu-epp').addEventListener('change', () => { state.cpuEditing = true; });
$('cpu-turbo').addEventListener('change', () => { state.cpuEditing = true; });
$('cpu-apply').addEventListener('click', async () => {
  const t = $('cpu-turbo').value;
  const setting = { type: 'custom', pl1_w: +$('pl1').value, pl2_w: +$('pl2').value, epp: $('cpu-epp').value || null, turbo: t === 'keep' ? null : t === 'on' };
  // Kayıt ve düzenleme bitişi, ekran yenilenmeden önce yapılır (yoksa eski değerler geri yazılır).
  await act('set_cpu', { setting }, tr('İşlemci ayarı uygulandı'),
    () => { saveCustomCpu(setting); state.cpuEditing = false; });
});

makeProfileBar('cpu', $('pbar-cpu'), {
  title: tr('Özel'), titleEl: 'cpu-custom-t',
  current: () => ({ type: 'custom', pl1_w: +$('pl1').value, pl2_w: +$('pl2').value, epp: $('cpu-epp').value || null, turbo: $('cpu-turbo').value === 'keep' ? null : $('cpu-turbo').value === 'on' }),
  load: async (setting, msg) => {
    fillCustomCpu(setting);
    $('cpu-custom').hidden = false; $('cpu-hint').hidden = true; $('page-cpu').classList.add('editing');
    await act('set_cpu', { setting }, msg, () => { saveCustomCpu(setting); state.cpuEditing = false; });
  },
});

makeProfileBar('fan', $('pbar-fan'), {
  title: tr('Özel eğri'), titleEl: 'fan-custom-t',
  current: () => (state.curve ? { cpu: clone(state.curve.cpu), gpu: clone(state.curve.gpu), shared_temp: false } : null),
  load: async (curve, msg) => {
    state.dirty = false; state.userFan = false;
    showFanPanels('custom', clone(curve));
    await act('set_fan', { setting: { type: 'curve', curve } }, msg,
      () => { saveLastFan({ kind: 'custom', curve: clone(curve) }); saveCustomCurve(curve); });
  },
});

makeProfileBar('rgb', $('pbar-rgb'), {
  title: 'RGB',
  current: () => curLed(),
  load: async (setting, msg) => {
    fillLed(setting);
    await act('set_led', { setting }, msg);
  },
});

// ───────── RGB klavye ─────────
// Tek renk: "Tüm bölgeler" açık. Kapalıyken sol / orta / sağ bölge ayrı renkte; efekt ve parlaklık ortak.
state.zc = ['#ff0000', '#00ff00', '#0000ff']; state.zsel = 0; state.kbColor = '#ffffff'; state.zTouched = false; state.ledSpeed = 1; state.lastOn = 'keyboard';
const ZNAMES = [tr('Sol (WASD)'), tr('Orta'), tr('Sağ (numpad)')];
function curLed() {
  if (state.ledType === 'off') return { type: 'off' };
  const mode = $('led-mode').value;
  if (state.ledType === 'zones') return { type: 'zones', left: hex(state.zc[0]), center: hex(state.zc[1]), right: hex(state.zc[2]), brightness: state.ledBright, mode, speed: state.ledSpeed };
  return { type: 'keyboard', mode, color: hex(state.kbColor), brightness: state.ledBright, speed: state.ledSpeed };
}

(function buildKb() {
  const n = (k, v) => Array(k).fill(v);
  const rows = [n(15, 1), [...n(13, 1), 2], [1.5, ...n(12, 1), 1.5], [1.75, ...n(11, 1), 2.25], [2.25, ...n(10, 1), 2.75], [1.25, 1.25, 1.25, 6.25, 1.25, 1.25, 1.25, 1.25]];
  const svg = $('kb');
  const groups = [0, 1, 2].map((z) => { const g = svgEl('g', { 'data-z': z }); svg.appendChild(g); return g; });
  const U = 34;
  rows.forEach((row, r) => {
    let x = 5;
    for (const w of row) {
      const cx = (x + (w * U) / 2) / 520;
      groups[cx < 1 / 3 ? 0 : cx < 2 / 3 ? 1 : 2].appendChild(svgEl('rect', { class: 'key', x, y: 6 + r * 32, width: w * U - 3, height: 28, rx: 5 }));
      x += w * U;
    }
  });
  // bölge seçme alanları: üçe bölünmüş, tıklanabilir
  for (const z of [0, 1, 2]) {
    const hit = svgEl('rect', { class: 'zhit', 'data-z': z, x: z * 520 / 3 + 1, y: 0, width: 520 / 3 - 2, height: 200, rx: 10 });
    hit.addEventListener('click', () => pickZone(z));
    svg.appendChild(hit);
  }
})();

function pickZone(z) {
  if (state.ledType !== 'zones') setLedType('zones');
  state.zsel = z;
  syncColorInput(); renderKb();
}

function syncColorInput() {
  const zones = state.ledType === 'zones';
  $('led-color').value = zones ? state.zc[state.zsel] : state.kbColor;
  $('led-color-label').textContent = zones ? trf`Renk: ${ZNAMES[state.zsel]}` : tr('Renk');
}

const SOFT_FX = ['cycle', 'rainbow']; // servis bunları yazılımla canlandırır; renk seçimi etkisiz
// Windows'ta efektleri EC'nin kendisi çizer (tek yazma), hızları sabittir. "Döngü"nün karşılığı "Renkli döngü".
const ecFx = true;
if (ecFx) $('led-mode').querySelector('option[value="cycle"]').remove();
const fxName = (m) => (SOFT_FX.includes(m) && ![...$('led-mode').options].some((o) => o.value === m) ? 'colorfulcycle' : m);
function renderKb() {
  const soft = SOFT_FX.includes($('led-mode').value);
  const noColor = soft || $('led-mode').value === 'colorfulcycle';
  $('speed-field').hidden = !soft || ecFx;
  $('led-color').disabled = noColor; $('swatches').classList.toggle('off', noColor);
  setActive($('led-speed'), (b) => +b.dataset.s === state.ledSpeed);
  const svg = $('kb'), t = state.ledType, zones = t === 'zones';
  const c = zones ? state.zc : Array(3).fill(state.kbColor);
  svg.classList.toggle('dim', t === 'off');
  svg.classList.toggle('half', t !== 'off' && state.ledBright === 1);
  svg.classList.toggle('zoned', zones);
  for (const f of ['breathing', 'heartbeat', 'cycle', 'colorfulcycle', 'rainbow']) svg.classList.remove('fx-' + f);
  if (t !== 'off' && $('led-mode').value !== 'static') svg.classList.add('fx-' + $('led-mode').value);
  svg.querySelectorAll('g[data-z]').forEach((g) => g.style.setProperty('--kc', c[g.dataset.z]));
  svg.querySelectorAll('.zhit').forEach((h) => h.classList.toggle('sel', zones && +h.dataset.z === state.zsel));
  document.querySelectorAll('#zonesel button').forEach((b) => {
    b.classList.toggle('active', +b.dataset.z === state.zsel);
    b.querySelector('.zdot').style.background = state.zc[+b.dataset.z];
  });
  $('kb-hint').textContent = zones ? tr('Bölge seçmek için klavyenin o kısmına ya da yukarıdaki düğmelere tıkla.') : tr('Önizleme. Ayrı renk için bir bölgeye tıkla ya da "Tüm bölgeler"i kapat.');
}

function setLedType(t) {
  if (t !== 'off') state.lastOn = t;
  if (t === 'zones' && state.ledType !== 'zones' && !state.zTouched) state.zc = Array(3).fill(state.kbColor);
  state.ledType = t;
  $('all-zones').setAttribute('aria-checked', String(t !== 'zones'));
  $('zonesel').hidden = t !== 'zones';
  syncColorInput();
  renderKb();
}

// Servisin kayıtlı ışık ayarını ilk bağlantıda denetimlere yansıt.
function initLed(led) {
  if (state.ledInit || !led) return;
  state.ledInit = true;
  fillLed(led);
}
// Verilen ışık ayarını denetimlere yazar (uygulamaz).
function fillLed(led) {
  state.ledSpeed = [0, 1, 2].includes(led.speed) ? led.speed : 1;
  const fx = fxName(led.mode);
  if (fx && [...$('led-mode').options].some((o) => o.value === fx)) $('led-mode').value = fx;
  else if (led.type === 'zones') $('led-mode').value = 'static';
  if (led.type === 'keyboard') {
    if (Array.isArray(led.color)) state.kbColor = rgbHex(led.color);
    state.ledBright = led.brightness === 1 ? 1 : 2;
    setActive($('led-bright'), (b) => +b.dataset.b === state.ledBright);
    setLedType('keyboard');
  } else if (led.type === 'zones') {
    state.zc = [led.left, led.center, led.right].map((c, i) => (Array.isArray(c) ? rgbHex(c) : state.zc[i]));
    state.zTouched = true;
    state.ledBright = led.brightness === 1 ? 1 : 2;
    setActive($('led-bright'), (b) => +b.dataset.b === state.ledBright);
    setLedType('zones');
  } else if (led.type === 'off') setLedType('off');
}

// Kapalıyken bir ayara dokunulursa ışık son açık düzeniyle geri gelir.
function wake() { if (state.ledType === 'off') setLedType(state.lastOn); }

$('all-zones').addEventListener('click', () => setLedType(state.ledType === 'zones' ? 'keyboard' : 'zones'));
$('zonesel').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) pickZone(+b.dataset.z); });
$('led-off').addEventListener('click', () => { setLedType('off'); act('set_led', { setting: { type: 'off' } }, tr('Işıklar kapatıldı')); });
$('led-bright').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  wake();
  state.ledBright = +b.dataset.b;
  setActive($('led-bright'), (x) => x === b);
  renderKb();
});
setActive($('led-bright'), (x) => +x.dataset.b === 2);
$('led-speed').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) { wake(); state.ledSpeed = +b.dataset.s; renderKb(); } });
function setColor(v) {
  wake();
  if (state.ledType === 'zones') { state.zc[state.zsel] = v; state.zTouched = true; } else state.kbColor = v;
  syncColorInput(); renderKb();
}
$('led-color').addEventListener('input', () => setColor($('led-color').value));
$('led-mode').addEventListener('input', () => { wake(); renderKb(); });
$('swatches').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) setColor(b.dataset.c); });
$('led-apply').addEventListener('click', () => {
  wake();
  act('set_led', { setting: curLed() }, state.ledType === 'zones' ? tr('Bölge ışıkları uygulandı') : tr('Klavye ışığı uygulandı'));
});

// ───────── Geçmiş: servisin bellekte tuttuğu son ölçümler ─────────
const H_RANGES = { 5: 300, 30: 1800, 120: 7200 };
state.hmin = H_RANGES[localStorage.getItem('hmin')] ? +localStorage.getItem('hmin') : 30;
let histData = [], histBusy = false, histErr = null;
async function pollHistory() {
  if (histBusy || state.tab !== 'history' || state.trayHidden || document.hidden) return;
  histBusy = true;
  try { histData = await invoke('history'); histErr = null; }
  catch (e) { histErr = String(e); }
  finally { histBusy = false; }
  renderHistory();
}
setInterval(pollHistory, 5000);
setActive($('hrange'), (b) => +b.dataset.m === state.hmin);
$('hrange').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  state.hmin = +b.dataset.m; save('hmin', String(state.hmin));
  setActive($('hrange'), (x) => x === b);
  renderHistory();
});
for (const id of ['hs-w', 'hs-t']) {
  const svg = $(id);
  svg.setAttribute('viewBox', '0 0 100 40'); svg.setAttribute('preserveAspectRatio', 'none');
  for (const y of [10, 20, 30]) svg.appendChild(svgEl('line', { class: 'g', x1: 0, x2: 100, y1: y, y2: y }));
  svg.append(svgEl('path', { class: 'area', id: id + '-a' }), svgEl('path', { class: 'line', id: id + '-1' }), svgEl('path', { class: 'line b', id: id + '-2' }));
}
function histPath(pts, t0, span, vmin, vmax) {
  let d = '', prev = null;
  for (const [t, v] of pts) {
    const x = (((t - t0) / span) * 100).toFixed(2), y = (38 - Math.max(0, Math.min(1, (v - vmin) / (vmax - vmin || 1))) * 36).toFixed(2);
    d += (prev === null || t - prev > 25 ? 'M' : 'L') + x + ' ' + y; // 25 sn'den uzun boşlukta çizgiyi kes
    prev = t;
  }
  return d;
}
function histY(id, vmin, vmax, unit) {
  const f = (v) => Math.round(v) + unit;
  $(id).innerHTML = `<span>${f(vmax)}</span><span>${f((vmin + vmax) / 2)}</span><span>${f(vmin)}</span>`;
}
const fmtSpan = (s) => (s >= 3600 ? trf`${s / 3600} saat` : trf`${Math.round(s / 60)} dk`);
function renderHistory() {
  if (state.tab !== 'history') return;
  const span = H_RANGES[state.hmin];
  const now = histData.length ? histData[histData.length - 1].t : Math.floor(Date.now() / 1000);
  const t0 = now - span;
  const S = histData.filter((s) => s.t >= t0);
  document.querySelectorAll('#page-history .hxa').forEach((e) => (e.textContent = '−' + fmtSpan(span)));
  $('hnote').textContent = histErr ? tr('Geçmiş için servisin güncel sürümü gerekir: {0}', isWindows ? 'scripts\\servis-kur.ps1' : 'sudo ./scripts/install-service.sh')
    : !S.length ? tr('Henüz veri yok. Servis her birkaç saniyede bir ölçüm alır.') : trf`${S.length} ölçüm`;
  const col = (k) => S.filter((s) => s[k] != null).map((s) => [s.t, s[k]]);
  const w = col('cpu_w'), tc = col('cpu_c'), tg = col('gpu_c');
  const wmax = Math.max(0, ...w.map((p) => p[1]));
  const vmaxW = Math.max(30, Math.ceil(wmax / 10) * 10);
  $('hs-w-1').setAttribute('d', histPath(w, t0, span, 0, vmaxW));
  $('hs-w-a').setAttribute('d', w.length > 1 ? histPath(w, t0, span, 0, vmaxW) + `L${(((w[w.length - 1][0] - t0) / span) * 100).toFixed(2)} 40L${(((w[0][0] - t0) / span) * 100).toFixed(2)} 40Z` : '');
  $('hs-w-2').setAttribute('d', '');
  histY('hy-w', 0, vmaxW, ' W');
  $('hs-t-1').setAttribute('d', histPath(tc, t0, span, 30, 100));
  $('hs-t-2').setAttribute('d', histPath(tg, t0, span, 30, 100));
  $('hs-t-a').setAttribute('d', '');
  histY('hy-t', 30, 100, '°');
  const avg = w.length ? w.reduce((a, p) => a + p[1], 0) / w.length : null;
  $('hv-w').textContent = w.length ? trf`şu an ${w[w.length - 1][1].toFixed(1)} W · ort ${avg.toFixed(1)} · en çok ${wmax.toFixed(0)} W` : tr('henüz ölçüm yok');
  const tmax = (a) => (a.length ? Math.max(...a.map((p) => p[1])) : null);
  $('hv-t').textContent = tc.length ? trf`işlemci ${tc[tc.length - 1][1]}° (en çok ${tmax(tc)}°) · ekran kartı ${tg.length ? tg[tg.length - 1][1] + '°' : '--'}` : '--';
}

// ───────── Profilleri yedekle / geri yükle (metin olarak) ─────────
const isNum = (v, a, b) => typeof v === 'number' && Number.isFinite(v) && v >= a && v <= b;
const okRgb3 = (c) => Array.isArray(c) && c.length === 3 && c.every((v) => Number.isInteger(v) && v >= 0 && v <= 255);
const okCurve = (a) => Array.isArray(a) && a.length >= 2 && a.length <= 16 && a.every((p) => Array.isArray(p) && p.length === 2 && isNum(p[0], 0, 120) && isNum(p[1], 20, 100));
const LED_MODES = ['static', 'breathing', 'heartbeat', 'cycle', 'colorfulcycle', 'rainbow'];
const BK_OK = {
  cpu: (d) => d && d.type === 'custom' && isNum(d.pl1_w, 15, CPU_UI_MAX) && isNum(d.pl2_w, 15, 140) && d.pl2_w >= d.pl1_w
    && (d.epp == null || (typeof d.epp === 'string' && d.epp.length <= 40)) && (d.turbo == null || typeof d.turbo === 'boolean'),
  fan: (d) => d && okCurve(d.cpu) && okCurve(d.gpu),
  rgb: (d) => d && ((d.type === 'off')
    || (d.type === 'keyboard' && LED_MODES.includes(d.mode) && okRgb3(d.color) && (d.brightness === 1 || d.brightness === 2))
    || (d.type === 'zones' && (d.mode == null || LED_MODES.includes(d.mode)) && okRgb3(d.left) && okRgb3(d.center) && okRgb3(d.right) && (d.brightness === 1 || d.brightness === 2))),
};
function pickData(kind, d) {
  if (kind === 'cpu') return { type: 'custom', pl1_w: d.pl1_w, pl2_w: d.pl2_w, epp: d.epp ?? null, turbo: d.turbo ?? null };
  if (kind === 'fan') return { cpu: d.cpu.map((p) => [p[0], p[1]]), gpu: d.gpu.map((p) => [p[0], p[1]]), shared_temp: false };
  if (d.type === 'off') return { type: 'off' };
  if (d.type === 'keyboard') return { type: 'keyboard', mode: d.mode, color: d.color.slice(), brightness: d.brightness, speed: [0, 1, 2].includes(d.speed) ? d.speed : 1 };
  return { type: 'zones', left: d.left.slice(), center: d.center.slice(), right: d.right.slice(), brightness: d.brightness, mode: d.mode || 'static', speed: [0, 1, 2].includes(d.speed) ? d.speed : 1 };
}
$('bk-export').addEventListener('click', async () => {
  const out = { app: 'xeliburcenter', v: 1 };
  let n = 0;
  for (const k of ['cpu', 'fan', 'rgb']) { out[k] = profs[k].items.map((i) => ({ name: i.name, data: i.data })); n += out[k].length; }
  if (!n) { toast(tr('Henüz kayıtlı profil yok'), true); return; }
  const text = JSON.stringify(out);
  $('bk-text').value = text;
  try { await navigator.clipboard.writeText(text); toast(trf`${n} profil kopyalandı`); }
  catch (_) { $('bk-text').select(); toast(trf`${n} profil hazır: metni kopyala (Ctrl+C)`); }
});
$('bk-import').addEventListener('click', () => {
  let obj;
  try { obj = JSON.parse($('bk-text').value); } catch (_) { toast(tr('Metin geçerli bir yedek değil'), true); return; }
  if (!obj || obj.app !== 'xeliburcenter' || obj.v !== 1) { toast(tr('Bu bir Xeliburcenter yedeği değil'), true); return; }
  let added = 0, skipped = 0;
  for (const k of ['cpu', 'fan', 'rgb']) {
    const P = profs[k];
    for (const it of Array.isArray(obj[k]) ? obj[k] : []) {
      const name = typeof it?.name === 'string' ? it.name.trim().slice(0, 14) : '';
      if (!name || !BK_OK[k](it.data) || P.items.length >= PROF_MAX) { skipped++; continue; }
      const data = pickData(k, it.data);
      if (P.items.some((x) => profEq[k](x.data, data))) { skipped++; continue; } // aynısı zaten var
      let nm = name, n = 2;
      while (P.items.some((x) => x.name === nm)) nm = `${name.slice(0, 11)} (${n++})`;
      P.items.push({ id: Date.now() + added, name: nm, data });
      added++;
    }
    profSave(k); profBars[k]?.render(true);
  }
  toast(added ? (skipped ? trf`${added} profil eklendi, ${skipped} atlandı` : trf`${added} profil eklendi`) : tr('Eklenecek yeni profil yok'), !added);
});

// ───────── Pencere: başlık çubuğu, kompakt mod, sistem tepsisi ─────────
state.compact = false; state.trayHidden = false;
function setMode(compact) {
  state.compact = !!compact;
  document.body.dataset.mode = compact ? 'compact' : 'wide';
  $('compact').hidden = !compact;
  const t = compact ? tr('Geniş ekrana geç') : tr('Kompakt moda geç');
  $('tb-mode').title = t; $('tb-mode').setAttribute('aria-label', t);
  if (compact) { renderCompact(true); pollLive(); }
  else {
    renderAll();
    if (state.tab === 'fan') requestAnimationFrame(() => { resizeCurve(); drawCurve(); });
  }
}
// Pencere düğmeleri: Windows'ta Windows 11 görünümü, Linux'ta masaüstünün (KDE / GNOME) görünümü ve düğme sırası.
const WC_ICONS = {
  xsenkie: {
    min: '<path d="M3.8 9.7H12.2A.8.8 0 0 1 12.2 11.3H3.8A.8.8 0 0 1 3.8 9.7Z"/>',
    max: '<path fill-rule="evenodd" d="M5.6 3H10.4A2.6 2.6 0 0 1 13 5.6V10.4A2.6 2.6 0 0 1 10.4 13H5.6A2.6 2.6 0 0 1 3 10.4V5.6A2.6 2.6 0 0 1 5.6 3ZM5.6 4.6A1 1 0 0 0 4.6 5.6V10.4A1 1 0 0 0 5.6 11.4H10.4A1 1 0 0 0 11.4 10.4V5.6A1 1 0 0 0 10.4 4.6Z"/>',
    restore: '<path fill-rule="evenodd" d="M5 5.4H8.6A2 2 0 0 1 10.6 7.4V11A2 2 0 0 1 8.6 13H5A2 2 0 0 1 3 11V7.4A2 2 0 0 1 5 5.4ZM5.2 7A.6.6 0 0 0 4.6 7.6V10.8A.6.6 0 0 0 5.2 11.4H8.4A.6.6 0 0 0 9 10.8V7.6A.6.6 0 0 0 8.4 7ZM6.6 3H11A2 2 0 0 1 13 5V9.4A.8.8 0 0 1 11.4 9.4V5A.4.4 0 0 0 11 4.6H6.6A.8.8 0 0 1 6.6 3Z"/>',
    close: '<path d="M3.63 4.77A.8.8 0 0 1 4.77 3.63L8 6.87L11.23 3.63A.8.8 0 0 1 12.37 4.77L9.13 8L12.37 11.23A.8.8 0 0 1 11.23 12.37L8 9.13L4.77 12.37A.8.8 0 0 1 3.63 11.23L6.87 8Z"/>',
  },
  windows: { restore: '<path d="M9 7.5h7.5V15M7.5 9H15v7.5H7.5z"/>', min: '<path d="M6 12h12"/>', max: '<rect x="6.5" y="6.5" width="11" height="11"/>', close: '<path d="M6 6l12 12M18 6L6 18"/>' },
  kde: { restore: '<path d="M8 6.5h8.5V15M6.5 8H15v8.5H6.5z"/>', min: '<path d="M7 10l5 5 5-5"/>', max: '<path d="M7 14l5-5 5 5"/>', close: '<path d="M7.5 7.5l9 9M16.5 7.5l-9 9"/>' },
  gnome: { restore: '<path d="M9.5 7.5h7v7M7.5 9.5h7v7h-7z"/>', min: '<path d="M7.5 15.5h9"/>', max: '<rect x="7.5" y="7.5" width="9" height="9" rx="1"/>', close: '<path d="M8 8l8 8M16 8l-8 8"/>' },
};
function applyWinStyle(st) {
  // Klassy/Breeze türevi dekorasyonda "fluent"/"redmond" simge stili Windows görünümüdür.
  const winLike = st.os === 'windows' || ['fluent', 'redmond'].includes(st.icons);
  isWindows = st.os === 'windows';
  document.body.dataset.os = st.os || '';
  const kind = st.icons === 'xsenkie' ? 'xsenkie' : winLike ? 'windows' : st.wm === 'gnome' ? 'gnome' : 'kde';
  document.body.dataset.wc = kind; wcKind = kind;
  for (const k of ['min', 'max', 'close']) { const v = $('tb-' + k).querySelector('svg'); v.setAttribute('viewBox', kind === 'xsenkie' ? '0 0 16 16' : '0 0 24 24'); v.innerHTML = WC_ICONS[kind][k]; }
  const btn = { minimize: $('tb-min'), maximize: $('tb-max'), close: $('tb-close') };
  const L = $('wc-left'), R = $('wc-right');
  const placed = new Set();
  for (const n of st.left || []) if (btn[n]) { L.appendChild(btn[n]); placed.add(n); }
  for (const n of st.right || []) if (btn[n]) { R.appendChild(btn[n]); placed.add(n); }
  // Masaüstü bir düğmeyi göstermiyorsa (ör. GNOME'da yalnızca kapat) o da gizli kalır; kapat her zaman olmalı.
  if (!placed.has('close')) R.appendChild(btn.close);
  for (const n of Object.keys(btn)) btn[n].hidden = !placed.has(n) && n !== 'close';
  // Pencere düğmeleri solda ise "kompakt/geniş" düğmesi sağ uca geçer.
  const leftCtl = L.children.length > 0;
  L.style.order = 0; $('tb-mode').style.order = leftCtl ? 4 : 1; $('wc-right').style.order = 5;
  document.querySelector('.tb-title').style.order = 2; document.querySelector('.tb-spacer').style.order = 3;
  syncMax();
}
let wcKind = 'kde';
async function syncMax() {
  let m = false;
  try { m = !!(await invoke('win_is_maximized')); } catch (e) {}
  const ic = WC_ICONS[wcKind];
  $('tb-max').querySelector('svg').innerHTML = (m && ic.restore) || ic.max;
  $('tb-max').title = m ? tr('Eski boyut') : tr('Büyüt');
}
window.addEventListener('resize', () => { clearTimeout(syncMax.t); syncMax.t = setTimeout(syncMax, 80); });
Promise.resolve(invoke('win_style')).then(applyWinStyle).catch(() => applyWinStyle({ os: 'linux', wm: 'kde', left: [], right: ['minimize', 'maximize', 'close'] }));
const winCmd = (c, a) => Promise.resolve(invoke(c, a)).catch(() => {});
$('tb-mode').addEventListener('click', () => winCmd('win_set_compact', { compact: !state.compact }));
$('tb-min').addEventListener('click', () => winCmd('win_minimize'));
$('tb-max').addEventListener('click', (e) => { winCmd('win_toggle_maximize'); e.currentTarget.blur(); });
// Uygulamadan çık: önce ekranda sorulur, onaylanırsa arayüz tamamen kapanır (servis çalışmaya devam eder).
const askQuit = () => { $('quit-dlg').hidden = false; $('quit-no').focus(); };
$('tb-power').addEventListener('click', askQuit);
$('c-quit').addEventListener('click', askQuit);
$('quit-no').addEventListener('click', () => { $('quit-dlg').hidden = true; });
$('quit-yes').addEventListener('click', () => winCmd('app_quit'));
$('quit-dlg').addEventListener('click', (e) => { if (e.target === $('quit-dlg')) $('quit-dlg').hidden = true; });
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !$('quit-dlg').hidden) $('quit-dlg').hidden = true; });
$('tb-close').addEventListener('click', () => winCmd('win_close'));
if (inTauri && window.__TAURI__.event) {
  window.__TAURI__.event.listen('xc-mode', (e) => setMode(e.payload));
  window.__TAURI__.event.listen('xc-visible', (e) => {
    state.trayHidden = !e.payload;
    if (e.payload) { refreshStatus(); pollLive(); }
  });
} else {
  window.addEventListener('xc-mock-mode', (e) => setMode(e.detail));
}
Promise.resolve(invoke('win_is_compact')).then((c) => { if (c) setMode(true); }).catch(() => {});

// Kompakt görünüm: sık kullanılan ayarlar tek sütunda.
const C_POWER = [['silent', 'Sessiz'], ['balanced', 'Dengeli'], ['turbo', 'Turbo']];
const C_FAN = [['auto', 'Otomatik'], ['preset:silent', 'Sessiz'], ['preset:balanced', 'Dengeli'], ['preset:turbo', 'Turbo']];
const C_CPU = [['preset:silent', 'Sessiz'], ['preset:balanced', 'Dengeli'], ['preset:turbo', 'Turbo'], ['default', 'Varsayılan']];
function buildSeg(id, list) {
  $(id).innerHTML = list.map(([k, n]) => `<button type="button" data-k="${k}" aria-pressed="false">${tr(n)}</button>`).join('');
}
buildSeg('c-power', C_POWER); buildSeg('c-fan', C_FAN); buildSeg('c-cpu', C_CPU);

function fanKeyOf(st) {
  const m = st?.fan?.mode;
  if (m === 'auto') return 'auto';
  if (m === 'manual') return 'manual';
  const c = st?.fan?.curve;
  if (!c) return null;
  const p = guessPreset(c);
  if (p) return 'preset:' + p;
  const hit = profs.fan.items.find((i) => profEq.fan(i.data, c));
  return hit ? 'prof:' + hit.id : 'custom';
}
function cpuKeyOf(st) {
  if (!st?.cpu) return null;
  const k = cpuKey(st);
  if (k !== 'custom') return k;
  const hit = profs.cpu.items.find((i) => profEq.cpu(i.data, st.cpu_setting));
  return hit ? 'prof:' + hit.id : 'custom';
}
function markSeg(id, key) {
  $(id).querySelectorAll('button').forEach((b) => { const on = b.dataset.k === key; b.classList.toggle('active', on); b.setAttribute('aria-pressed', on); });
}
const compactSig = {};
function profChips(id, kind, activeKey) {
  const sig = JSON.stringify([profs[kind].items.map((i) => [i.id, i.name]), activeKey]);
  if (compactSig[id] === sig) return;
  compactSig[id] = sig;
  $(id).innerHTML = profs[kind].items.map((i) => `<button class="pchip${activeKey === 'prof:' + i.id ? ' active' : ''}" type="button" data-id="${i.id}" aria-pressed="${activeKey === 'prof:' + i.id}">${esc(i.name)}</button>`).join('');
}
function renderCompact(force) {
  if (!state.compact) return;
  const st = state.st, l = state.live, tel = st?.telemetry;
  setTemp('cp-temp', tel?.cpu_temp_c);
  setTemp('cp-gtemp', tel?.gpu_temp_c);
  const pw = st?.cpu?.power_w;
  setTxt('cp-w', pw == null ? '--' : pw.toFixed(0));
  const g = l?.gpu;
  setTxt('cp-gw', g && g.state === 'active' && g.power_w != null ? g.power_w.toFixed(0) : '--');
  setTxt('cp-fan', tel ? `${tel.cpu_fan_rpm} / ${tel.gpu_fan_rpm}` : '--');
  const b = l?.battery;
  setTxt('cp-bat', b?.percent ?? '--');
  setTxt('cp-bat-sub', b ? (BAT_STATUS[b.status] || b.status) + (b.power_w > 0.5 ? ` · ${b.power_w.toFixed(0)} W` : '') : tr('Batarya yok'));
  markSeg('c-power', st?.power_mode);
  const fk = fanKeyOf(st), ck = cpuKeyOf(st);
  if (force) delete compactSig['c-fan-prof'], delete compactSig['c-cpu-prof'];
  markSeg('c-fan', fk); markSeg('c-cpu', ck);
  profChips('c-fan-prof', 'fan', fk); profChips('c-cpu-prof', 'cpu', ck);
}
$('c-power').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  act('set_power', { mode: b.dataset.k }, trf`Güç modu: ${b.textContent}`);
});
$('c-fan').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const k = b.dataset.k; state.userFan = false; state.dirty = false;
  if (k === 'auto') act('set_fan', { setting: { type: 'auto' } }, tr('Fanlar otomatiğe alındı'), () => saveLastFan({ kind: 'auto' }));
  else act('set_fan', { setting: { type: 'preset', preset: k.slice(7) } }, trf`Fan profili: ${b.textContent}`, () => saveLastFan({ kind: 'preset', name: k.slice(7) }));
});
$('c-fan-prof').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const it = profs.fan.items.find((i) => String(i.id) === b.dataset.id); if (!it) return;
  state.userFan = false; state.dirty = false;
  const curve = clone(it.data);
  act('set_fan', { setting: { type: 'curve', curve } }, trf`Fan profili: ${it.name}`, () => { saveLastFan({ kind: 'custom', curve: clone(curve) }); saveCustomCurve(curve); });
});
$('c-cpu').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const k = b.dataset.k;
  act('set_cpu', { setting: k === 'default' ? { type: 'default' } : { type: 'preset', preset: k.slice(7) } }, trf`İşlemci profili: ${b.textContent}`);
});
$('c-cpu-prof').addEventListener('click', (e) => {
  const b = e.target.closest('button'); if (!b) return;
  const it = profs.cpu.items.find((i) => String(i.id) === b.dataset.id); if (!it) return;
  const setting = clone(it.data);
  act('set_cpu', { setting }, trf`İşlemci profili: ${it.name}`, () => { saveCustomCpu(setting); state.cpuEditing = false; });
});

// ───────── Dil ─────────
$('lang').innerHTML = LANGS.map(([id, name]) => `<option value="${id}">${name}</option>`).join('');
$('lang').value = LANG;
$('lang').addEventListener('change', () => { save('lang', $('lang').value); location.reload(); }); // yazılar yüklenirken çevrilir
winCmd('set_tray_text', { compact: tr('Kompakt aç') });

// ───────── Başlat ─────────
buildThemes();
buildGpuCharts();
setLedType('keyboard');
go(localStorage.getItem('tab') || 'home');
refreshStatus();
refreshInfo();
pollLive();
setInterval(refreshStatus, 2000);
setInterval(pollLive, 1000);
setInterval(refreshInfo, 30000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) { refreshStatus(); pollLive(); } });
