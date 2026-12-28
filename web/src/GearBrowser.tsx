import { Alert, Button, Card, EmptyState, Grid, Modal, SearchField, useToast } from "@nuage/ui";
import { Upload } from "lucide-react";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type ChangeEvent } from "react";
import {
  formatApiError,
  MAX_NAM_PACK_ZIP_BYTES,
  uploadNamPack,
  type Catalog,
  type Product,
  type SkippedNam,
  type UploadNamPackResult,
} from "./api";
import { getCabSkin, getGearDisplayName, getGearShelfSubtitle } from "./gearLooks";
import { useT } from "./i18n/t";
import { LooperPreview } from "./LooperNode";
import { PedalPreview } from "./PedalNode";
import { SwitcherPreview } from "./SwitcherNode";

interface Props {
  catalog: Catalog;
  /** 端子から引いて開いたときの向き（合わない入出力の箱を隠す） */
  linkDirection?: "from_source" | "from_target";
  onSelect: (kind: string) => void;
  onClose: () => void;
  /** Storybook やテストでアップロード処理を差し替えるための口 */
  onUploadPack?: (file: File) => Promise<UploadNamPackResult>;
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

/** 各機材の元の描画サイズ（PedalNode / SwitcherNode の CSS と合わせる） */
function previewRawSize(p: Product): { w: number; h: number } {
  if (p.preview_size) return { w: p.preview_size[0], h: p.preview_size[1] };
  if (p.genre === "drive" || p.genre === "space") return { w: 132, h: 200 };
  if (p.genre === "amp") return { w: 204, h: 152 };
  if (p.genre === "cab" && getCabSkin(p) === "marshall") return { w: 176, h: 162 };
  if (p.genre === "cab") return { w: 152, h: 152 };
  return { w: 184, h: 94 };
}

export const GearPreview = memo(function GearPreview({
  product,
  stageW = 114,
  stageH = 104,
}: {
  product: Product;
  stageW?: number;
  stageH?: number;
}) {
  const { w, h } = previewRawSize(product);
  const scale = Math.min(stageW / w, stageH / h);
  const scalerStyle = {
    top: "auto",
    bottom: 2,
    transformOrigin: "center bottom",
    transform: `translate(-50%, 0) scale(${scale})`,
  };
  return (
    <div className="gear-preview-stage" aria-hidden="true">
      <div className="gear-preview-scaler" style={scalerStyle}>
        {product.id === "switcher" ? (
          <SwitcherPreview product={product} />
        ) : product.id === "looper" ? (
          <LooperPreview product={product} />
        ) : (
          <PedalPreview product={product} />
        )}
      </div>
    </div>
  );
});

function ProductTile({
  product,
  title,
  subtitle,
  stageW,
  stageH,
  onClick,
}: {
  product: Product;
  title: string;
  subtitle: string;
  stageW?: number;
  stageH?: number;
  onClick: () => void;
}) {
  return (
    <button type="button" className="gear-tile nui-pressable" onClick={onClick}>
      <GearPreview product={product} stageW={stageW} stageH={stageH} />
      <div className={product.genre === "amp" ? "gear-tile-info is-nam" : "gear-tile-info"}>
        <div className="gear-tile-name">{title}</div>
        {subtitle && <div className="gear-tile-sub">{subtitle}</div>}
      </div>
    </button>
  );
}

export function GearBrowser({
  catalog,
  linkDirection,
  onSelect,
  onClose,
  onUploadPack = uploadNamPack,
}: Props) {
  const t = useT();
  const toast = useToast();
  const [query, setQuery] = useState("");
  const [uploading, setUploading] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [uploadSkipped, setUploadSkipped] = useState<SkippedNam[]>([]);
  const mountedRef = useRef(true);
  const searchRef = useRef<HTMLDivElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const handleUploadChange = async (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file || uploading) return;
    setUploadError(null);
    setUploadSkipped([]);
    if (file.size > MAX_NAM_PACK_ZIP_BYTES) {
      setUploadError(t("gearBrowser.upload.tooLargeErrorText"));
      return;
    }
    setUploading(true);
    try {
      const res = await onUploadPack(file);
      const skipped = res.skipped ?? [];
      if (mountedRef.current) {
        setQuery("");
        if (skipped.length > 0) {
          setUploadSkipped(skipped);
        }
      }
      if (skipped.length > 0) {
        toast(
          t("gearBrowser.upload.skippedSuccessToast", {
            name: res.pack.name,
            count: String(res.pack.variant_count),
            skipped: String(skipped.length),
          }),
          "warn",
        );
      } else {
        toast(
          t("gearBrowser.upload.successToast", {
            name: res.pack.name,
            count: String(res.pack.variant_count),
          }),
          "success",
        );
      }
    } catch (err) {
      const msg = formatApiError(err);
      if (mountedRef.current) {
        setUploadError(msg);
      } else {
        toast(msg, "warn");
      }
    } finally {
      if (mountedRef.current) {
        setUploading(false);
      }
    }
  };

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
    const out: Array<{ id: string; title: string; products: Product[] }> = [];
    for (const g of orderedGenres) {
      const products = availableProducts.filter((p) => p.genre === g.id);
      if (products.length === 0 && g.id !== "amp") continue;
      out.push({ id: g.id, title: g.name, products });
    }
    return out;
  }, [availableProducts, orderedGenres]);

  const trimmedQuery = query.trim().toLowerCase();

  useLayoutEffect(() => {
    if (searchRef.current) searchRef.current.scrollTop = 0;
  }, [trimmedQuery]);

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

  return (
    <Modal open size="lg" onClose={onClose} title={t("gearBrowser.title")}>
      <div className="gear-browser-body">
        <div className="gear-browser-search">
          <div className="gear-browser-search-field">
            <SearchField
              value={query}
              onChange={setQuery}
              placeholder={t("gearBrowser.searchPlaceholder")}
            />
          </div>
          <input
            ref={fileInputRef}
            type="file"
            accept=".zip,application/zip"
            hidden
            onChange={(e) => void handleUploadChange(e)}
          />
        </div>

        {uploadError && (
          <div className="gear-browser-upload-error">
            <Alert tone="warn">{uploadError}</Alert>
          </div>
        )}

        {uploadSkipped.length > 0 && (
          <div className="gear-browser-upload-error">
            <Alert tone="warn">
              <div>
                {t("gearBrowser.upload.skippedWarningText", {
                  count: String(uploadSkipped.length),
                })}
              </div>
              <details className="gear-browser-skipped-details">
                <summary>{t("gearBrowser.upload.skippedDetailsLabel")}</summary>
                <ul className="gear-browser-skipped-list nui-scroll">
                  {uploadSkipped.map((s, idx) => (
                    <li key={`${idx}:${s.label}`}>
                      <strong>{s.label}</strong>: {s.reason}
                    </li>
                  ))}
                </ul>
              </details>
            </Alert>
          </div>
        )}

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
                      <div className="gear-search-sub">{getGearShelfSubtitle(p, t)}</div>
                    </Card>
                  ))}
                </Grid>
              </div>
            )}
          </div>
        ) : (
          <div className="gear-browser-scroll nui-scroll">
            <div className="browser-shelves">
              {shelves.map((shelf) => {
                const isFloorCorner = FLOOR_CORNER_GENRES.has(shelf.id);
                const stageW = isFloorCorner ? 148 : 114;
                const stageH = isFloorCorner ? 126 : 104;
                const items = shelf.products.map((p) => (
                  <ProductTile
                    key={p.id}
                    product={p}
                    title={getGearDisplayName(p)}
                    subtitle={getGearShelfSubtitle(p, t)}
                    stageW={stageW}
                    stageH={stageH}
                    onClick={() => onSelect(p.id)}
                  />
                ));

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
                        <div className="gear-shelf-row is-floor">
                          {items}
                          {shelf.id === "amp" && (
                            <Button
                              variant="secondary"
                              className="gear-browser-upload-btn"
                              disabled={uploading}
                              onClick={() => fileInputRef.current?.click()}
                            >
                              <span className="gear-upload-content">
                                <Upload size={22} aria-hidden="true" />
                                {t(
                                  uploading
                                    ? "gearBrowser.upload.uploadingLabel"
                                    : "gearBrowser.upload.buttonLabel",
                                )}
                              </span>
                            </Button>
                          )}
                        </div>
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
        )}
      </div>
    </Modal>
  );
}
