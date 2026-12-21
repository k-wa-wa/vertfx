import type { Meta, StoryObj } from "@storybook/react-vite";
import type { Live } from "../api";
import { LiveStage } from "../LiveStage";
import { MidiSettings, type LiveProps } from "../MidiSettings";
import { Setlist, SwitchList } from "../Setlist";
import { SettingsModal } from "../SettingsModal";
import { PedalDefs } from "../PedalNode";
import {
  GRAPH_SERIAL,
  GRAPH_PARALLEL_SWITCHER,
  makeServerState,
  SYSTEM_LATEST,
} from "../mocks/fixtures";

const meta = { title: "周辺画面/ライブ (Live)", parameters: { layout: "fullscreen" } } satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;
const noop = () => {};
const live: Live = {
  patches: [
    {
      id: 1,
      name: "Club",
      scenes: [
        { id: 1, name: "Clean", color: "blue" },
        { id: 2, name: "Drive", color: "orange" },
        { id: 3, name: "Solo", color: "red" },
      ],
    },
  ],
  songs: [
    { id: 1, name: "Opening", patch: 1, flow: [1, 2, 1, 3] },
    { id: 2, name: "Encore", patch: 1, flow: [2, 1, 3] },
  ],
  position: { patch: 1, song: 1, step: 1, scene: 2 },
  devices: ["デモスイッチ（接続中）"],
  learning: false,
  demo: true,
  boost: false,
  bindings: [
    { key: { kind: "cc", number: 20 }, short: "prev_scene", long: "prev_song", short_only: false },
    { key: { kind: "cc", number: 21 }, short: "next_scene", long: "next_song", short_only: false },
    { key: { kind: "cc", number: 22 }, short: "boost", long: "none", short_only: false },
    { key: { kind: "cc", number: 23 }, short: "tap", long: "none", short_only: false },
  ],
  overrides: [],
};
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
