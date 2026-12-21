// HEIC and HEIF pictures. Most webviews can't decode them, so libheif (WebAssembly, loaded the first time one opens)
// decodes the first image and it is shown as a PNG.

import { bytesOf } from "./PdfView";

interface HeifImage {
  get_width(): number;
  get_height(): number;
  display(target: ImageData, done: (data: ImageData | null) => void): void;
}
interface Libheif {
  HeifDecoder: new () => { decode(data: Uint8Array): HeifImage[] };
}

let loading: Promise<Libheif> | undefined;
function loadLibheif(): Promise<Libheif> {
  // The bundle carries its WebAssembly inside, so nothing else is fetched.
  loading ??= import("libheif-js/libheif-wasm/libheif-bundle.mjs").then(
    async (m) => (await m.default()) as Libheif,
    (e) => {
      loading = undefined;
      throw e;
    },
  );
  return loading;
}

export const isHeif = (src: string) => /^data:image\/hei[cf][;,]/.test(src);

/// A PNG `data:` URL of the first picture in a HEIC or HEIF `data:` URL.
export async function heifToPng(src: string): Promise<string> {
  const libheif = await loadLibheif();
  const images = new libheif.HeifDecoder().decode(bytesOf(src));
  const image = images[0];
  if (!image) throw new Error("no image");
  const width = image.get_width();
  const height = image.get_height();
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no canvas");
  const target = ctx.createImageData(width, height);
  const data = await new Promise<ImageData>((resolve, reject) =>
    image.display(target, (d) => (d ? resolve(d) : reject(new Error("decode failed")))),
  );
  ctx.putImageData(data, 0, 0);
  return canvas.toDataURL("image/png");
}
