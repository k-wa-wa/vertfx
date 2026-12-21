import type { Meta, StoryObj } from "@storybook/react-vite";
import type { ComponentProps } from "react";
import { expect, userEvent, waitFor, within } from "storybook/test";
import { GearBrowser } from "../GearBrowser";
import { BUNDLED_CATALOG } from "../mocks/catalog";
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
    catalog: BUNDLED_CATALOG,
    onSelect: noop,
    onClose: noop,
  },
} satisfies Meta<typeof GearBrowser>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Shelves: Story = {
  name: "棚（全ジャンル一覧）",
};

export const GroupExpanded: Story = {
  name: "グループ展開（IR キャビ）",
  play: async () => {
    const body = within(document.body);
    const irTile = await body.findByRole("button", { name: /IR キャビ/ });
    await userEvent.click(irTile);
    await body.findByText(/01-greenback-sm57-a/);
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

export const GroupBack: Story = {
  name: "IR キャビから一覧の元の位置へ戻る",
  play: async () => {
    const body = within(document.body);
    const tile = await body.findByRole("button", { name: /IR キャビ/ });
    const shelf = tile.closest(".gear-browser-scroll")!;
    await document.fonts.ready;
    tile.scrollIntoView({ block: "center", inline: "nearest" });
    const before = shelf.scrollTop;
    await userEvent.click(tile);
    const item = await body.findByText(/01-greenback-sm57-a/);
    await expect(body.queryByRole("button", { name: /IR キャビ/ })).toBeNull();
    await userEvent.click(body.getByRole("button", { name: "戻る" }));
    await waitFor(() => expect(item).not.toBeInTheDocument());
    await expect(body.getByRole("button", { name: /IR キャビ/ })).toBe(tile);
    await expect(shelf.scrollTop).toBe(before);
  },
};
