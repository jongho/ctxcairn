/// <reference types="vite/client" />

/** Product version from package.json, set at build time (vite.config.ts). */
declare const __APP_VERSION__: string;

/** libheif's browser bundle, with its WebAssembly inside. It has no type declarations of its own. */
declare module "libheif-js/libheif-wasm/libheif-bundle.mjs" {
  const factory: () => unknown;
  export default factory;
}
