"use client";

import { ChevronRight } from "lucide-react";
import type { CSSProperties, ReactNode, Ref } from "react";
import "./ui.css";

/** 並べ替えの一覧（SortableList）が行に渡すもの */
export interface SortableRowProps {
  rowRef: Ref<HTMLDivElement>;
  style?: CSSProperties;
  sorting: boolean;
  lifted: boolean;
  /** 左に置く「≡」 */
  handle: ReactNode;
}

interface ListActionItemProps {
  title?: ReactNode;
  subtitle?: ReactNode;
  start?: ReactNode;
  end?: ReactNode;
  /** 右端に「>」を出す (押すと別の画面へ移る項目) */
  chevron?: boolean;
  onClick?: () => void;
  selected?: boolean;
  /** 行の右に並べる、行とは別に押せるボタン */
  actions?: ReactNode;
  /** SortableList の中で使うときに渡す */
  sortable?: SortableRowProps;
}

/**
 * ListSection の 1 行で、右に操作のボタン（編集・外すなど）を持てるもの。
 * ListItem の end は行のボタンの中にあり、別のボタンを置けないので分けた。
 * 見た目は ListItem と同じクラスを使う（@nuage/ui に ListItem の actions として取り込む予定）
 */
export function ListActionItem({
  title,
  subtitle,
  start,
  end,
  chevron,
  onClick,
  selected,
  actions,
  sortable,
}: ListActionItemProps) {
  const inner = (
    <>
      {start ? <span className="nui-list-item-start">{start}</span> : null}
      <span className="nui-list-item-body">
        <span className="nui-list-item-title">{title}</span>
        {subtitle ? <span className="nui-list-item-subtitle">{subtitle}</span> : null}
      </span>
      {end ? <span className="nui-list-item-end">{end}</span> : null}
      {chevron ? (
        <ChevronRight className="nui-list-item-chevron" size={16} aria-hidden="true" />
      ) : null}
    </>
  );
  const itemProps = {
    className: `nui-list-item ${onClick ? "nui-pressable" : ""}`.trim(),
    "data-selected": selected ? "true" : "false",
  };
  return (
    <div
      ref={sortable?.rowRef}
      className="nui-list-row"
      role="listitem"
      data-split="true"
      data-sorting={sortable?.sorting ? "true" : undefined}
      data-lifted={sortable?.lifted ? "true" : undefined}
      style={sortable?.style}
    >
      {sortable?.handle}
      {onClick ? (
        <button type="button" onClick={onClick} aria-pressed={selected} {...itemProps}>
          {inner}
        </button>
      ) : (
        <div {...itemProps}>{inner}</div>
      )}
      {actions ? <div className="nui-list-item-actions">{actions}</div> : null}
    </div>
  );
}
