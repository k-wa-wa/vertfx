import type { Meta, StoryObj } from "@storybook/react-vite";
import { userEvent, within } from "storybook/test";
import type { GraphNode, Product } from "../api";
import { ModifyModal } from "../ModifyModal";
import { findProduct } from "../mocks/catalog";
import { makeNode } from "../mocks/fixtures";

const noop = () => {};

function ModifyHarness({
  node,
  readOnly = false,
}: {
  node: GraphNode;
  readOnly?: boolean;
}) {
  const product: Product = findProduct(node.kind)!;
  return (
    <ModifyModal
      node={node}
      product={product}
      paramValues={node.params}
      readOnly={readOnly}
      onClose={noop}
      onChangeParam={noop}
      onDraggingParam={noop}
      onApplyPreset={noop}
    />
  );
}

const meta = {
  title: "周辺画面/改造 (ModifyModal)",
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

export const StellaReadOnly: Story = {
  name: "Stella（読み取り専用回路図・LED 選択）",
  args: {
    node: makeNode("st1", "stella", 0, 0),
    readOnly: true,
  },
  play: async () => {
    const body = within(document.body);
    const led = await body.findByRole("button", { name: /LED_1・LED_2/ });
    await userEvent.click(led);
    await body.findByText("赤色 LED クリップ枝");
  },
};
