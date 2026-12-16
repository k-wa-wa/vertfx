import { LoadingState } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";

const meta = {
  title: "周辺画面/接続待ち (LoadingState)",
  component: LoadingState,
  args: {
    fill: true,
    message: "サーバーに接続しています…",
  },
} satisfies Meta<typeof LoadingState>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Connecting: Story = {
  name: "サーバー接続待ち",
  args: {
    fill: true,
    message: "サーバーに接続しています…",
  },
};

export const Loading: Story = {
  name: "読み込み中",
  args: {
    fill: true,
    message: "読み込み中…",
  },
};
