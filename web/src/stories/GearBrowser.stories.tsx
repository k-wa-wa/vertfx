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

export const Uploading: Story = {
  name: "ZIP アップロード（追加中）",
  args: {
    onUploadPack: () => new Promise(() => {}),
  },
  play: async () => {
    const body = within(document.body);
    const input = document.body.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(["zip"], "Tone3000.zip", { type: "application/zip" });
    await userEvent.upload(input, file);
    await expect(await body.findByRole("button", { name: "追加中…" })).toBeDisabled();
  },
};

export const UploadError: Story = {
  name: "ZIP アップロード（エラー）",
  args: {
    onUploadPack: async () => {
      throw new Error("ZIP 内に使える .nam ファイルがありませんでした");
    },
  },
  play: async () => {
    const body = within(document.body);
    const input = document.body.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(["zip"], "broken.zip", { type: "application/zip" });
    await userEvent.upload(input, file);
    await body.findByText("ZIP 内に使える .nam ファイルがありませんでした");
  },
};

export const UploadWithSkipped: Story = {
  name: "ZIP アップロード（一部スキップ警告）",
  args: {
    onUploadPack: async () => ({
      ok: true,
      pack: {
        id: "mixed-amp",
        kind: "nampack:mixed-amp",
        name: "Mixed Amp",
        variant_count: 2,
      },
      skipped: [{ label: "old_44100.nam", reason: "サンプリング周波数が 48kHz ではありません（44100Hz）。" }],
    }),
  },
  play: async () => {
    const body = within(document.body);
    const input = document.body.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(["zip"], "mixed.zip", { type: "application/zip" });
    await userEvent.upload(input, file);
    await body.findByText("非対応または壊れていた 1 件をスキップしました。");
    await userEvent.click(await body.findByText("スキップしたファイルを見る"));
    await body.findByText(/old_44100\.nam/);
    await body.findByText(/サンプリング周波数が 48kHz ではありません/);
  },
};

