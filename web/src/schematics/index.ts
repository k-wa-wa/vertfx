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
  const schematic = product && getSchematic(product.id);
  if (!schematic) return 0;
  const specMap = Object.fromEntries(product.params.map((p) => [p.id, p]));
  return Object.values(getModifiedPartMap(schematic, values, specMap)).filter(Boolean).length;
}
