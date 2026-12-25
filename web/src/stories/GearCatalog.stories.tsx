import type { Meta, StoryObj } from "@storybook/react-vite";
import { STORYBOOK_CATALOG } from "../mocks/catalog";
import { getGearDisplayName } from "../gearLooks";
import { PedalDefs, PedalPreview } from "../PedalNode";
import { SwitcherPreview } from "../SwitcherNode";
import type { Product } from "../api";

function GearCatalogGallery() {
  const { genres, products } = STORYBOOK_CATALOG;

  const renderPreview = (product: Product) =>
    product.id === "switcher" ? (
      <SwitcherPreview product={product} />
    ) : (
      <PedalPreview product={product} />
    );

  const bd2 = products.find((p) => p.id === "bd2");

  return (
    <div className="story-catalog-page">
      <PedalDefs />
      <div className="story-catalog-header">
        <h1 className="story-catalog-title">機材の外観一覧（自動生成）</h1>
        <p className="story-catalog-sub">
          catalog.generated.json（{products.length} 製品、NAM サンプル 2 件・キャビサンプル 1 件補完）からジャンルごとに自動配置。
        </p>
      </div>

      {genres.map((genre) => {
        const items = products.filter((p) => p.genre === genre.id);
        if (items.length === 0) return null;
        return (
          <section key={genre.id} className="story-catalog-section" aria-label={genre.name}>
            <h2 className="story-catalog-genre">
              {genre.name}（{items.length}）
            </h2>
            <div className="story-catalog-grid">
              {items.map((product) => (
                <div
                  key={product.id}
                  className={`story-catalog-card ${product.id === "switcher" ? "is-wide" : ""}`}
                >
                  <div className="story-catalog-stage">{renderPreview(product)}</div>
                  <div className="story-catalog-meta">
                    <div className="story-catalog-name">{getGearDisplayName(product)}</div>
                    <div className="story-catalog-id">{product.id}</div>
                    <div className="story-catalog-sub-text">{product.subtitle}</div>
                  </div>
                </div>
              ))}
            </div>
          </section>
        );
      })}

      {bd2 && (
        <section className="story-catalog-section" aria-label="状態バリエーション見本">
          <h2 className="story-catalog-genre">状態バリエーション見本（LED 点灯 / 消灯・入出力）</h2>
          <div className="story-catalog-grid">
            <div className="story-catalog-card">
              <div className="story-catalog-stage">
                <PedalPreview product={bd2} />
              </div>
              <div className="story-catalog-meta">
                <div className="story-catalog-name">BD-2（LED 点灯 / ON）</div>
                <div className="story-catalog-id">bypass: false</div>
              </div>
            </div>
            <div className="story-catalog-card">
              <div className="story-catalog-stage">
                <PedalPreview product={bd2} bypass />
              </div>
              <div className="story-catalog-meta">
                <div className="story-catalog-name">BD-2（LED 消灯 / バイパス）</div>
                <div className="story-catalog-id">bypass: true</div>
              </div>
            </div>
          </div>
        </section>
      )}
    </div>
  );
}

const meta = {
  title: "機材一覧/外観カタログ (GearCatalog)",
  component: GearCatalogGallery,
  parameters: {
    flowLayout: true,
  },
} satisfies Meta<typeof GearCatalogGallery>;

export default meta;
type Story = StoryObj<typeof meta>;

export const AllGear: Story = {
  name: "全機材外観一覧",
};
