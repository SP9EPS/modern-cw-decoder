// The looks of the waterfall of the page (T39.22): the same table as crates/cw-app/src/waterfall_look.rs (the ten looks of
// the design mockup; `classic` is the default, T39.27), the animation presets and the scale of a look.
// The test tools/web/test-waterfall-looks.mjs reads the Rust table and checks that both editions hold the same colours.

/**
 * All looks in the order of the settings: `id`, the colour stops (dark end first, evenly spaced), `kind` (`pixel` or
 * `ridge`), `crt` (scanlines and vignette), `light` (dark ink on a light ground).
 * The first one is the default look.
 */
export const LOOKS = [
  { id: 'classic', stops: [[0x02, 0x03, 0x0f], [0x0a, 0x1a, 0x6e], [0x1e, 0x6f, 0xd0], [0x20, 0xc9, 0xe0], [0xf2, 0xe4, 0x6b], [0xff, 0xb3, 0x47]], kind: 'pixel', crt: false, light: false },
  { id: 'ice', stops: [[0x04, 0x0a, 0x16], [0x0b, 0x2a, 0x55], [0x1c, 0x6a, 0xa8], [0x5e, 0xc8, 0xe8], [0xd6, 0xf4, 0xff]], kind: 'pixel', crt: false, light: false },
  { id: 'magma', stops: [[0x05, 0x00, 0x0a], [0x3b, 0x0f, 0x70], [0x8c, 0x29, 0x81], [0xde, 0x49, 0x68], [0xfe, 0x9f, 0x6d], [0xff, 0xd9, 0xa8]], kind: 'pixel', crt: false, light: false },
  { id: 'neon', stops: [[0x07, 0x03, 0x1a], [0x2b, 0x0a, 0x5e], [0xb0, 0x17, 0x9c], [0xff, 0x3d, 0x9a], [0x3d, 0xf2, 0xff]], kind: 'pixel', crt: false, light: false },
  { id: 'amber', stops: [[0x0a, 0x06, 0x00], [0x3d, 0x22, 0x00], [0xa3, 0x5c, 0x00], [0xff, 0xb0, 0x00], [0xff, 0xe3, 0xa3]], kind: 'pixel', crt: true, light: false },
  { id: 'phosphor', stops: [[0x00, 0x0a, 0x02], [0x00, 0x3d, 0x12], [0x0a, 0x9a, 0x3a], [0x39, 0xff, 0x7a], [0xd6, 0xff, 0xe3]], kind: 'pixel', crt: true, light: false },
  { id: 'viridis', stops: [[0x44, 0x01, 0x54], [0x3b, 0x52, 0x8b], [0x21, 0x91, 0x8c], [0x5e, 0xc9, 0x62], [0xfd, 0xe7, 0x25]], kind: 'pixel', crt: false, light: false },
  { id: 'aurora', stops: [[0x04, 0x10, 0x1a], [0x0b, 0x3b, 0x4a], [0x12, 0x80, 0x6e], [0x3d, 0xdc, 0x97], [0xa0, 0x7b, 0xff], [0xf0, 0xb8, 0xff]], kind: 'pixel', crt: false, light: false },
  { id: 'paper', stops: [[0xf5, 0xf2, 0xea], [0xcf, 0xd8, 0xe3], [0x6f, 0x9b, 0xd1], [0x2a, 0x5f, 0xb0], [0x12, 0x23, 0x4a]], kind: 'pixel', crt: false, light: true },
  { id: 'ridges', stops: [[0x0b, 0x0f, 0x14], [0x1b, 0x3a, 0x52], [0x2f, 0x86, 0xb5], [0x5d, 0xe0, 0xe6], [0xff, 0xd3, 0x7a]], kind: 'ridge', crt: false, light: false },
];

/** The animation presets (T39.22): the values of `Preset::animation` in waterfall_look.rs. */
export const PRESETS = {
  calm: { smoothScroll: true, smoothImage: true, fade: 20, bloom: false, edge: false, labels: true },
  live: { smoothScroll: true, smoothImage: true, fade: 50, bloom: true, edge: true, labels: true },
  crt: { smoothScroll: false, smoothImage: false, fade: 80, bloom: true, edge: false, labels: true },
};

/** The look with this id; an unknown id (and the old `default`) is the default look, `classic`. */
export function lookOf(id) {
  return LOOKS.find((l) => l.id === id) || LOOKS[0];
}

/** The 256-entry colour scale of the stops, as `Uint8Array(768)` (as `lut_of`): level `i / 255` interpolated, rounded. */
export function lutOf(stops) {
  const out = new Uint8Array(256 * 3);
  const n = stops.length - 1;
  for (let i = 0; i < 256; i++) {
    const p = (i / 255) * n;
    const k = Math.min(n - 1, Math.floor(p));
    const f = p - k;
    for (let c = 0; c < 3; c++) {
      out[i * 3 + c] = Math.round(stops[k][c] + (stops[k + 1][c] - stops[k][c]) * f);
    }
  }
  return out;
}

/**
 * The style of a picture: the scale of the look, the colour the rows fade to, the fade (`fadePct` percent of the mockup's
 * 0.85 at most) and the look's extras (as `Style::of` in waterfall_look.rs).
 */
export function styleOf(id, fadePct = 0) {
  const look = lookOf(id);
  return {
    id: look.id,
    lut: lutOf(look.stops),
    bg: look.stops[0],
    fade: (Math.min(100, Math.max(0, Number(fadePct) || 0)) / 100) * 0.85,
    kind: look.kind,
    crt: look.crt,
    light: look.light,
  };
}

/** The style of the default look (`classic`) without fade. */
export const DEFAULT_STYLE = styleOf('classic', 0);
