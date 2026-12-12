import { memo, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Catalog, Product } from "./api";
import { PedalPreview } from "./PedalNode";
import { SwitcherPreview } from "./SwitcherNode";

interface Props {
  catalog: Catalog;
  /** 端子から引いて開いたときの向き（合わない入出力の箱を隠す） */
  linkDirection?: "from_source" | "from_target";
  onSelect: (kind: string) => void;
  onClose: () => void;
}

interface GroupRule {
  prefix: string;
  genre: string;
  title: string;
  subtitle: string;
  formatName?: (name: string) => string;
}

const GENRE_RANK: Record<string, number> = {
  drive: 0,
  amp: 1,
  cab: 2,
  space: 3,
  routing: 4,
  io: 999,
};

const FLOOR_CORNER_GENRES = new Set(["amp", "cab"]);

/** 頭の番号（例: 01-）を取り、- を空白にして読みやすくする */
function formatIrName(name: string): string {
  return name.replace(/^\d+[-_]+/, "").replace(/-/g, " ").trim() || name;
}

/** 接頭辞で 1 枚にまとめる定義（後で nam: も同じ形で足せる） */
const PRODUCT_GROUPS: GroupRule[] = [
  {
    prefix: "ir:",
    genre: "cab",
    title: "IR キャビ",
    subtitle: "キャビネットの響き",
    formatName: formatIrName,
  },
];

function groupRuleFor(p: Product): GroupRule | undefined {
  return PRODUCT_GROUPS.find((g) => g.genre === p.genre && p.id.startsWith(g.prefix));
}

function displayTitleForProduct(p: Product): string {
  if (p.id.startsWith("ir:")) return formatIrName(p.name);
  return p.name;
}

function displaySubForProduct(p: Product): string {
  if (p.id.startsWith("ir:")) return p.name;
  return p.subtitle;
}

/** 各機材の元の描画サイズ（PedalNode / SwitcherNode の CSS と合わせる） */
function previewRawSize(p: Product): { w: number; h: number } {
  if (p.id === "switcher") return { w: 380, h: 196 };
  if (p.id === "janray") return { w: 132, h: 236 };
  if (
    p.id === "acbooster" ||
    p.id === "rcbooster" ||
    p.id === "bbpreamp" ||
    p.id === "stella"
  ) {
    return { w: 132, h: 224 };
  }
  if (p.genre === "drive" || p.genre === "space") return { w: 132, h: 200 };
  if (p.genre === "amp") return { w: 204, h: 152 };
  if (p.genre === "cab" && p.id !== "cab_eq") return { w: 152, h: 152 };
  return { w: 184, h: 94 };
}

const GearPreview = memo(function GearPreview({
  product,
  stageW = 114,
  stageH = 104,
  align = "bottom",
}: {
  product: Product;
  stageW?: number;
  stageH?: number;
  align?: "bottom" | "center";
}) {
  const { w, h } = previewRawSize(product);
  const scale = Math.min(stageW / w, stageH / h);
  const scalerStyle =
    align === "bottom"
      ? {
          top: "auto",
          bottom: 2,
          transformOrigin: "center bottom",
          transform: `translate(-50%, 0) scale(${scale})`,
        }
      : {
          transform: `translate(-50%, -50%) scale(${scale})`,
        };
  return (
    <div className="gear-preview-stage" aria-hidden="true">
      <div className="gear-preview-scaler" style={scalerStyle}>
        {product.id === "switcher" ? (
          <SwitcherPreview product={product} />
        ) : (
          <PedalPreview product={product} />
        )}
      </div>
    </div>
  );
});

type ShelfEntry =
  | { kind: "product"; product: Product }
  | { kind: "group"; rule: GroupRule; items: Product[] };

function ProductTile({
  product,
  title,
  subtitle,
  countBadge,
  stageW,
  stageH,
  onClick,
}: {
  product: Product;
  title: string;
  subtitle: string;
  countBadge?: string;
  stageW?: number;
  stageH?: number;
  onClick: () => void;
}) {
  return (
    <button type="button" className="gear-tile" onClick={onClick}>
      {countBadge && <span className="gear-tile-badge">{countBadge}</span>}
      <GearPreview product={product} stageW={stageW} stageH={stageH} />
      <div className="gear-tile-info">
        <div className="gear-tile-name">{title}</div>
        <div className="gear-tile-sub">{subtitle}</div>
      </div>
    </button>
  );
}

