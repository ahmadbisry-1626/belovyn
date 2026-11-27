export type Art = { url: string; color: string };

const SIZE = 256;

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  r /= 255;
  g /= 255;
  b /= 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return [0, 0, l];

  const s = d / (1 - Math.abs(2 * l - 1));
  let h: number;
  if (max === r) h = ((g - b) / d) % 6;
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  h *= 60;
  if (h < 0) h += 360;
  return [h, s, l];
}

// weighted average that favors vivid, not-too-dark pixels
function dominant(data: Uint8ClampedArray): string {
  let r = 0;
  let g = 0;
  let b = 0;
  let w = 0;

  for (let i = 0; i < data.length; i += 16) {
    // every 4th pixel is plenty
    const R = data[i];
    const G = data[i + 1];
    const B = data[i + 2];
    const max = Math.max(R, G, B);
    const min = Math.min(R, G, B);
    const sat = max ? (max - min) / max : 0;
    const wt = 0.02 + sat * sat * (max / 255);
    r += R * wt;
    g += G * wt;
    b += B * wt;
    w += wt;
  }

  const [h, s] = rgbToHsl(r / w, g / w, b / w);

  // grayscale cover: neutral tint instead of a random hue
  if (s < 0.08) return "hsl(220 10% 62%)";

  const sat = Math.round(Math.min(0.8, Math.max(0.4, s)) * 100);
  return `hsl(${Math.round(h)} ${sat}% 52%)`;
}

/** Downscales the cover and extracts its accent color in one pass. */
export async function processArt(src: string): Promise<Art | null> {
  try {
    const img = new Image();
    img.src = src;
    await img.decode();

    const canvas = document.createElement("canvas");
    canvas.width = SIZE;
    canvas.height = SIZE;
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;

    // center-crop to a square
    const side = Math.min(img.naturalWidth, img.naturalHeight);
    ctx.drawImage(
      img,
      (img.naturalWidth - side) / 2,
      (img.naturalHeight - side) / 2,
      side,
      side,
      0,
      0,
      SIZE,
      SIZE,
    );

    const color = dominant(ctx.getImageData(0, 0, SIZE, SIZE).data);

    const blob = await new Promise<Blob | null>((res) =>
      canvas.toBlob(res, "image/jpeg", 0.88),
    );
    if (!blob) return null;

    return { url: URL.createObjectURL(blob), color };
  } catch {
    return null;
  }
}
