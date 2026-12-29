import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, '..');
const assetsDir = path.join(rootDir, 'assets');
fs.mkdirSync(assetsDir, { recursive: true });

// Strictly factual, publicly verifiable capabilities (Dec 2026).
// Values: 'full' | 'partial' | 'no'
const TOOLS = [
  { id: 'blueink', label: 'BlueInk', sub: 'v2.2.1', highlight: true },
  { id: 'airdrop', label: 'AirDrop', sub: 'Apple' },
  { id: 'localsend', label: 'LocalSend', sub: 'OSS' },
  { id: 'pairdrop', label: 'PairDrop', sub: 'Web' },
  { id: 'blip', label: 'Blip', sub: 'App' },
];

const ROWS = [
  { label: 'Windows, macOS, Linux & Android', values: { blueink: 'full', airdrop: 'no', localsend: 'full', pairdrop: 'partial', blip: 'full' } },
  { label: 'Zero-install browser peer', values: { blueink: 'full', airdrop: 'no', localsend: 'partial', pairdrop: 'full', blip: 'no' } },
  { label: 'Zero account / sign-in required', values: { blueink: 'full', airdrop: 'partial', localsend: 'full', pairdrop: 'full', blip: 'no' } },
  { label: 'Offline Wi-Fi, hotspot & USB tether', values: { blueink: 'full', airdrop: 'full', localsend: 'full', pairdrop: 'partial', blip: 'partial' } },
  { label: 'Cross-network / mobile data E2EE', values: { blueink: 'full', airdrop: 'partial', localsend: 'no', pairdrop: 'full', blip: 'full' } },
  { label: 'Auto LAN → Encrypted Relay fallback', values: { blueink: 'full', airdrop: 'partial', localsend: 'no', pairdrop: 'partial', blip: 'full' } },
  { label: 'Nested folder transfers', values: { blueink: 'full', airdrop: 'full', localsend: 'full', pairdrop: 'partial', blip: 'full' } },
  { label: 'Text & screenshot clipboard sync', values: { blueink: 'full', airdrop: 'partial', localsend: 'partial', pairdrop: 'partial', blip: 'no' } },
  { label: 'Write-only Blind Drop Box link', values: { blueink: 'full', airdrop: 'no', localsend: 'no', pairdrop: 'no', blip: 'no' } },
  { label: 'Offline outbox & pickup links (24h E2EE)', values: { blueink: 'full', airdrop: 'no', localsend: 'no', pairdrop: 'no', blip: 'partial' } },
  { label: 'Burn-After-Read one-time secrets', values: { blueink: 'full', airdrop: 'no', localsend: 'no', pairdrop: 'no', blip: 'no' } },
  { label: 'Instant URL handoff (“Open on PC”)', values: { blueink: 'full', airdrop: 'partial', localsend: 'no', pairdrop: 'no', blip: 'no' } },
  { label: 'Open source & self-hostable relay', values: { blueink: 'full', airdrop: 'no', localsend: 'partial', pairdrop: 'full', blip: 'no' } },
  { label: 'CLI, Auto-Sync Folders & hooks', values: { blueink: 'full', airdrop: 'no', localsend: 'no', pairdrop: 'no', blip: 'no' } },
  { label: 'App Store / Play Store listing', values: { blueink: 'partial', airdrop: 'full', localsend: 'full', pairdrop: 'no', blip: 'full' } },
];

const TOTAL = ROWS.length;

function esc(str) {
  return String(str)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;');
}

function computeStats() {
  return TOOLS.map((t) => {
    let full = 0;
    let partial = 0;
    for (const r of ROWS) {
      const v = r.values[t.id];
      if (v === 'full') full += 1;
      else if (v === 'partial') partial += 1;
    }
    return { ...t, full, partial };
  }).sort((a, b) => (b.full + b.partial * 0.5) - (a.full + a.partial * 0.5));
}