export function GearBrowser({ catalog, linkDirection, onSelect, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [activeGroupPrefix, setActiveGroupPrefix] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const savedShelfScrollRef = useRef(0);
  const prevViewRef = useRef<"shelf" | "group" | "search">("shelf");

  const availableProducts = useMemo(() => {
    return catalog.products.filter((p) => {
      if (linkDirection === "from_source" && p.id === "input") return false;
      if (linkDirection === "from_target" && p.id === "output") return false;
      return true;
    });
  }, [catalog.products, linkDirection]);

  const orderedGenres = useMemo(() => {
    const known = new Map<string, string>();
    const list: Array<{ id: string; name: string; index: number }> = [];
    catalog.genres.forEach((g, index) => {
      known.set(g.id, g.name);
      list.push({ id: g.id, name: g.name, index });
    });
    for (const p of availableProducts) {
      if (!known.has(p.genre)) {
        known.set(p.genre, p.genre);
        list.push({ id: p.genre, name: p.genre, index: list.length });
      }
    }
    return list.sort((a, b) => {
      const ra = GENRE_RANK[a.id] ?? 100;
      const rb = GENRE_RANK[b.id] ?? 100;
      return ra !== rb ? ra - rb : a.index - b.index;
    });
  }, [availableProducts, catalog.genres]);

  const shelves = useMemo(() => {
    const out: Array<{ id: string; title: string; entries: ShelfEntry[] }> = [];
    for (const g of orderedGenres) {
      const inGenre = availableProducts.filter((p) => p.genre === g.id);
      if (inGenre.length === 0) continue;

      const entries: ShelfEntry[] = [];
      const seenGroups = new Map<string, { rule: GroupRule; items: Product[] }>();
      for (const p of inGenre) {
        const rule = groupRuleFor(p);
        if (rule) {
          let grp = seenGroups.get(rule.prefix);
          if (!grp) {
            grp = { rule, items: [] };
            seenGroups.set(rule.prefix, grp);
            entries.push({ kind: "group", rule, items: grp.items });
          }
          grp.items.push(p);
        } else {
          entries.push({ kind: "product", product: p });
        }
      }
      out.push({ id: g.id, title: g.name, entries });
    }
    return out;
  }, [availableProducts, orderedGenres]);

  const activeGroup = useMemo(() => {
    if (!activeGroupPrefix) return null;
    const rule = PRODUCT_GROUPS.find((g) => g.prefix === activeGroupPrefix);
    if (!rule) return null;
    const items = availableProducts.filter(
      (p) => p.genre === rule.genre && p.id.startsWith(rule.prefix),
    );
    if (items.length === 0) return null;
    return { rule, items };
  }, [activeGroupPrefix, availableProducts]);

  const trimmedQuery = query.trim().toLowerCase();
  const currentView: "shelf" | "group" | "search" = trimmedQuery
    ? "search"
    : activeGroup
      ? "group"
      : "shelf";

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (currentView === "search") {
      el.scrollTop = 0;
    } else if (currentView === "group" && prevViewRef.current !== "group") {
      el.scrollTop = 0;
    } else if (currentView === "shelf" && prevViewRef.current === "group") {
      el.scrollTop = savedShelfScrollRef.current;
    } else if (currentView === "shelf" && prevViewRef.current === "search") {
      el.scrollTop = 0;
    }
    prevViewRef.current = currentView;
  }, [currentView, trimmedQuery]);

  const openGroup = (prefix: string) => {
    savedShelfScrollRef.current = scrollRef.current?.scrollTop ?? 0;
    setActiveGroupPrefix(prefix);
  };

  const searchResults = useMemo(() => {
    if (!trimmedQuery) return [];
    return availableProducts.filter((p) => {
      const cleanName = displayTitleForProduct(p).toLowerCase();
      return (
        p.name.toLowerCase().includes(trimmedQuery) ||
        cleanName.includes(trimmedQuery) ||
        p.subtitle.toLowerCase().includes(trimmedQuery) ||
        p.id.toLowerCase().includes(trimmedQuery)
      );
    });
  }, [availableProducts, trimmedQuery]);

  return (
    <div className="browser-backdrop" onClick={onClose}>
      <div
        className="browser-sheet"
        role="dialog"
        aria-modal="true"
        aria-label="機材を追加"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="browser-head">
          <div className="browser-title-row">
            <div className="browser-title-left">
              {activeGroup && !trimmedQuery && (
                <button
                  type="button"
                  className="browser-back"
                  onClick={() => setActiveGroupPrefix(null)}
                >
                  ← 戻る
                </button>
              )}
              <h2>{activeGroup && !trimmedQuery ? activeGroup.rule.title : "機材を追加"}</h2>
            </div>
            <button type="button" className="icon-close" onClick={onClose} aria-label="閉じる">
              ✕
            </button>
          </div>
          <div className="browser-search-wrap">
            <input
              type="search"
              className="browser-search"
              placeholder="名前や種類で検索…"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
        </div>

        <div className="browser-scroll" ref={scrollRef}>
          {trimmedQuery ? (
            searchResults.length === 0 ? (
              <div className="browser-empty">一致する機材がない。</div>
            ) : (
              <div className="browser-search-grid">
                {searchResults.map((p) => (
                  <ProductTile
                    key={p.id}
                    product={p}
                    title={displayTitleForProduct(p)}
                    subtitle={displaySubForProduct(p)}
                    onClick={() => onSelect(p.id)}
                  />
                ))}
              </div>
            )
          ) : activeGroup ? (
            <div className="gear-group-list">
              {activeGroup.items.map((p) => {
                const formatted = activeGroup.rule.formatName
                  ? activeGroup.rule.formatName(p.name)
                  : p.name;
                return (
                  <button
                    key={p.id}
                    type="button"
                    className="gear-group-row"
                    onClick={() => onSelect(p.id)}
                  >
                    <div className="gear-group-thumb">
                      <GearPreview product={p} stageW={44} stageH={44} align="center" />
                    </div>
                    <div className="gear-group-text">
                      <div className="gear-group-name">{formatted}</div>
                      {formatted !== p.name && (
                        <div className="gear-group-raw">{p.name}</div>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>
          ) : (
            <div className="browser-shelves">
              {shelves.map((shelf) => {
                const isFloorCorner = FLOOR_CORNER_GENRES.has(shelf.id);
                const stageW = isFloorCorner ? 148 : 114;
                const stageH = isFloorCorner ? 126 : 104;
                const items = shelf.entries.map((entry) =>
                  entry.kind === "group" ? (
                    <ProductTile
                      key={`group-${entry.rule.prefix}`}
                      product={entry.items[0]}
                      title={entry.rule.title}
                      subtitle={entry.rule.subtitle}
                      countBadge={`${entry.items.length}`}
                      stageW={stageW}
                      stageH={stageH}
                      onClick={() => openGroup(entry.rule.prefix)}
                    />
                  ) : (
                    <ProductTile
                      key={entry.product.id}
                      product={entry.product}
                      title={entry.product.name}
                      subtitle={entry.product.subtitle}
                      stageW={stageW}
                      stageH={stageH}
                      onClick={() => onSelect(entry.product.id)}
                    />
                  ),
                );

                if (isFloorCorner) {
                  return (
                    <section
                      key={shelf.id}
                      className="gear-floor-corner"
                      aria-label={shelf.title}
                    >
                      <div className="gear-floor-wall">
                        <div className="gear-showcase-sign">
                          <h3 className="gear-showcase-title">{shelf.title}</h3>
                        </div>
                      </div>
                      <div className="gear-floor-stage">
                        <div className="gear-shelf-row is-floor">{items}</div>
                      </div>
                    </section>
                  );
                }

                return (
                  <section key={shelf.id} className="gear-showcase" aria-label={shelf.title}>
                    <div className="gear-showcase-sign">
                      <h3 className="gear-showcase-title">{shelf.title}</h3>
                    </div>
                    <div className="gear-showcase-case">
                      <div className="gear-showcase-plank" aria-hidden="true" />
                      <div className="gear-shelf-row">{items}</div>
                      <div className="gear-showcase-glass" aria-hidden="true" />
                    </div>
                  </section>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
