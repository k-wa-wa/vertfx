import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, userEvent, within } from "storybook/test";
import type { GraphNode, Product } from "../api";
import { ModifyModal } from "../ModifyModal";
import { BUNDLED_CATALOG, findProduct } from "../mocks/catalog";
import { makeNode } from "../mocks/fixtures";
import { getSchematic } from "../schematics";

const noop = () => {};

function ModifyHarness({ node }: { node: GraphNode }) {
  const product: Product = findProduct(node.kind)!;
  return (
    <ModifyModal
      node={node}
      product={product}
      schematic={getSchematic(product.id)!}
      paramValues={node.params}
      onClose={noop}
      onChangeParam={noop}
      onDraggingParam={noop}
      onApplyPreset={noop}
    />
  );
}

const meta = {
  title: "周辺画面/回路図・改造 (ModifyModal)",
  component: ModifyHarness,
} satisfies Meta<typeof ModifyHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Bd2ModifiedSelected: Story = {
  name: "BD-2（改造済み・C15 選択）",
  args: {
    node: makeNode("bd1", "bd2", 0, 0, {
      params: {
        gain: 0.6,
        tone: 0.5,
        level: 0.55,
        tone_cap_nf: 86,
        diode_is: 5e-18,
        diode_n: 2.0,
      },
    }),
  },
  play: async () => {
    const body = within(document.body);
    const c15 = await body.findByRole("button", { name: /C15 トーン回路コンデンサ/ });
    await userEvent.click(c15);
    await body.findByText("トーン回路の低域の通り");
  },
};

export const BigMuffModifiedSelected: Story = {
  name: "Big Muff（改造済み・Q1 選択）",
  args: {
    node: makeNode("bm1", "bigmuff", 0, 0, {
      params: {
        volume: 0.5,
        tone: 0.5,
        sustain: 0.65,
        hfe: 150,
        diode_is: 1.4e-7,
        diode_n: 1.3,
      },
    }),
  },
  play: async () => {
    const body = within(document.body);
    const q1 = await body.findByRole("button", { name: /^Q1 / });
    await userEvent.click(q1);
    await body.findByText("トランジスタの電流増幅率（4 本とも）");
  },
};

export const MonicaSchematic: Story = {
  name: "monica（回路図・VR4 選択）",
  args: {
    node: makeNode("mn1", "monica", 0, 0, {
      params: {
        low_boost: 0.7,
      },
    }),
  },
  play: async () => {
    const body = within(document.body);
    const vr4 = await body.findByRole("button", { name: /VR4 Low Boost/ });
    await userEvent.click(vr4);
    await body.findByText("Low Boost（ポストゲイン低域トリム）");
  },
};

export const EveryModReachable: Story = {
  name: "Big Muff（改造できる部品は、どの機材でも回路図から触れる）",
  args: {
    node: makeNode("bm1", "bigmuff", 0, 0),
  },
  play: async () => {
    // 回路図に載せ忘れると、改造できるはずの部品に触る手段がなくなる
    const unreachable = BUNDLED_CATALOG.products.flatMap((product) => {
      const onSchematic = new Set(getSchematic(product.id)?.parts.flatMap((p) => p.paramIds));
      return product.params
        .filter((p) => p.advanced && !onSchematic.has(p.id))
        .map((p) => `${product.id}: ${p.id}`);
    });
    await expect(unreachable).toEqual([]);
  },
};

export const StellaReadOnly: Story = {
  name: "Stella（替えられる部品なし・LED 選択）",
  args: {
    node: makeNode("st1", "stella", 0, 0),
  },
  play: async () => {
    const body = within(document.body);
    const led = await body.findByRole("button", { name: /LED_1・LED_2/ });
    await userEvent.click(led);
    await body.findByText("赤色 LED クリップ枝");
  },
};
