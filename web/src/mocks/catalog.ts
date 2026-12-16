import type { Catalog, Product } from "../api";
import rawCatalog from "../stories/catalog.generated.json";

export const BUNDLED_CATALOG: Catalog = rawCatalog as Catalog;

/** ローカルの .nam ファイルに依存するため、見本帳ではサンプル 1 件を補完する。 */
export const DEMO_NAM_PRODUCT: Product = {
  id: "nam:Demo Amp",
  genre: "amp",
  name: "Demo Amp",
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
  ],
  presets: [],
};

export const STORYBOOK_CATALOG: Catalog = {
  genres: BUNDLED_CATALOG.genres,
  products: (() => {
    const out: Product[] = [];
    let inserted = false;
    for (const p of BUNDLED_CATALOG.products) {
      if (!inserted && p.genre === "cab") {
        out.push(DEMO_NAM_PRODUCT);
        inserted = true;
      }
      out.push(p);
    }
    if (!inserted) {
      out.push(DEMO_NAM_PRODUCT);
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
