const paths = {
  edit: <path d="m14 5 4-3 4 4-4 4M14 5l4 5-8 8-5 1 1-5zM11 4H3v18h17v-9"/>,
  copy: <><rect x="8" y="7" width="12" height="15" rx="1.5"/><path d="M15 4V2H4a1 1 0 0 0-1 1v13h2"/></>,
  layers: <path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/>,
  next: <path d="M4 12h16m-7-7 7 7-7 7"/>,
  folderAdd: <path d="M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM9 13.5h6m-3-3v6"/>,
  micOff: <path d="M3 3l18 18M9 5a3 3 0 0 1 6 1v5m-6-2v2a3 3 0 0 0 4 3m-8-3a7 7 0 0 0 12 5m2-5-.3 2M12 18v3m-3 0h6"/>,
  more: <path d="M5 12h.01M12 12h.01M19 12h.01" strokeWidth="3.3"/>,
  chain: <path d="m9 15 6-6M10 6l2-2a5.66 5.66 0 0 1 8 8l-3 3M7 9l-3 3a5.66 5.66 0 0 0 8 8l2-2"/>,
  down: <path d="M12 4v16m-7-7 7 7 7-7"/>,
  trash: <path d="M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7"/>,
  add: <path d="M12 5v14M5 12h14"/>,
  send: <path d="M12 20V4m-7 7 7-7 7 7"/>,
  close: <path d="m6 6 12 12M6 18 18 6"/>,
  check: <path d="m4 12 5 5L20 6"/>,
  search: <><circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/></>,
  folder: <path d="M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM3 10h18"/>,
  doc: <path d="M5 3h9l5 5v13H5zM14 3v6h5M9 13h6m-6 4h4"/>,
  open: <path d="M14 4h6v6M20 4 9 15M10 5H4v15h15v-6"/>,
  notes: <path d="M4 4h16v12l-5 5H4zM15 21v-6h5M8 9h8m-8 4h4"/>,
  wave: <path d="M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4"/>,
  menu: <path d="M3 5h18v14H3zM9 5v14"/>,
  database: <><ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 4 16 4 16 0V5M4 12c0 4 16 4 16 0"/></>,
  transcript: <><path d="M4 5h16v12H9l-5 4V5Z" /><path d="M8 9h8M8 13h5" /></>,
  bookmark: <path d="M6 4h12v17l-6-4-6 4V4Z" />,
  system: <><path d="M4 12v-1a8 8 0 0 1 16 0v1" /><rect x="3" y="11" width="4" height="8" rx="1.5" /><rect x="17" y="11" width="4" height="8" rx="1.5" /></>,
  microphone: <><rect x="9" y="3" width="6" height="12" rx="3" /><path d="M5 11v1a7 7 0 0 0 14 0v-1M12 19v3M9 22h6" /></>,
  cpu: <><rect x="5" y="5" width="14" height="14" rx="3" /><rect x="9" y="9" width="6" height="6" rx="1" /><path d="M8 2v3m8-3v3M8 19v3m8-3v3M2 8h3m-3 8h3M19 8h3m-3 8h3" /></>,
  refresh: <><path d="M20 6v5h-5M4 18v-5h5" /><path d="M6 8a7 7 0 0 1 12-1l2 4M4 13l2 4a7 7 0 0 0 12-1" /></>,
  settings: <><path d="M3 7h7m5 0h6M3 17h3m5 0h10" /><circle cx="12.5" cy="7" r="2.5" /><circle cx="8.5" cy="17" r="2.5" /></>,
  keyboard: <><rect x="2" y="5" width="20" height="14" rx="2" /><path d="M6 9h1m2 0h1m2 0h1m2 0h1m2 0h.5M6 12h1m2 0h1m2 0h1m2 0h1m2 0h.5M7 15h10" /></>,
  chevron: <path d="m6 9 6 6 6-6" />,
  play: <path fill="currentColor" stroke="none" d="M6.5 4.8c0-1 1-1.5 1.9-.9l11 7.1c.8.5.8 1.5 0 2l-11 7.1c-.9.6-1.9.1-1.9-.9Z" />,
  stop: <rect x="5" y="5" width="14" height="14" rx="2" fill="currentColor" stroke="none" />,
} as const;

export function Icon({ name, size = 16 }: { name: keyof typeof paths; size?: number }) {
  return <svg aria-hidden="true" focusable="false" style={{ width: size, height: size }} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">{paths[name]}</svg>;
}

export function BrandMark() {
  return <svg className="brand-mark" width="25" height="25" viewBox="0 0 24 24" aria-hidden="true">
    <path d="M2 10v4m5-8v12m5-15v18m5-14v10m5-7v4" stroke="currentColor" strokeLinecap="round" strokeWidth="3"/>
  </svg>;
}

export function SoundWave() {
  return <svg className="sound-wave" viewBox="0 0 160 70" aria-hidden="true">
    <path stroke="currentColor" strokeWidth="4" strokeLinecap="round" fill="none"
      d="M5 34v2m10-9v16m10-22v28m10-18v8m10-14v20m10-31v42M65 6v58m10-38v18m10-24v30m10-37v44m10-30v16m10-12v8m10-18v28m10-33v38m10-28v18m10-11v4"/>
  </svg>;
}

export function EmptyMark() {
  return <svg className="empty-mark" width="92" height="70" viewBox="0 0 92 70" fill="none" aria-hidden="true">
    <path d="M6 19v-6h7m66 0h7v6M6 52v6h7m66 0h7v-6" stroke="#D1CCC1" strokeWidth="1.5"/>
    <path d="M24 18h40a3 3 0 0 1 3 3v28a3 3 0 0 1-3 3H38l-9 7v-7h-5a3 3 0 0 1-3-3V21a3 3 0 0 1 3-3Z" fill="#EADDC3" transform="rotate(-7 44 36)"/>
    <path d="M29 13h39a3 3 0 0 1 3 3v29a3 3 0 0 1-3 3H46l-10 8v-8h-7a3 3 0 0 1-3-3V16a3 3 0 0 1 3-3Z" fill="#FFFEFB" stroke="#77766D" strokeWidth="1.5"/>
    <path d="M35 24h26M35 30h19" stroke="#85847B" strokeWidth="2" strokeLinecap="round"/><path d="M35 37h10" stroke="#C08B28" strokeWidth="3" strokeLinecap="round"/>
  </svg>;
}
