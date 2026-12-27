// QR code, ISO 18004, in one size: version 9, level L, up to 230 bytes. Enough for a link with a key.

const SIZE = 53;
const BLOCKS = 2;
const DATA = 116;
const CHECK = 30;

// Arithmetic in GF(256) for the error correction.
const EXP = new Uint8Array(510);
const LOG = new Uint8Array(256);
for (let i = 0, x = 1; i < 255; i++) {
  EXP[i] = EXP[i + 255] = x;
  LOG[x] = i;
  x = (x << 1) ^ (x & 0x80 ? 0x11d : 0);
}
const times = (a, b) => (a && b ? EXP[LOG[a] + LOG[b]] : 0);

let generator = [1];
for (let i = 0; i < CHECK; i++) {
  const next = [...generator, 0];
  generator.forEach((c, k) => (next[k + 1] ^= times(c, EXP[i])));
  generator = next;
}

function check(data) {
  const rest = [...data, ...new Array(CHECK).fill(0)];
  data.forEach((_, i) => {
    const factor = rest[i];
    generator.forEach((c, k) => (rest[i + k] ^= times(c, factor)));
  });
  return rest.slice(data.length);
}

function codewords(text) {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length > BLOCKS * DATA - 2) throw new RangeError("too long for this QR code");
  // Mode 4 (bytes) and the length shift everything by half a byte.
  const nibbles = [4, bytes.length >> 4, bytes.length & 15, ...[...bytes].flatMap((b) => [b >> 4, b & 15]), 0];
  const data = [];
  for (let i = 0; i < nibbles.length; i += 2) data.push((nibbles[i] << 4) | nibbles[i + 1]);
  for (let pad = 0xec; data.length < BLOCKS * DATA; pad ^= 0xec ^ 0x11) data.push(pad);
  const blocks = Array.from({ length: BLOCKS }, (_, i) => data.slice(i * DATA, (i + 1) * DATA));
  const mixed = (parts) => parts[0].flatMap((_, i) => parts.map((p) => p[i]));
  return [...mixed(blocks), ...mixed(blocks.map(check))];
}

/** Rows of modules, true is dark. */
export function qr(text) {
  const m = Array.from({ length: SIZE }, () => new Array(SIZE).fill(null));
  const square = (x, y, r, dark) => {
    for (let dy = -r; dy <= r; dy++)
      for (let dx = -r; dx <= r; dx++)
        if (m[y + dy]?.[x + dx] !== undefined) m[y + dy][x + dx] = dark(Math.max(Math.abs(dx), Math.abs(dy)));
  };
  for (const [x, y] of [[3, 3], [SIZE - 4, 3], [3, SIZE - 4]]) square(x, y, 4, (d) => d !== 2 && d !== 4);
  for (let i = 8; i < SIZE - 8; i++) m[6][i] = m[i][6] = i % 2 === 0;
  for (const [x, y] of [[26, 6], [6, 26], [26, 26], [46, 26], [26, 46], [46, 46]]) square(x, y, 2, (d) => d !== 1);
  // The version, with its own error correction, twice.
  for (let i = 0; i < 18; i++) {
    const [a, b] = [Math.floor(i / 3), SIZE - 11 + (i % 3)];
    m[a][b] = m[b][a] = ((0x09a99 >> i) & 1) === 1;
  }

  // Level L with mask 0, which is (x + y) % 2, and its own error correction.
  const format = 0b111011111000100;
  for (let i = 0; i < 15; i++) {
    const bit = ((format >> i) & 1) === 1;
    m[i < 6 ? i : i < 8 ? i + 1 : SIZE - 15 + i][8] = bit;
    m[8][i < 8 ? SIZE - 1 - i : i < 9 ? 7 : 14 - i] = bit;
  }
  m[SIZE - 8][8] = true;

  // Two columns at a time from the right, up and down in turns, around the timing column.
  const bits = codewords(text).flatMap((w) => Array.from({ length: 8 }, (_, i) => (w >> (7 - i)) & 1));
  let next = 0;
  let up = true;
  for (let right = SIZE - 1; right > 0; right -= 2) {
    if (right === 6) right--;
    for (let i = 0; i < SIZE; i++) {
      const y = up ? SIZE - 1 - i : i;
      for (const x of [right, right - 1])
        if (m[y][x] === null) m[y][x] = ((bits[next++] ?? 0) ^ ((x + y) % 2 === 0 ? 1 : 0)) === 1;
    }
    up = !up;
  }
  return m;
}