const THEMES = {
  dark: {
    outerBg: '#090d16',
    cardBg: '#101726',
    cardBorder: '#1e293b',
    subBg: '#0c1220',
    rowAlt: 'rgba(148,163,184,0.04)',
    line: 'rgba(148,163,184,0.12)',
    text: '#f8fafc',
    text2: '#cbd5e1',
    muted: '#94a3b8',
    dim: '#475569',
    accent: '#2563eb',
    accentSoft: 'rgba(37,99,235,0.14)',
    accentBorder: 'rgba(59,130,246,0.42)',
    fullFill: '#10b981',
    fullBg: 'rgba(16,185,129,0.18)',
    partialFill: '#f59e0b',
    partialBg: 'rgba(245,158,11,0.18)',
    noFill: '#475569',
    barTrack: '#182235',
    peerBar: '#3b82f6',
    peerBarPartial: 'rgba(245,158,11,0.72)',
  },
  light: {
    outerBg: '#f3f5f9',
    cardBg: '#ffffff',
    cardBorder: '#e2e8f0',
    subBg: '#f8fafc',
    rowAlt: 'rgba(15,23,42,0.025)',
    line: '#e2e8f0',
    text: '#0f172a',
    text2: '#334155',
    muted: '#64748b',
    dim: '#94a3b8',
    accent: '#2563eb',
    accentSoft: '#eff6ff',
    accentBorder: '#93c5fd',
    fullFill: '#059669',
    fullBg: '#dcfce7',
    partialFill: '#b45309',
    partialBg: '#fef3c7',
    noFill: '#94a3b8',
    barTrack: '#e2e8f0',
    peerBar: '#64748b',
    peerBarPartial: '#d97706',
  },
};

function renderGlyph(status, cx, cy, p) {
  if (status === 'full') {
    return `<g>
      <circle cx="${cx}" cy="${cy}" r="10.5" fill="${p.fullBg}" />
      <path d="M ${cx - 4.3} ${cy + 0.2} L ${cx - 1.3} ${cy + 3.2} L ${cx + 4.7} ${cy - 3.1}" fill="none" stroke="${p.fullFill}" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>
    </g>`;
  }
  if (status === 'partial') {
    return `<g>
      <circle cx="${cx}" cy="${cy}" r="10.5" fill="${p.partialBg}" />
      <path d="M ${cx - 4.2} ${cy} L ${cx + 4.2} ${cy}" fill="none" stroke="${p.partialFill}" stroke-width="2.2" stroke-linecap="round"/>
    </g>`;
  }
  return `<circle cx="${cx}" cy="${cy}" r="3.2" fill="${p.noFill}" opacity="0.55"/>`;
}

