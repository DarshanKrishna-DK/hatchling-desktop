/**
 * Icons for the Feed me ring and cards. Drawn by hand on a 24 grid, 1.75 strokes, round
 * joins, so they read at 22 px on the small round buttons.
 */
const P: Record<string, string> = {
  // Two sheets joining into one.
  merge: '<path d="M4 5h5l3 4"/><path d="M4 19h5l3-4"/><path d="M12 12h8"/><path d="m17 9 3 3-3 3"/>',
  // Arrows pressing a bar from both sides.
  shrink: '<path d="M12 3v6"/><path d="m9 6.5 3 3 3-3"/><path d="M12 21v-6"/><path d="m9 17.5 3-3 3 3"/><path d="M5 12h14"/>',
  // One sheet cut in two.
  split: '<path d="M12 3v18" stroke-dasharray="2.5 2.5"/><path d="M8 7H5v10h3"/><path d="M16 7h3v10h-3"/>',
  // A stack of pages with one picked.
  pages: '<rect x="8" y="3" width="11" height="14" rx="2"/><path d="M5 7v12a2 2 0 0 0 2 2h9"/><path d="m11 10 2 2 3.5-4"/>',
  rotate: '<path d="M20 11a8 8 0 1 0-2.4 6.6"/><path d="M20 4v7h-7"/>',
  images: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><circle cx="8.5" cy="10" r="1.6"/><path d="m4 17 5-4.5 3.5 3 3-2.5 4.5 4"/>',
  // Lines of text with a cursor.
  text: '<path d="M4 6h10"/><path d="M4 11h7"/><path d="M4 16h9"/><path d="M18 5v14"/><path d="M16 5h4"/><path d="M16 19h4"/>',
  convert: '<path d="M4 9h13"/><path d="m14 5.5 3.5 3.5-3.5 3.5"/><path d="M20 15H7"/><path d="m10 11.5-3.5 3.5 3.5 3.5"/>',
  resize: '<rect x="3" y="3" width="18" height="18" rx="2.5" stroke-dasharray="3 3"/><rect x="3" y="11" width="10" height="10" rx="2"/><path d="M15 9l4-4"/><path d="M15.5 5H19v3.5"/>',
  // A tag with a line through it: details removed.
  strip: '<path d="M3 12V5a2 2 0 0 1 2-2h7l9 9-9 9z"/><circle cx="8" cy="8" r="1.4"/><path d="m4 20 16-16"/>',
  pdf: '<path d="M6 3h8l5 5v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M14 3v5h5"/><path d="M8 13h8"/><path d="M8 17h5"/>',
  // A box with a zip running down it.
  zip: '<rect x="4" y="3" width="16" height="18" rx="2.5"/><path d="M12 3v2"/><path d="M12 7v2"/><path d="M12 11v2"/><rect x="10.5" y="14.5" width="3" height="3.5" rx="1"/>',
  // A pie with one big slice.
  space: '<path d="M12 3a9 9 0 1 0 9 9h-9z"/><path d="M15.5 3.7A9 9 0 0 1 20.3 8.5H15.5z"/>',
  dupes: '<rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/><path d="M11.5 14h5"/>',
  unzip: '<path d="M4 14v5a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5"/><path d="M12 15V3"/><path d="m8 7 4-4 4 4"/>',
  // A fingerprint of sorts: a hash sign.
  checksum: '<path d="M9 4 7 20"/><path d="M17 4l-2 16"/><path d="M4 9h16"/><path d="M3.5 15h16"/>',
  path: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3A4 4 0 0 0 13 5.3l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3A4 4 0 0 0 11 18.7l1-1"/>',
  more: '<circle cx="6" cy="12" r="1.3"/><circle cx="12" cy="12" r="1.3"/><circle cx="18" cy="12" r="1.3"/>',
  back: '<path d="M19 12H5"/><path d="m11 6-6 6 6 6"/>',
  go: '<path d="M5 12h14"/><path d="m13 6 6 6-6 6"/>',
  close: '<path d="m6 6 12 12"/><path d="M18 6 6 18"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  file: '<path d="M6 3h8l5 5v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M14 3v5h5"/>',
  copy: '<rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>',
  settings: '<path d="M4 7h9"/><path d="M17 7h3"/><circle cx="15" cy="7" r="2"/><path d="M4 17h3"/><path d="M11 17h9"/><circle cx="9" cy="17" r="2"/>',
  // A closed eye: go away for a while.
  hide: '<path d="M3 10c2.4 3 5.4 4.5 9 4.5s6.6-1.5 9-4.5"/><path d="m5.5 13.2-1.7 2.3"/><path d="m18.5 13.2 1.7 2.3"/><path d="M12 14.5v3"/>',
  // Six dots: this can be dragged.
  grip: '<circle cx="9" cy="6" r="1.2"/><circle cx="15" cy="6" r="1.2"/><circle cx="9" cy="12" r="1.2"/><circle cx="15" cy="12" r="1.2"/><circle cx="9" cy="18" r="1.2"/><circle cx="15" cy="18" r="1.2"/>',
};

/** An icon as an SVG element. Unknown names give the plain file. */
export function icon(name: string, size = 22): SVGSVGElement {
  const t = document.createElement("template");
  t.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[name] ?? P.file}</svg>`;
  return t.content.firstElementChild as SVGSVGElement;
}
