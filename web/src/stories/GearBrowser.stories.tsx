import type { Meta, StoryObj } from "@storybook/react-vite";
import type { ComponentProps } from "react";
import { expect, fn, userEvent, within } from "storybook/test";
import { GearBrowser } from "../GearBrowser";
import { STORYBOOK_CATALOG } from "../mocks/catalog";
import { PedalDefs } from "../PedalNode";

const noop = () => {};

function GearBrowserHarness(props: ComponentProps<typeof GearBrowser>) {
  return (
    <>
      <PedalDefs />
      <GearBrowser {...props} />
    </>
  );
}

const meta = {
  title: "周辺画面/機材を追加 (GearBrowser)",
  component: GearBrowserHarness,
  args: {
    catalog: STORYBOOK_CATALOG,
    onSelect: noop,
    onClose: noop,
  },
} satisfies Meta<typeof GearBrowser>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Shelves: Story = {
  name: "棚（全ジャンル一覧）",
};

export const SelectIrDirectly: Story = {
  name: "棚の IR を直接選択する",
  args: {
    onSelect: fn(),
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const irTile = await body.findByRole("button", { name: /01-greenback-sm57-a/ });
    await userEvent.click(irTile);
    await expect(args.onSelect).toHaveBeenCalledWith("ir:01-greenback-sm57-a");
  },
};

export const FromSourceFilter: Story = {
  name: "端子接続起点フィルタ（from_source）",
  args: {
    linkDirection: "from_source",
  },
};

export const SearchMatches: Story = {
  name: "検索絞り込み（一致あり）",
  play: async () => {
    const body = within(document.body);
    const search = await body.findByPlaceholderText("名前や種類で検索…");
    await userEvent.type(search, "BD-2");
    await body.findByText(/Blues Driver/i);
  },
};

export const SearchEmpty: Story = {
  name: "検索絞り込み（該当なし）",
  play: async () => {
    const body = within(document.body);
    const search = await body.findByPlaceholderText("名前や種類で検索…");
    await userEvent.type(search, "存在しないエフェクター");
    await body.findByText("一致する機材がありません");
  },
};

