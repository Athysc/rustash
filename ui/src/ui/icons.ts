// Inline SVG icons from the approved mockup (24px grid, stroke).
const PATHS = {
  home: '<path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"/>',
  activity: '<path d="M3 12h4l3-8 4 16 3-8h4"/>',
  history: '<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/>',
  key: '<circle cx="8" cy="15" r="4"/><path d="m11 12 9-9M17 6l3 3M15 8l2 2"/>',
  terminal: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3M13 15h4"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>',
  lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  folder: '<path d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.8h.01"/>',
} as const;

export type IconName = keyof typeof PATHS;

export function icon(name: IconName, size = 16): string {
  return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${PATHS[name]}</svg>`;
}

// Rustash app mark (concept B "R-Forward"): the hand-tuned 32 px master from
// design/logo/concepts/concept-b/icon-32.svg, inlined so it stays pixel-sharp.
export function brandMark(): string {
  return '<svg width="32" height="32" viewBox="0 0 32 32" aria-hidden="true"><defs><linearGradient id="rustash-brand-g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#5b6df2"/><stop offset="1" stop-color="#3b45c8"/></linearGradient></defs><rect x="1" y="1" width="30" height="30" rx="6" fill="url(#rustash-brand-g)"/><g fill="none" stroke-linecap="round" stroke-linejoin="round" stroke="#fff" stroke-width="3"><path d="M10.5 7.5V24.5"/><path d="M10.5 7.5H16A4.5 4.5 0 0 1 16 16.5H10.5"/><path d="M14.5 16.5L22.5 24.5"/><path d="M22.5 20.5V24.5H18.5"/></g></svg>';
}
