import type { Catalog, Product } from "../api";
import rawCatalog from "../stories/catalog.generated.json";

export const BUNDLED_CATALOG: Catalog = rawCatalog as Catalog;

/** ローカルの .nam ファイルに依存するため、見本帳ではサンプル 2 件（Fender 風外観と既定外観）を補完する。 */
export const DEMO_FENDER_NAM_PRODUCT: Product = {
  id: "nam:Demo Fender",
  genre: "amp",
  name: "Fender Twin Reverb",
  subtitle: "NAM（WaveNet）",
  params: [
    {
      id: "input_db",
      label: "INPUT",
      unit: "dB",
      min: -24,
      max: 24,
      default: 0,
      scale: "linear",
      display: "db",
      advanced: false,
    },
    {
      id: "output_db",
      label: "OUTPUT",
      unit: "dB",
      min: -24,
      max: 24,
      default: 0,
      scale: "linear",
      display: "db",
      advanced: false,
    },
    {
      id: "channel",
      label: "CHANNEL",
      unit: "",
      min: 0,
      max: 1,
      default: 0,
      scale: "linear",
      display: "switch",
      advanced: false,
      ends: ["CLEAN", "LEAD"],
    },
  ],
  presets: [],
};

export const DEMO_NAM_PRODUCT: Product = {
  id: "nam:Demo Amp",
  genre: "amp",
  name: "Demo Amp",
  subtitle: "NAM（WaveNet）",
  params: DEMO_FENDER_NAM_PRODUCT.params.filter((p) => p.id !== "channel"),
  presets: [],
};

/** TONE3000 ZIP からまとめた NAM パックの見本 */
export const DEMO_NAM_PACK_PRODUCT: Product = {
  id: "nampack:demo-twin-pack",
  genre: "amp",
  name: "Fender Twin Pack",
  subtitle: "NAM パック（5 ファイル）",
  params: [
    ...DEMO_NAM_PRODUCT.params,
    {
      id: "variant",
      label: "MODEL",
      unit: "",
      min: 0,
      max: 127,
      default: 0,
      scale: "linear",
      display: "value",
      advanced: true,
    },
  ],
  presets: [],
  variants: [
    "Twin_Vol2_B5_M5_T5.nam",
    "Twin_Vol4_B5_M6_T6.nam",
    "Twin_Vol6_B4_M6_T7_Bright.nam",
    "Twin_Vol8_B3_M7_T6.nam",
    "Twin_Vol10_Full_Drive_Extremely_Long_Capture_Name.nam",
  ],
};

/** 同梱 IR はすべて Marshall 風外観になるため、既定のキャビ外観（1 発スピーカー）も見本帳で補完する。 */
export const DEMO_CAB_PRODUCT: Product = {
  id: "ir:Demo 1x12",
  genre: "cab",
  name: "Demo 1x12",
  subtitle: "IR",
  params: [],
  presets: [],
};

export const STORYBOOK_CATALOG: Catalog = {
  genres: BUNDLED_CATALOG.genres,
  products: (() => {
    const out: Product[] = [];
    let insertedNam = false;
    let insertedCab = false;
    for (const p of BUNDLED_CATALOG.products) {
      if (!insertedNam && p.genre === "cab") {
        out.push(DEMO_FENDER_NAM_PRODUCT, DEMO_NAM_PRODUCT, DEMO_NAM_PACK_PRODUCT);
        insertedNam = true;
      }
      if (!insertedCab && insertedNam && p.genre !== "cab") {
        out.push(DEMO_CAB_PRODUCT);
        insertedCab = true;
      }
      out.push(p);
    }
    if (!insertedNam) {
      out.push(DEMO_FENDER_NAM_PRODUCT, DEMO_NAM_PRODUCT, DEMO_NAM_PACK_PRODUCT);
    }
    if (!insertedCab) {
      out.push(DEMO_CAB_PRODUCT);
    }
    return out;
  })(),
};

export function findProduct(kind: string, catalog: Catalog = STORYBOOK_CATALOG): Product | undefined {
  return catalog.products.find((p) => p.id === kind);
}

export function defaultParamsFor(kind: string, catalog: Catalog = STORYBOOK_CATALOG): Record<string, number> {
  const product = findProduct(kind, catalog);
  if (!product) return {};
  const params: Record<string, number> = {};
  for (const p of product.params) {
    params[p.id] = p.default;
  }
  return params;
}
