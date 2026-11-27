import { readImage } from "@tauri-apps/plugin-clipboard-manager";

export async function readClipboardImage() {
  try {
    const img = await readImage();
    const { width, height } = await img.size();
    const rgba = await img.rgba();

    const full = new OffscreenCanvas(width, height);
    full
      .getContext("2d")!
      .putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0);

    const scale = Math.min(1, 400 / width);
    const thumb = new OffscreenCanvas(
      Math.round(width * scale),
      Math.round(height * scale)
    );
    thumb.getContext("2d")!.drawImage(full, 0, 0, thumb.width, thumb.height);

    return {
      image: await full.convertToBlob({ type: "image/png" }),
      thumb: await thumb.convertToBlob({ type: "image/jpeg", quality: 0.8 }),
    };
  } catch {
    return null; // no image on the clipboard
  }
}
