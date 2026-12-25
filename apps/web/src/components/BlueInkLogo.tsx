export function BlueInkLogo({ size = 32 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 128 128"
      fill="none"
      role="img"
      aria-label="BlueInk Logo"
      style={{ flexShrink: 0, display: 'block' }}
    >
      <defs>
        <linearGradient id="bi-app-bg" x1="12" y1="8" x2="116" y2="120" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#3B82F6" />
          <stop offset="52%" stopColor="#2563EB" />
          <stop offset="100%" stopColor="#4338CA" />
        </linearGradient>
        <linearGradient id="bi-app-sheen" x1="20" y1="12" x2="88" y2="82" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" stopOpacity="0.28" />
          <stop offset="100%" stopColor="#FFFFFF" stopOpacity="0" />
        </linearGradient>
        <linearGradient id="bi-app-drop" x1="48" y1="22" x2="82" y2="104" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#FFFFFF" />
          <stop offset="100%" stopColor="#DBEAFE" />
        </linearGradient>
      </defs>
      <rect x="6" y="6" width="116" height="116" rx="28" fill="url(#bi-app-bg)" />
      <rect x="6.5" y="6.5" width="115" height="115" rx="27.5" stroke="#FFFFFF" strokeOpacity="0.22" />
      <path d="M6 34C6 18.536 18.536 6 34 6H94C109.464 6 122 18.536 122 34V52C92 40 44 48 6 70V34Z" fill="url(#bi-app-sheen)" />
      <path
        d="M64 22C64 22 34 56.5 34 77C34 93.5685 47.4315 107 64 107C80.5685 107 94 93.5685 94 77C94 56.5 64 22 64 22Z"
        fill="url(#bi-app-drop)"
      />
      <path d="M51 77L77 63M51 77L73 89" stroke="#2563EB" strokeWidth="5.5" strokeLinecap="round" />
      <circle cx="51" cy="77" r="7.5" fill="#1D4ED8" />
      <circle cx="77" cy="63" r="6.5" fill="#3B82F6" />
      <circle cx="73" cy="89" r="6.5" fill="#4338CA" />
      <circle cx="51" cy="77" r="2.7" fill="#EFF6FF" />
      <circle cx="77" cy="63" r="2.3" fill="#EFF6FF" />
      <circle cx="73" cy="89" r="2.3" fill="#EFF6FF" />
    </svg>
  );
}
