import { useMemo, useState } from "react";
import type { Catalog, Product } from "./api";
import { genreToneClass } from "./params";

interface Props {
  catalog: Catalog;
  onSelect: (kind: string) => void;
  onClose: () => void;
}

export function GearBrowser({ catalog, onSelect, onClose }: Props) {
  // 入出力（io）を先頭に並べる
  const genres = useMemo(() => {
    const io = catalog.genres.filter((g) => g.id === "io");
    const rest = catalog.genres.filter((g) => g.id !== "io");
    return [...io, ...rest];
  }, [catalog.genres]);

  const products = useMemo(() => {
    const io = catalog.products.filter((p) => p.genre === "io");
    const rest = catalog.products.filter((p) => p.genre !== "io");
    return [...io, ...rest];
  }, [catalog.products]);

  const [selectedGenre, setSelectedGenre] = useState<string>("all");
  const [query, setQuery] = useState("");

  const genreNameMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const g of genres) map.set(g.id, g.name);
    return map;
  }, [genres]);

  const counts = useMemo(() => {
    const map = new Map<string, number>();
    for (const p of products) {
      map.set(p.genre, (map.get(p.genre) ?? 0) + 1);
    }
    return map;
  }, [products]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return products.filter((p: Product) => {
      if (selectedGenre !== "all" && p.genre !== selectedGenre) return false;
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.subtitle.toLowerCase().includes(q) ||
        p.id.toLowerCase().includes(q)
      );
    });
  }, [products, selectedGenre, query]);

  return (
    <div className="browser-backdrop" onClick={onClose}>
      <div
        className="browser-modal"
        role="dialog"
        aria-modal="true"
        aria-label="機材を追加"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="browser-head">
          <div className="browser-title-row">
            <h2>機材を追加</h2>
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
              onChange={(e) => {
                const next = e.target.value;
                setQuery(next);
                if (next.trim() !== "") setSelectedGenre("all");
              }}
              autoFocus
            />
          </div>
        </div>

        <div className="browser-body">
          <nav className="browser-genres" aria-label="ジャンル">
            <button
              type="button"
              className={`genre-tab ${selectedGenre === "all" ? "active" : ""}`}
              onClick={() => setSelectedGenre("all")}
            >
              <span>すべて</span>
              <span className="genre-count">{products.length}</span>
            </button>
            {genres.map((g) => (
              <button
                key={g.id}
                type="button"
                className={`genre-tab ${genreToneClass(g.id)} ${selectedGenre === g.id ? "active" : ""}`}
                onClick={() => setSelectedGenre(g.id)}
              >
                <span>{g.name}</span>
                <span className="genre-count">{counts.get(g.id) ?? 0}</span>
              </button>
            ))}
          </nav>

          <div className="browser-cards">
            {filtered.length === 0 ? (
              <div className="browser-empty">一致する機材がない。</div>
            ) : (
              filtered.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={`gear-card ${genreToneClass(p.genre)}`}
                  onClick={() => onSelect(p.id)}
                >
                  <div className="gear-card-top">
                    <span className="gear-card-genre">
                      {genreNameMap.get(p.genre) ?? p.genre}
                    </span>
                    {p.presets && p.presets.length > 0 && (
                      <span className="gear-card-meta">プリセット {p.presets.length}</span>
                    )}
                  </div>
                  <div className="gear-card-name">{p.name}</div>
                  <div className="gear-card-sub">{p.subtitle}</div>
                </button>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
