'use strict';
// Tauri dışında (tarayıcıda önizleme) kullanılan sahte arka uç. Uygulamada hiç çağrılmaz.
(function () {
  const m = { power: 'turbo', fan: 'curve', cpuSetting: null, led: null, t0: Date.now() };
  const wave = (p, a, b) => a + (b - a) * (0.5 + 0.5 * Math.sin((Date.now() - m.t0) / p));
  const noise = (a) => (Math.random() - 0.5) * a;
  const asleep = () => location.search.includes('gpusleep');
  const preset = [[40, 20], [50, 25], [55, 30], [60, 35], [70, 45], [75, 60], [85, 80], [95, 100]];

  window.mockInvoke = function (cmd, args) {
    if (!['status', 'system_info', 'live_stats'].includes(cmd)) console.log('[mock]', cmd, JSON.stringify(args));
    switch (cmd) {
      case 'history': {
        const now = Math.floor(Date.now() / 1000), out = [];
        for (let i = 1200; i > 0; i--) {
          const t = now - i * 6, ph = t / 140;
          out.push({ t, cpu_c: Math.round(55 + 25 * Math.abs(Math.sin(ph))), gpu_c: Math.round(48 + 14 * Math.abs(Math.sin(ph * 0.7))),
            cpu_w: Math.max(4, 12 + 40 * Math.abs(Math.sin(ph)) + noise(6)), cpu_rpm: 2200, gpu_rpm: 2100 });
        }
        return Promise.resolve(out);
      }
      case 'win_style': {
        const q = new URLSearchParams(location.search);
        if (q.get('os') === 'windows') return Promise.resolve({ os: 'windows', wm: '', left: [], right: ['minimize', 'maximize', 'close'] });
        if (q.get('wm') === 'gnome') return Promise.resolve({ os: 'linux', wm: 'gnome', left: [], right: ['minimize', 'maximize', 'close'] });
        if (q.get('wm') === 'gnomeleft') return Promise.resolve({ os: 'linux', wm: 'gnome', left: ['close'], right: [] });
        return Promise.resolve({ os: 'linux', wm: 'kde', left: [], right: ['minimize', 'maximize', 'close'], icons: q.get('icons') || '' });
      }
      case 'win_set_compact': m.compact = !!args.compact; window.dispatchEvent(new CustomEvent('xc-mock-mode', { detail: m.compact })); return Promise.resolve();
      case 'win_is_compact': return Promise.resolve(!!m.compact);
      case 'win_minimize': case 'win_toggle_maximize': case 'win_close': case 'app_quit': return Promise.resolve();
      case 'status': {
        const t = Math.round(wave(5000, 52, 72));
        const c = { cpu: preset, gpu: preset.map((p) => p.slice()), shared_temp: true };
        return Promise.resolve({
          version: 'mock', telemetry: { cpu_temp_c: t + 6, gpu_temp_c: t, cpu_fan_rpm: 2200 + Math.round(wave(7000, 0, 900)), gpu_fan_rpm: 2100 + Math.round(wave(9000, 0, 800)) },
          power_mode: m.power, fan: { mode: m.fan, cpu_percent: 41, gpu_percent: 41, emergency: location.search.includes('emergency'), curve: location.search.includes('nocurve') ? undefined : c },
          led: m.led, last_error: null,
          cpu: { limits: (m.cpuSetting && m.cpuSetting.type === 'custom') ? { pl1_w: m.cpuSetting.pl1_w, pl2_w: m.cpuSetting.pl2_w } : m.cpuSetting && m.cpuSetting.type === 'preset' ? ({ balanced: { pl1_w: 45, pl2_w: 90 }, silent: { pl1_w: 28, pl2_w: 45 } }[m.cpuSetting.preset] || { pl1_w: 65, pl2_w: 115 }) : { pl1_w: 65, pl2_w: 115 }, default_limits: { pl1_w: 65, pl2_w: 115 }, tdp_w: 45, epp: 'performance',
            epp_available: ['default', 'performance', 'balance_performance', 'balance_power', 'power'], governor: 'powersave', turbo: true, ppd_profile: 'performance', power_w: Math.round(wave(3500, 8, 58) * 10) / 10 },
          cpu_setting: m.cpuSetting,
          powersave: { mode: m.ps || 'off', active: m.ps === 'on' || m.ps === 'auto', ac: false },
        });
      }
      case 'update_enabled': return Promise.resolve(true);
      case 'update_check': return Promise.resolve(new URLSearchParams(location.search).has('upd') ? { version: '0.1.6', notes: 'Örnek not' } : null);
      case 'update_install': return Promise.reject('önizlemede kurulmaz');
      case 'system_specs': return Promise.resolve([['Cihaz', 'CASPER EXCALIBUR G870'], ['İşlemci', '12th Gen Intel Core i5-12450H'], ['Çekirdek', '8 (4 P + 4 E), 12 iş parçacığı'],
        ['Bellek', '32 GB DDR4 3200 MT/s (2 × 16 GB)'], ['Ekran kartı', 'GeForce RTX 4060 Laptop · 8 GB'], ['NVIDIA sürücüsü', '621.24'], ['Ekran kartı', 'Intel UHD Graphics'], ['Ekran', '1920 × 1080, 180 Hz'],
        ['Disk', 'CT1000P3PSSD8 · 1 TB NVMe'], ['Disk', 'KINGSTON SNV2S1000G · 1 TB NVMe'], ['Anakart', 'NLXB 001'], ['BIOS', 'CQ111 (17.04.2023)'], ['İşletim sistemi', 'Windows 11 Pro 26H2 (26300.9457)']].map(([k, v]) => ({ k, v })));
      case 'system_info':
        return Promise.resolve({ vendor: 'CASPER BILGISAYAR SISTEMLERI', model: 'EXCALIBUR G870', cpu_name: '12th Gen Intel(R) Core(TM) i5-12450H',
          gpu: { name: 'RTX 4060', usage_percent: 34 }, ram_used_gb: 8.2, ram_total_gb: 31.1, disk_used_gb: 506, disk_total_gb: 928 });
      case 'live_stats': {
        const base = wave(4000, 8, 60);
        const cores = Array.from({ length: 12 }, (_, i) => ({ id: i, kind: i < 8 ? 'P' : 'E',
          freq_mhz: Math.round(Math.max(800, Math.min(i < 8 ? 4400 : 3300, wave(2500 + i * 300, 1000, i < 8 ? 4400 : 3300) + noise(300)))),
          usage: Math.max(0, Math.min(100, base + noise(40))) }));
        const gsleep = asleep();
        return Promise.resolve({
          cpu: { usage: base, freq_mhz: Math.round(cores.reduce((s, c) => s + c.freq_mhz, 0) / 12), max_mhz: 4400, cores },
          gpu: gsleep ? { state: 'suspended', name: '' } : { state: 'active', name: 'RTX 4060', temp_c: 60, util_gpu: Math.round(wave(3000, 4, 90)), util_mem: Math.round(wave(3500, 2, 55)),
            util_enc: Math.round(Math.max(0, wave(6000, -30, 40))), util_dec: Math.round(Math.max(0, wave(8000, -40, 30))),
            mem_used_mib: 930 + Math.round(wave(9000, 0, 2400)), mem_total_mib: 8188, power_w: wave(3000, 14, 88), power_limit_w: null,
            clock_gr_mhz: Math.round(wave(3000, 600, 2500)), clock_mem_mhz: 8001, clock_max_gr_mhz: 3105, pstate: 'P0', fan_percent: null },
          ram_used_gb: 8.2 + wave(9000, 0, 1.5), ram_total_gb: 31.1,
          battery: { status: 'Discharging', percent: 96, health_percent: 76, full_mah: 3171, design_mah: 4170, power_w: 14.2, voltage_v: 16.5, cycles: null },
        });
      }
      case 'set_power': m.power = args.mode; break;
      case 'set_cpu': m.cpuSetting = args.setting.type === 'default' ? null : args.setting; break;
      case 'set_fan': m.fan = args.setting.type; break;
      case 'set_powersave': m.ps = args.mode; break;
      case 'set_led': m.led = args.setting.type === 'off' ? { type: 'off' } : args.setting; break;
    }
    return Promise.resolve();
  };
})();
