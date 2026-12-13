import type { ParamSpec, Product } from "../api";
import { isParamDefault } from "../params";
import { BD2_SCHEMATIC } from "@gear/bd2/schematic";
import { BIGMUFF_SCHEMATIC } from "@gear/bigmuff/schematic";
import { MONICA_SCHEMATIC } from "@gear/monica/schematic";
import { STELLA_SCHEMATIC } from "@gear/stella/schematic";
import type { ProductSchematic } from "./types";

export type {
  ModPartSpec,
  PartProvenance,
  ProductSchematic,
  SchematicLegendItem,
  SchematicProps,
} from "./types";

const SCHEMATICS: Record<string, ProductSchematic> = {
  bd2: BD2_SCHEMATIC,
  bigmuff: BIGMUFF_SCHEMATIC,
  monica: MONICA_SCHEMATIC,
  stella: STELLA_SCHEMATIC,
};

/** 製品 ID に対応する回路図定義を返す（未作成なら undefined）。 */
export function getSchematic(productId: string): ProductSchematic | undefined {
  return SCHEMATICS[productId];
}

/** 回路図上のパーツごとの「純正から変更されているか」を返す。 */
export function getModifiedPartMap(
  schematic: ProductSchematic,
  values: Record<string, number>,
  specMap: Record<string, ParamSpec>,
): Record<string, boolean> {
  const out: Record<string, boolean> = {};
  for (const part of schematic.parts) {
    out[part.id] = part.paramIds.some((id) => {
      const spec = specMap[id];
      return spec !== undefined && !isParamDefault(spec, values[id]);
    });
  }
  return out;
}

/** 純正から変更されたパーツの数を数える。 */
export function countModifiedParts(
  product: Product | undefined,
  values: Record<string, number>,
): number {
  if (!product) return 0;
  const specMap: Record<string, ParamSpec> = {};
  for (const p of product.params) specMap[p.id] = p;

  const schematic = getSchematic(product.id);
  const coveredIds = new Set<string>();
  let count = 0;

  if (schematic) {
    const modMap = getModifiedPartMap(schematic, values, specMap);
    for (const part of schematic.parts) {
      if (modMap[part.id]) count += 1;
      for (const id of part.paramIds) coveredIds.add(id);
    }
  }

  for (const p of product.params) {
    if (p.advanced && !coveredIds.has(p.id) && !isParamDefault(p, values[p.id])) {
      count += 1;
    }
  }
  return count;
}
