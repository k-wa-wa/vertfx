import { BackButton, Card, Chip, EmptyState, Grid, ListItem, ListSection, Modal, SearchField } from "@nuage/ui";
import { memo, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Catalog, Product, GraphNode } from "./api";
import { formatIrName, getCabSkin, getGearDisplayName, getGearShelfSubtitle } from "./gearLooks";
import { useT, type NoArgMessageId } from "./i18n/t";
import { ListDetail } from "./ListDetail";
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
  titleId: NoArgMessageId;
  subtitleId: NoArgMessageId;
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

/** 接頭辞で 1 枚にまとめる定義（後で nam: も同じ形で足せる） */
const PRODUCT_GROUPS: GroupRule[] = [
  {
    prefix: "ir:",
    genre: "cab",
    titleId: "gearBrowser.groups.irTitle",
    subtitleId: "gearBrowser.groups.irSubtitle",
    formatName: formatIrName,
  },
];

function groupRuleFor(p: Product): GroupRule | undefined {
  return PRODUCT_GROUPS.find((g) => g.genre === p.genre && p.id.startsWith(g.prefix));
}

/** 各機材の元の描画サイズ（PedalNode / SwitcherNode の CSS と合わせる） */
function previewRawSize(p: Product): { w: number; h: number } {
  if (p.preview_size) return { w: p.preview_size[0], h: p.preview_size[1] };
  if (p.genre === "drive" || p.genre === "space") return { w: 132, h: 200 };
  if (p.genre === "amp") return { w: 204, h: 160 };
  if (p.genre === "cab" && getCabSkin(p) === "marshall") return { w: 176, h: 162 };
  if (p.genre === "cab") return { w: 152, h: 152 };
  return { w: 184, h: 94 };
}

export const GearPreview = memo(function GearPreview({
  node,
  product,
  stageW = 114,
  stageH = 104,
  align = "bottom",
}: {
  product: Product;
  node?: GraphNode;
  stageW?: number;
  stageH?: number;
  align?: "bottom" | "center";
}) {
  // 簡易キャビの棚用寸法は横長だが、演奏表示では正方形の筐体全体を枠に収める。
  const { w, h } = node && product.id === "cab_eq"
    ? { w: 152, h: 152 }
    : previewRawSize(product);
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
          <SwitcherPreview product={product} actual={node} />
        ) : (
          <PedalPreview product={product} actual={node} />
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
    <button type="button" className="gear-tile nui-pressable" onClick={onClick}>
      {countBadge && (
        <Chip tone="accent" className="gear-tile-badge">
          {countBadge}
        </Chip>
      )}
      <GearPreview product={product} stageW={stageW} stageH={stageH} />
      <div className="gear-tile-info">
        <div className="gear-tile-name">{title}</div>
        <div className="gear-tile-sub">{subtitle}</div>
      </div>
    </button>
  );
}

export function GearBrowser({ catalog, linkDirection, onSelect, onClose }: Props) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [activeGroupPrefix, setActiveGroupPrefix] = useState<string | null>(null);
  const searchRef = useRef<HTMLDivElement | null>(null);
  const shelfRef = useRef<HTMLDivElement | null>(null);
  const savedShelfScroll = useRef(0);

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

  useLayoutEffect(() => {
    if (searchRef.current) searchRef.current.scrollTop = 0;
    // 検索を消すと棚が再生成されるため、グループから戻る前にスクロール位置を復元する。
    if (shelfRef.current && activeGroupPrefix) shelfRef.current.scrollTop = savedShelfScroll.current;
  }, [trimmedQuery, activeGroupPrefix]);

  const openGroup = (prefix: string) => {
    savedShelfScroll.current = shelfRef.current!.scrollTop;
    setActiveGroupPrefix(prefix);
  };

  const searchResults = useMemo(() => {
    if (!trimmedQuery) return [];
    return availableProducts.filter((p) => {
      const cleanName = getGearDisplayName(p).toLowerCase();
      return (
        p.name.toLowerCase().includes(trimmedQuery) ||
        cleanName.includes(trimmedQuery) ||
        p.subtitle.toLowerCase().includes(trimmedQuery) ||
        p.id.toLowerCase().includes(trimmedQuery)
      );
    });
  }, [availableProducts, trimmedQuery]);

  const modalTitle =
    activeGroup && !trimmedQuery ? (
      <span className="gear-modal-title">
        <BackButton onClick={() => setActiveGroupPrefix(null)} />
        <span>{t(activeGroup.rule.titleId)}</span>
      </span>
    ) : (
      t("gearBrowser.title")
    );

  return (
    <Modal open size="lg" onClose={onClose} title={modalTitle}>
      <div className="gear-browser-body">
        <div className="gear-browser-search">
          <SearchField
            value={query}
            onChange={setQuery}
            placeholder={t("gearBrowser.searchPlaceholder")}
          />
        </div>

        {trimmedQuery ? (
          <div className="gear-browser-scroll nui-scroll" ref={searchRef}>
            {searchResults.length === 0 ? (
              <EmptyState>{t("gearBrowser.searchEmpty")}</EmptyState>
            ) : (
              <div className="gear-search-wrap">
                <Grid minColWidth={140} gap="sm">
                  {searchResults.map((p) => (
                    <Card
                      key={p.id}
                      interactive
                      padding="sm"
                      className="gear-search-card"
                      onClick={() => onSelect(p.id)}
                    >
                      <GearPreview product={p} />
                      <div className="gear-search-name">{getGearDisplayName(p)}</div>
                      <div className="gear-search-sub">{getGearShelfSubtitle(p)}</div>
                    </Card>
                  ))}
                </Grid>
              </div>
            )}
          </div>
        ) : (
          <ListDetail
            list={
              <div className="gear-browser-scroll nui-scroll" ref={shelfRef}>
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
                          title={t(entry.rule.titleId)}
                          subtitle={t(entry.rule.subtitleId)}
                          countBadge={`${entry.items.length}`}
                          stageW={stageW}
                          stageH={stageH}
                          onClick={() => openGroup(entry.rule.prefix)}
                        />
                      ) : (
                        <ProductTile
                          key={entry.product.id}
                          product={entry.product}
                          title={getGearDisplayName(entry.product)}
                          subtitle={getGearShelfSubtitle(entry.product)}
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
              </div>
            }
            detail={activeGroup ? (
              <div className="gear-browser-scroll nui-scroll">
                <div className="gear-group-wrap">
                  <ListSection className="gear-group-section">
                    {activeGroup.items.map((p) => {
                      const formatted = activeGroup.rule.formatName
                        ? activeGroup.rule.formatName(p.name)
                        : p.name;
                      return (
                        <ListItem
                          key={p.id}
                          start={
                            <div className="gear-group-thumb">
                              <GearPreview product={p} stageW={44} stageH={44} align="center" />
                            </div>
                          }
                          title={formatted}
                          subtitle={formatted !== p.name ? p.name : undefined}
                          onClick={() => onSelect(p.id)}
                        />
                      );
                    })}
                  </ListSection>
                </div>
              </div>
            ) : null}
          />
        )}
      </div>
    </Modal>
  );
}
