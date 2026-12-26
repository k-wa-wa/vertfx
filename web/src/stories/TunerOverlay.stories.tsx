import { Presence } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { TunerReading } from "../api";
import { TunerOverlay } from "../TunerOverlay";

function TunerHarness({
  open = true,
  reading,
  onClose,
}: {
  open?: boolean;
  reading: TunerReading | null;
  onClose: () => void;
}) {
  return (
    <Presence>
      {open && <TunerOverlay reading={reading} onClose={onClose} />}
    </Presence>
  );
}

const meta = {
  title: "周辺画面/チューナー (TunerOverlay)",
  component: TunerHarness,
  args: {
    open: true,
    reading: { detected: false } satisfies TunerReading,
    onClose: fn(),
  },
} satisfies Meta<typeof TunerHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Waiting: Story = {
  name: "待機中（音なし）",
  args: {
    reading: { detected: false },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await expect(dialog).toHaveAttribute("data-tone", "idle");
    await waitFor(() => expect(within(dialog).getByText("—")).toBeVisible());
    await expect(dialog.querySelector(".tuner-meter-needle")).toBeNull();
    await userEvent.click(dialog);
    await expect(args.onClose).toHaveBeenCalledTimes(1);
  },
};

export const Flat: Story = {
  name: "低い（フラット）",
  args: {
    reading: {
      detected: true,
      freq: 81.36,
      note: "E",
      octave: 2,
      cents: -22,
    },
  },
  play: async () => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await expect(dialog).toHaveAttribute("data-tone", "flat");
    await waitFor(() => expect(within(dialog).getByText("-22¢")).toBeVisible());
  },
};

export const Sharp: Story = {
  name: "高い（シャープ・変化音名）",
  args: {
    reading: {
      detected: true,
      freq: 187.15,
      note: "F#",
      octave: 3,
      cents: 20,
    },
  },
  play: async () => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await expect(dialog).toHaveAttribute("data-tone", "sharp");
    await waitFor(() => expect(within(dialog).getByText("+20¢")).toBeVisible());
  },
};

export const InTune: Story = {
  name: "合っている（緑表示）",
  args: {
    reading: {
      detected: true,
      freq: 440.25,
      note: "A",
      octave: 4,
      cents: 1,
    },
  },
  play: async ({ args }) => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await waitFor(() => expect(dialog).toHaveAttribute("data-tone", "in-tune"));
    await waitFor(() => expect(within(dialog).getByText("+1¢")).toBeVisible());
    await expect(dialog.querySelector(".tuner-meter-needle")).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await expect(args.onClose).toHaveBeenCalledTimes(1);
  },
};

export const SevenStringLowB: Story = {
  name: "7 弦ギター低 B1",
  args: {
    reading: {
      detected: true,
      freq: 61.74,
      note: "B",
      octave: 1,
      cents: 0,
    },
  },
  play: async () => {
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await expect(dialog).toHaveAttribute("data-tone", "in-tune");
    await waitFor(() => expect(within(dialog).getByText("61.7 Hz")).toBeVisible());
  },
};
