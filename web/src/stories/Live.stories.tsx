import type { Meta, StoryObj } from "@storybook/react-vite";
import { useState } from "react";
import { expect, userEvent, within } from "storybook/test";
import { LiveStage } from "../LiveStage";
import { MidiSettings, type LiveProps } from "../MidiSettings";
import { Setlist, SwitchList } from "../Setlist";
import { SettingsModal } from "../SettingsModal";
import { PedalDefs } from "../PedalNode";
import {
  GRAPH_SERIAL,
  MOCK_LIVE as live,
  GRAPH_PARALLEL_SWITCHER,
  makeServerState,
  SYSTEM_LATEST,
} from "../mocks/fixtures";

const meta = { title: "周辺画面/ライブ (Live)", parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;
const noop = () => {};
const props: LiveProps = {
  live,
  graph: GRAPH_SERIAL,
  catalog: makeServerState().catalog,
  send: noop,
  edit: noop,
};
export const Stage: Story = {
  name: "演奏中・足元スイッチ",
  render: () => (
    <>
      <PedalDefs />
      <LiveStage props={props} close={noop} />
    </>
  ),
};
function JapaneseStage() {
  const [step, setStep] = useState(0);
  const scenes = [
    { id: 1, name: "ギターソロ前半", color: "blue" },
    { id: 2, name: "ギターソロ後半", color: "orange" },
  ];
  return (
    <>
      <PedalDefs />
      <LiveStage
        props={{
          ...props,
          live: {
            ...live,
            patches: [{ ...live.patches[0], scenes }],
            songs: [{ ...live.songs[0], flow: [1, 2] }],
            position: { ...live.position, step, scene: scenes[step].id },
          },
          edit: (edit) => {
            if (edit.op === "step") setStep(edit.index);
          },
        }}
        close={noop}
      />
    </>
  );
}

export const Japanese: Story = {
  name: "日本語のシーン名・流れをタップして移動",
  globals: { viewport: { value: "kiosk" } },
  render: () => <JapaneseStage />,
  play: async ({ canvasElement }) => {
    const stage = within(canvasElement).getByRole("dialog");
    await expect(stage.matches(":modal")).toBe(true);
    await userEvent.click(within(stage).getByRole("button", { name: /ギターソロ後半/ }));
    const current = stage.querySelector(".live-now strong")!;
    await expect(current).toHaveTextContent("ギターソロ後半");
    await expect(current.scrollWidth).toBeLessThanOrEqual(current.clientWidth);
  },
};

export const End: Story = {
  name: "最終曲・ブースト・ループ",
  render: () => (
    <>
      <PedalDefs />
      <LiveStage
        props={{
          ...props,
          graph: GRAPH_PARALLEL_SWITCHER,
          live: {
            ...live,
            demo: false,
            boost: true,
            position: { patch: 1, song: 2, scene: 3, step: 2 },
          },
        }}
        close={noop}
      />
    </>
  ),
};
export const Picker: Story = {
  name: "切り替え",
  render: () => <SwitchList props={props} close={noop} open={noop} />,
};
export const Songs: Story = {
  name: "セットリスト",
  render: () => <Setlist props={props} close={noop} />,
};
export const Flow: Story = {
  name: "曲と流れ",
  render: () => <Setlist props={props} close={noop} initial="song" />,
};
export const Scenes: Story = {
  name: "パッチとシーン",
  render: () => <Setlist props={props} close={noop} initial="patch" />,
};
function Settings({ learning = false }: { learning?: boolean }) {
  return (
    <SettingsModal
      initialCategory="midi"
      system={SYSTEM_LATEST}
      bufferSize={128}
      onChangeBufferSize={noop}
      onSystemChange={noop}
      onClose={noop}
      midi={<MidiSettings {...props} live={{ ...live, learning }} />}
    />
  );
}
export const Midi: Story = { name: "MIDI 割り当て", render: () => <Settings /> };
export const Learning: Story = { name: "MIDI ラーン待機", render: () => <Settings learning /> };