function buildSvg(mode) {
  const p = THEMES[mode];
  const stats = computeStats();
  const W = 960;
  const VER = TOOLS[0].sub;

  const fontSans = "'Plus Jakarta Sans', 'Segoe UI', -apple-system, BlinkMacSystemFont, sans-serif";
  const fontMono = "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace";

  // Coverage bars layout
  const barCardY = 112;
  const barCardH = 166;
  const barStartX = 186;
  const barMaxW = 556;
  const barH = 14;
  const barGap = 27;

  const barsMarkup = stats
    .map((s, i) => {
      const y = barCardY + 42 + i * barGap;
      const fullW = Math.round((s.full / TOTAL) * barMaxW);
      const partW = Math.round((s.partial / TOTAL) * barMaxW);
      const fillFull = s.highlight ? p.accent : p.fullFill;
      const fillPart = p.partialFill;
      const countText = s.partial > 0 ? `${s.full} full · ${s.partial} partial` : `${s.full} full`;
      return `<g>
        <text x="64" y="${y + 11}" font-family="${fontSans}" font-size="13" font-weight="${s.highlight ? '800' : '600'}" fill="${s.highlight ? p.text : p.text2}">${esc(s.label)}${s.highlight ? ` ${esc(VER)}` : ''}</text>
        <rect x="${barStartX}" y="${y}" width="${barMaxW}" height="${barH}" rx="7" fill="${p.barTrack}"/>
        ${fullW > 0 ? `<rect x="${barStartX}" y="${y}" width="${fullW}" height="${barH}" rx="7" fill="${fillFull}"/>` : ''}
        ${partW > 0 ? `<rect x="${barStartX + Math.max(0, fullW - 2)}" y="${y}" width="${partW + 2}" height="${barH}" rx="4" fill="${fillPart}" opacity="0.88"/>` : ''}
        <text x="${barStartX + barMaxW + 16}" y="${y + 11}" font-family="${fontMono}" font-size="11.5" font-weight="${s.highlight ? '700' : '500'}" fill="${s.highlight ? p.text : p.muted}">${esc(countText)}</text>
      </g>`;
    })
    .join('\n');

  // Dynamic matrix height (prevents row/footer overlap as rows grow)
  const tblX = 40;
  const tblY = 298;
  const tblW = 880;
  const hdrH = 54;
  const rowH = 30;
  const tblH = hdrH + ROWS.length * rowH + 6;
  const H = tblY + tblH + 54;
  const colStarts = [380, 488, 596, 704, 812];
  const colW = 108;

  const colHighlight = `<rect x="${colStarts[0]}" y="${tblY + 1}" width="${colW}" height="${tblH - 2}" rx="0" fill="${p.accentSoft}"/>
    <line x1="${colStarts[0]}" y1="${tblY}" x2="${colStarts[0]}" y2="${tblY + tblH}" stroke="${p.accentBorder}" stroke-width="1"/>
    <line x1="${colStarts[0] + colW}" y1="${tblY}" x2="${colStarts[0] + colW}" y2="${tblY + tblH}" stroke="${p.accentBorder}" stroke-width="1"/>`;

  const headersMarkup = TOOLS.map((t, i) => {
    const cx = colStarts[i] + colW / 2;
    return `<g>
      <text x="${cx}" y="${tblY + 24}" text-anchor="middle" font-family="${fontSans}" font-size="13" font-weight="${t.highlight ? '800' : '700'}" fill="${t.highlight ? p.accent : p.text}">${esc(t.label)}</text>
      <text x="${cx}" y="${tblY + 41}" text-anchor="middle" font-family="${fontMono}" font-size="10.5" font-weight="500" fill="${p.muted}">${esc(t.sub)}</text>
    </g>`;
  }).join('\n');

  const rowsMarkup = ROWS.map((row, idx) => {
    const yTop = tblY + hdrH + idx * rowH;
    const cy = yTop + rowH / 2;
    const zebra = idx % 2 === 1 ? `<rect x="${tblX + 1}" y="${yTop}" width="${tblW - 2}" height="${rowH}" fill="${p.rowAlt}"/>` : '';
    const line = idx > 0 ? `<line x1="${tblX + 14}" y1="${yTop}" x2="${tblX + tblW - 14}" y2="${yTop}" stroke="${p.line}" stroke-width="1"/>` : '';
    const glyphs = TOOLS.map((t, ti) => renderGlyph(row.values[t.id], colStarts[ti] + colW / 2, cy, p)).join('');
    return `<g>
      ${zebra}
      ${line}
      <text x="${tblX + 20}" y="${cy + 4.5}" font-family="${fontSans}" font-size="12.6" font-weight="500" fill="${p.text2}">${esc(row.label)}</text>
      ${glyphs}
    </g>`;
  }).join('\n');

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" role="img" aria-label="${esc(`BlueInk ${VER} Capability Comparison Matrix`)}">
  <defs>
    <linearGradient id="bi-mark-${mode}" x1="0" y1="0" x2="64" y2="64" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#2563EB"/>
      <stop offset="100%" stop-color="#4F46E5"/>
    </linearGradient>
  </defs>

  <rect width="${W}" height="${H}" rx="20" fill="${p.outerBg}"/>
  <rect x="16" y="16" width="${W - 32}" height="${H - 32}" rx="18" fill="${p.cardBg}" stroke="${p.cardBorder}" stroke-width="1.2"/>

  <!-- Header -->
  <g transform="translate(40, 38)">
    <rect width="48" height="48" rx="13" fill="url(#bi-mark-${mode})"/>
    <path d="M24 9C24 9 13.5 21.3 13.5 29.2C13.5 35.0 18.2 39.7 24 39.7C29.8 39.7 34.5 35.0 34.5 29.2C34.5 21.3 24 9 24 9Z" fill="#ffffff" fill-opacity="0.96"/>
    <circle cx="20.2" cy="29.2" r="2.2" fill="#2563EB"/>
    <circle cx="28.5" cy="24.8" r="2.0" fill="#4F46E5"/>
    <circle cx="28.5" cy="33.0" r="2.0" fill="#2563EB"/>
    <path d="M22.0 28.2L26.7 25.8M22.0 30.3L26.7 32.0" stroke="#2563EB" stroke-width="1.6" stroke-linecap="round"/>

    <text x="64" y="22" font-family="${fontSans}" font-size="22" font-weight="800" fill="${p.text}" letter-spacing="-0.4">BlueInk ${esc(VER)} — Capability Comparison</text>
    <text x="64" y="42" font-family="${fontSans}" font-size="13" font-weight="500" fill="${p.muted}">${TOTAL} publicly verifiable capabilities · No synthetic scores · Verified Dec 2026</text>
  </g>

  <!-- Inline Legend -->
  <g transform="translate(596, 56)">
    ${renderGlyph('full', 12, 6, p)}
    <text x="27" y="10.5" font-family="${fontSans}" font-size="11.2" font-weight="600" fill="${p.text2}">Full</text>
    ${renderGlyph('partial', 74, 6, p)}
    <text x="90" y="10.5" font-family="${fontSans}" font-size="11.2" font-weight="600" fill="${p.text2}">Partial / Limited</text>
    ${renderGlyph('no', 206, 6, p)}
    <text x="218" y="10.5" font-family="${fontSans}" font-size="11.2" font-weight="600" fill="${p.text2}">Not supported</text>
  </g>

  <!-- Coverage Bar Card -->
  <rect x="40" y="${barCardY}" width="880" height="${barCardH}" rx="14" fill="${p.subBg}" stroke="${p.cardBorder}" stroke-width="1"/>
  <text x="64" y="${barCardY + 25}" font-family="${fontMono}" font-size="10.5" font-weight="700" fill="${p.muted}" letter-spacing="0.9">CAPABILITY COVERAGE (COUNT OF ${TOTAL} ROWS BELOW)</text>
  ${barsMarkup}

  <!-- 14-Row Visual Matrix -->
  <rect x="${tblX}" y="${tblY}" width="${tblW}" height="${tblH}" rx="14" fill="${p.subBg}" stroke="${p.cardBorder}" stroke-width="1"/>
  ${colHighlight}
  <line x1="${tblX}" y1="${tblY + hdrH}" x2="${tblX + tblW}" y2="${tblY + hdrH}" stroke="${p.cardBorder}" stroke-width="1"/>
  ${headersMarkup}
  ${rowsMarkup}

  <!-- Footer -->
  <text x="40" y="${H - 26}" font-family="${fontSans}" font-size="11.5" font-weight="500" fill="${p.muted}">Verified Dec 2026 from public product documentation and BlueInk ${esc(VER)} release assets. Usage scenarios in README.md.</text>
  <text x="${W - 40}" y="${H - 26}" text-anchor="end" font-family="${fontMono}" font-size="11" font-weight="600" fill="${p.accent}">blueink.redlineseal.com</text>
</svg>
`;
}

const stats = computeStats();
for (const mode of ['dark', 'light']) {
  const outPath = path.join(assetsDir, `comparison-matrix-${mode}.svg`);
  fs.writeFileSync(outPath, buildSvg(mode), 'utf8');
  console.log(`WROTE ${outPath} (${fs.statSync(outPath).size} bytes)`);
}
console.log('VERIFIED_COUNTS:', JSON.stringify(stats.map((s) => ({ id: s.id, full: s.full, partial: s.partial, total: TOTAL }))));
