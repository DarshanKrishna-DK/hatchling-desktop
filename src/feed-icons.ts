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
  // A padlock, closed and open.
  lock: '<rect x="5" y="11" width="14" height="10" rx="2.5"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/><circle cx="12" cy="16" r="1.2"/>',
  unlock: '<rect x="5" y="11" width="14" height="10" rx="2.5"/><path d="M8 11V8a4 4 0 0 1 7.5-2"/><circle cx="12" cy="16" r="1.2"/>',
  // A page with a word written across it.
  watermark: '<rect x="5" y="3" width="14" height="18" rx="2.5"/><path d="m8.5 15.5 7-7"/><path d="m8.5 11.5 3-3"/><path d="m12.5 15.5 3-3"/>',
  // A page with its number at the foot.
  numbers: '<rect x="5" y="3" width="14" height="18" rx="2.5"/><path d="M9 8h6"/><path d="M9 11.5h4"/><path d="M11.2 16.2 12.4 15v3.5"/>',
  // A page going into the bin.
  delete: '<path d="M5 7h14"/><path d="M10 7V4.5h4V7"/><path d="M7 7l.8 12a2 2 0 0 0 2 1.9h4.4a2 2 0 0 0 2-1.9L17 7"/><path d="M10.5 11v5.5"/><path d="M13.5 11v5.5"/>',
  // Two pages changing places.
  order: '<rect x="3" y="6" width="7" height="12" rx="1.8"/><rect x="14" y="6" width="7" height="12" rx="1.8"/><path d="M7 3.5h10"/><path d="m14.5 1.5 2.5 2-2.5 2"/><path d="M17 20.5H7"/><path d="m9.5 18.5-2.5 2 2.5 2"/>',
  // A picture lifted out of a page.
  extract: '<path d="M11 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4"/><rect x="11" y="3" width="10" height="9" rx="2"/><path d="m12 10.5 3-3 2.2 2 1.5-1.2 2.3 2.2"/>',
  // A page of plain lines.
  textfile: '<path d="M6 3h8l5 5v11a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M14 3v5h5"/><path d="M8 12h8"/><path d="M8 15h8"/><path d="M8 18h5"/>',
  // A pen signing on a line.
  sign: '<path d="M4 20h16"/><path d="m14.5 4.5 3 3L9 16l-4 1 1-4z"/><path d="m12.5 6.5 3 3"/>',
  crop: '<path d="M7 2v13a2 2 0 0 0 2 2h13"/><path d="M2 7h13a2 2 0 0 1 2 2v13"/>',
  // A shape cut free of its ground.
  cutout: '<rect x="3" y="3" width="18" height="18" rx="2.5" stroke-dasharray="3 3"/><circle cx="12" cy="10" r="3"/><path d="M6.5 19a5.5 5.5 0 0 1 11 0"/>',
  // Three sliders.
  edit: '<path d="M6 4v5"/><path d="M6 13v7"/><circle cx="6" cy="11" r="2"/><path d="M12 4v9"/><path d="M12 17v3"/><circle cx="12" cy="15" r="2"/><path d="M18 4v2"/><path d="M18 10v10"/><circle cx="18" cy="8" r="2"/>',
  // A picture inside a wider frame.
  frame: '<rect x="2.5" y="4" width="19" height="16" rx="3"/><rect x="6.5" y="8" width="11" height="8" rx="1.5"/>',
  // A square post and a tall story side by side.
  social: '<rect x="3" y="8" width="10" height="10" rx="2"/><rect x="15.5" y="4" width="6" height="16" rx="2"/><path d="m5 15.5 2.5-2.5 2 1.8 1.5-1.3"/>',
  // A painter's board.
  palette: '<path d="M12 3a9 9 0 1 0 0 18c1.4 0 2-1 2-2 0-1.5-1-1.8-1-3 0-1 .8-2 2-2h2.5A3.5 3.5 0 0 0 21 10.500C20.5 6.2 16.7 3 12 3z"/><circle cx="7.8" cy="11" r="1.1"/><circle cx="10.5" cy="7.3" r="1.1"/><circle cx="15" cy="7.6" r="1.1"/>',
  // A sheet of cells.
  sheet: '<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M3 9.500h18"/><path d="M3 14.500h18"/><path d="M9.5 4v16"/>',
  braces: '<path d="M9 4c-2 0-3 1-3 3v2.500c0 1.3-.800 2.2-2 2.5 1.2.300 2 1.2 2 2.500V17c0 2 1 3 3 3"/><path d="M15 4c2 0 3 1 3 3v2.500c0 1.3.800 2.2 2 2.5-1.2.300-2 1.2-2 2.500V17c0 2-1 3-3 3"/>',
  // A brush sweeping.
  clean: '<path d="m14 4 6 6"/><path d="m17 7-6.5 6.5"/><path d="M10.5 13.5 8 11l-4.5 6.500c2 2.5 5 3.5 8 3z"/><path d="M4 4.500v2.5"/><path d="M2.8 5.800h2.5"/>',
  // Bars of a chart.
  stats: '<path d="M4 20V11"/><path d="M9.3 20V5"/><path d="M14.7 20v-7"/><path d="M20 20V8"/>',
  code: '<path d="m8 7-5 5 5 5"/><path d="m16 7 5 5-5 5"/><path d="m13.5 4-3 16"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v6"/><circle cx="12" cy="7.6" r=".600" fill="currentColor"/>',
  eye: '<path d="M2.5 12c2.4-4 5.6-6 9.5-6s7.1 2 9.5 6c-2.4 4-5.6 6-9.5 6s-7.1-2-9.5-6z"/><circle cx="12" cy="12" r="2.8"/>',
  eyeoff: '<path d="M2.5 12c2.4-4 5.6-6 9.5-6s7.1 2 9.5 6c-2.4 4-5.6 6-9.5 6s-7.1-2-9.5-6z"/><path d="m4 4 16 16"/>',
  // Film with a play mark.
  video: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="m10 9.2 5 2.8-5 2.800z"/>',
  // A note of music.
  audio: '<path d="M9 18V6l10-2v12"/><circle cx="6.5" cy="18" r="2.5"/><circle cx="16.5" cy="16" r="2.5"/>',
  // Scissors.
  trim: '<circle cx="6" cy="7" r="2.5"/><circle cx="6" cy="17" r="2.5"/><path d="m8 8.5 12 8"/><path d="m8 15.5 12-8"/>',
  gif: '<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M9.5 10.500H8a1.5 1.5 0 0 0 0 3h1.500V12"/><path d="M12.2 10.500v3"/><path d="M15 13.500v-3h2.2"/><path d="M15 12h1.7"/>',
  // A grid of small pictures.
  grid: '<rect x="3" y="3" width="7.5" height="7.5" rx="1.5"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.5"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.5"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.5"/>',
  qr: '<rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><path d="M14 14h2.500v2.5"/><path d="M21 14v3"/><path d="M14 20.500h3"/><path d="M19.5 20.500H21"/>',
  key: '<circle cx="8" cy="15" r="4.5"/><path d="m11.2 11.8 8.3-8.3"/><path d="m16 7 2.5 2.5"/><path d="m18.5 4.5 2 2"/>',
  // A dropper that picks a colour.
  pipette: '<path d="m13 7 4 4"/><path d="m11.5 8.5-7 7V19h3.500l7-7"/><path d="m14.5 5.5 1.3-1.300a2.3 2.3 0 0 1 3.3 0l.700.700a2.3 2.3 0 0 1 0 3.300L18.5 9.500z"/>',
  gradient: '<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M8 4v16" stroke-dasharray="1.5 2.5"/><path d="M12 4v16" stroke-dasharray="3 2"/><path d="M16 4v16"/>',
  // A spark: make something new.
  // The actions circle.
  pin: '<path d="M9 4h6l-1 6 3.500 3.500v1.500H6.500v-1.500L10 10z"/><path d="M12 15v6"/>',
  wave: '<path d="M8 13V6.500a1.500 1.500 0 0 1 3 0V11"/><path d="M11 11V4.500a1.500 1.500 0 0 1 3 0V11"/><path d="M14 11V6a1.500 1.500 0 0 1 3 0v8a6 6 0 0 1-6 6h-.500a5 5 0 0 1-4.200-2.300L4 14.200a1.400 1.400 0 0 1 2.300-1.600L8 14.500"/><path d="M19.500 3.500a4 4 0 0 1 1.500 3"/>',
  dance: '<path d="M9 18V6l10-2v12"/><circle cx="6.500" cy="18" r="2.500"/><circle cx="16.500" cy="16" r="2.500"/>',
  party: '<path d="m4 20 4.500-12 7.500 7.500z"/><path d="M14 4v2"/><path d="M19 9h2"/><path d="m17.500 5.500 1.500-1.500"/><path d="M12.500 9.500c1-2 3-2.500 4.500-1.500"/>',
  moon: '<path d="M19.500 14.500A8 8 0 0 1 9.500 4.500a8 8 0 1 0 10 10z"/>',
  walk: '<circle cx="13" cy="4.500" r="1.800"/><path d="m9 21 2.500-6-2-2.500 1-4.500 3 2 2.500 1"/><path d="M10.500 8 7.500 10v3"/><path d="m13 14.500 2.500 2.500.500 4"/>',
  music: '<path d="M4 14v-2a8 8 0 0 1 16 0v2"/><rect x="3" y="14" width="4.500" height="6" rx="1.500"/><rect x="16.500" y="14" width="4.500" height="6" rx="1.500"/>',
  pause: '<rect x="6.500" y="5" width="3.500" height="14" rx="1.200"/><rect x="14" y="5" width="3.500" height="14" rx="1.200"/>',
  bench: '<path d="M3 9h18"/><path d="M5 9v10"/><path d="M19 9v10"/><path d="M5 14h14"/><path d="m9 9 2-4h2l2 4"/>',
  watch: '<rect x="3" y="6" width="18" height="12" rx="2.500"/><path d="m10.500 9.500 4 2.500-4 2.500z"/><path d="M8 21h8"/>',
  compass: '<circle cx="12" cy="12" r="9"/><path d="m15.500 8.500-2 5-5 2 2-5z"/>',
  mascot: '<path d="M12 3c4 0 7 3.500 7 9s-3 9-7 9-7-3.500-7-9 3-9 7-9z"/><path d="M9.500 11v.500"/><path d="M14.500 11v.500"/><path d="M10 15c1.200 1 2.800 1 4 0"/>',
  corner: '<path d="M5 5v14h14"/><path d="M19 5 9.500 14.500"/><path d="M9.500 9.500v5h5"/>',
  make: '<path d="M12 3l1.8 5.200L19 10l-5.2 1.800L12 17l-1.8-5.200L5 10l5.2-1.800z"/><path d="M18.5 15.500v4"/><path d="M16.5 17.500h4"/>',
  volume: '<path d="M4 9.500v5h3.500L12 18V6L7.5 9.500z"/><path d="M15.5 9a4 4 0 0 1 0 6"/><path d="M18 6.500a7.5 7.5 0 0 1 0 11"/>',
  // A bell: Remind me.
  bell: '<path d="M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15z"/><path d="M10 20.5a2 2 0 0 0 4 0"/>',
  // A target: Focus.
  focus: '<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="4.5"/><circle cx="12" cy="12" r="1" fill="currentColor"/>',
  // A sun: Today.
  sun: '<circle cx="12" cy="12" r="3.8"/><path d="M12 3v2"/><path d="M12 19v2"/><path d="M3 12h2"/><path d="M19 12h2"/><path d="m5.6 5.6 1.4 1.4"/><path d="m17 17 1.4 1.4"/><path d="m5.6 18.4 1.4-1.4"/><path d="m17 7 1.4-1.4"/>',
  play: '<path d="M8 5.5v13l10.5-6.5z"/>',
  skip: '<path d="M6 5.5v13l9-6.5z"/><path d="M18 5v14"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="2.2"/>',
  ring: '<circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 8 8"/>',
  // Two mascots, one turning into the other: Switch mascot.
  swap: '<path d="M8.5 4c2.8 0 4.5 2.300 4.5 6s-1.700 6-4.500 6S4 13.700 4 10s1.700-6 4.500-6z"/><path d="M15.5 8.3c2.700.400 4.500 2.700 4.500 6.200 0 3.700-1.700 5.500-4.500 5.500-1.800 0-3.200-.800-3.900-2.300"/><path d="M7.200 9.500v.300"/><path d="M9.800 9.500v.300"/>',
  // A clipboard with lines on it.
  clipboard: '<rect x="5.5" y="4" width="13" height="17" rx="2.5"/><path d="M9 4.6v-.8A1.8 1.8 0 0 1 10.8 2h2.4A1.8 1.8 0 0 1 15 3.8v.8"/><path d="M9 11h6"/><path d="M9 15h4"/>',
  camera: '<path d="M3.5 8.5A2.5 2.5 0 0 1 6 6h1.8l1.5-2.2h5.4L16.2 6H18a2.5 2.5 0 0 1 2.5 2.5v8A2.5 2.5 0 0 1 18 19H6a2.5 2.5 0 0 1-2.5-2.5z"/><circle cx="12" cy="12.5" r="3.5"/>',
  // An arrow out of a box: open it in its own app.
  open: '<path d="M14 4h6v6"/><path d="m20 4-8.5 8.5"/><path d="M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4"/>',
  // Six dots: this can be dragged.
  grip: '<circle cx="9" cy="6" r="1.2"/><circle cx="15" cy="6" r="1.2"/><circle cx="9" cy="12" r="1.2"/><circle cx="15" cy="12" r="1.2"/><circle cx="9" cy="18" r="1.2"/><circle cx="15" cy="18" r="1.2"/>',
};

/** An icon as an SVG element. Unknown names give the plain file. */
export function icon(name: string, size = 22): SVGSVGElement {
  const t = document.createElement("template");
  t.innerHTML = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[name] ?? P.file}</svg>`;
  return t.content.firstElementChild as SVGSVGElement;
}
