import type { ComponentType } from "react";
import type { ParamSpec, Preset } from "../api";

/** 回路上の要素の出どころ区分（表示専用の根拠色分けに使う） */
export type PartProvenance = "rat" | "inferred" | "photo";

export interface SchematicLegendItem {
  provenance: PartProvenance;
  label: string;
}

/** 回路図上で交換・調整または解説表示できるパーツ・段の定義 */
export interface ModPartSpec {
  id: string;
  /** 回路図上の部品番号（例: "C15", "D1〜D4", "U1"） */
  ref: string;
  /** 部品の短い役割名 */
  title: string;
  /** 役割の解説一言 */
  description: string;
  /** 根拠（推定か・何で確かめたか） */
  basis?: string;
  /** 出どころ区分 */
  provenance?: PartProvenance;
  /** このパーツが操作する ParamSpec.id の組 */
  paramIds: string[];
}

export interface SchematicProps {
  selectedPartId: string | null;
  onSelectPart: (partId: string) => void;
  modifiedParts: Record<string, boolean>;
  values: Record<string, number>;
  specMap: Record<string, ParamSpec>;
  presets: Preset[];
}

export interface ProductSchematic {
  parts: ModPartSpec[];
  Diagram: ComponentType<SchematicProps>;
  /** 表示専用（値の変更不可）の回路図か */
  readOnly?: boolean;
  /** 出どころ別の凡例（指定時は表示専用モードで色分け凡例を出す） */
  legend?: SchematicLegendItem[];
  /** 未選択時の案内文（省略時は部品番号の一覧から作る） */
  hint?: string;
}
