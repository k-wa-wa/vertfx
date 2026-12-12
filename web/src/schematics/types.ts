import type { ComponentType } from "react";
import type { ParamSpec, Preset } from "../api";

/** 回路図上で交換・調整できるパーツの定義 */
export interface ModPartSpec {
  id: string;
  /** 回路図上の部品番号（例: "C15", "D1〜D4", "J2〜J5"） */
  ref: string;
  /** 部品の短い役割名 */
  title: string;
  /** 役割の解説一言 */
  description: string;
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
}
