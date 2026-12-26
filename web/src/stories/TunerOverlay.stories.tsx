import { Presence } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { expect, fn, userEvent, waitFor, within } from "storybook/test";
import type { TunerReading } from "../api";
import { TunerOverlay } from "../TunerOverlay";
import { createTunerStore, type TunerStore } from "../tunerStore";

function TunerHarness({
  open = true,
  store,
  reading,
  onClose,
}: {
  open?: boolean;
  store?: TunerStore;
  reading?: TunerReading | null;
  onClose: () => void;
}) {
  return (
    <Presence>
      {open && <TunerOverlay store={store} reading={reading} onClose={onClose} />}
    </Presence>
  );
}

const stableStore = createTunerStore({ detected: false });

function expectNeedleLeft(dialog: HTMLElement, expectedLeft: string) {
  const needle = dialog.querySelector<HTMLElement>(".tuner-meter-needle");
  expect(needle).toBeVisible();
  expect(needle?.style.left).toBe(expectedLeft);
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
    expectNeedleLeft(dialog, "28%");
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
    expectNeedleLeft(dialog, "70%");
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
    expectNeedleLeft(dialog, "51%");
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
    expectNeedleLeft(dialog, "50%");
  },
};

export const StablePosition: Story = {
  name: "状態切替で位置が動かない",
  args: {
    store: stableStore,
    reading: undefined,
  },
  play: async () => {
    stableStore.set({ detected: false });
    const body = within(document.body);
    const dialog = await body.findByRole("dialog", { name: "チューナー" });
    await waitFor(() => expect(dialog).toHaveAttribute("data-tone", "idle"));
    const note = dialog.querySelector<HTMLElement>(".tuner-note");
    const track = dialog.querySelector<HTMLElement>(".tuner-meter-track");
    expect(note).not.toBeNull();
    expect(track).not.toBeNull();
    const idleNoteTop = note!.getBoundingClientRect().top;
    const idleTrackTop = track!.getBoundingClientRect().top;

    stableStore.set({
      detected: true,
      freq: 81.36,
      note: "E",
      octave: 2,
      cents: -22,
    });
    await waitFor(() => expect(dialog).toHaveAttribute("data-tone", "flat"));
    await waitFor(() => expect(within(dialog).getByText("-22¢")).toBeVisible());
    expect(note!.getBoundingClientRect().top).toBeCloseTo(idleNoteTop, 1);
    expect(track!.getBoundingClientRect().top).toBeCloseTo(idleTrackTop, 1);
    expectNeedleLeft(dialog, "28%");

    stableStore.set({
      detected: true,
      freq: 440.25,
      note: "A",
      octave: 4,
      cents: 1,
    });
    await waitFor(() => expect(dialog).toHaveAttribute("data-tone", "in-tune"));
    await waitFor(() => expect(within(dialog).getByText("+1¢")).toBeVisible());
    expect(note!.getBoundingClientRect().top).toBeCloseTo(idleNoteTop, 1);
    expect(track!.getBoundingClientRect().top).toBeCloseTo(idleTrackTop, 1);
    expectNeedleLeft(dialog, "51%");
  },
};
