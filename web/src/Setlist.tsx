import { t } from "./i18n/t";
import {
  BackButton,
  Button,
  IconButton,
  ListSection,
  ListItem,
  Modal,
  Page,
  SelectField,
  SplitView,
  TextField,
  useIsWide,
} from "@nuage/ui";
import { ArrowUp, ArrowDown, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import { ListDetail } from "./ListDetail";
import { colors, selection } from "./LiveStage";
import type { LiveProps } from "./MidiSettings";
import type { Edit } from "./api";

function Mark({ color }: { color: string }) {
  return <span className="scene-mark" style={{ background: colors[color] }} />;
}

export function SwitchList({
  props,
  close,
  open,
}: {
  props: LiveProps;
  close: () => void;
  open: () => void;
}) {
  const { live, edit } = props;
  const { patch, song, scene } = selection(live);
  function select(e: Edit) {
    edit(e);
    close();
  }
  return (
    <Modal
      open
      title={t("live.pickerTitle")}
      onClose={close}
      footer={
        <Button block onClick={open}>
          {t("live.editLabel")}
        </Button>
      }
    >
      <ListSection title={t("live.scenesTitle", { name: patch.name })}>
        {patch.scenes.map((s) => (
          <ListItem
            key={s.id}
            selected={s.id === scene.id}
            start={<Mark color={s.color} />}
            title={s.name}
            onClick={() => select({ op: "select_scene", id: s.id })}
          />
        ))}
      </ListSection>
      {live.songs.length > 0 && (
        <ListSection title={t("live.songTitle")}>
          {live.songs.map((s, i) => (
            <ListItem
              key={s.id}
              title={i + 1 + "　" + s.name}
              selected={s.id === song?.id}
              onClick={() => select({ op: "select_song", id: s.id })}
            />
          ))}
        </ListSection>
      )}
      <ListSection title={t("live.patchTitle")}>
        {live.patches.map((p) => (
          <ListItem
            key={p.id}
            title={p.name}
            selected={p.id === patch.id}
            onClick={() => select({ op: "select_patch", id: p.id })}
          />
        ))}
      </ListSection>
    </Modal>
  );
}

function Order({
  index,
  count,
  move,
  remove,
}: {
  index: number;
  count: number;
  move: (down: boolean) => void;
  remove?: () => void;
}) {
  return (
    <div className="live-inline">
      <IconButton
        size="sm"
        label={t("live.upAriaLabel")}
        disabled={!index}
        icon={<ArrowUp size={16} />}
        onClick={() => move(false)}
      />
      <IconButton
        size="sm"
        label={t("live.downAriaLabel")}
        disabled={index === count - 1}
        icon={<ArrowDown size={16} />}
        onClick={() => move(true)}
      />
      {remove && (
        <IconButton
          size="sm"
          label={t("live.removeStepAriaLabel")}
          disabled={count === 1}
          icon={<Trash2 size={16} />}
          onClick={remove}
        />
      )}
    </div>
  );
}

function Name({
  label,
  value,
  change,
}: {
  label: string;
  value: string;
  change: (name: string) => void;
}) {
  return (
    <TextField
      key={value}
      label={label}
      defaultValue={value}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.nativeEvent.isComposing) e.currentTarget.blur();
      }}
      onBlur={(e) => {
        const name = e.target.value.trim();
        if (name && name !== value) change(name);
        else e.target.value = value;
      }}
    />
  );
}

export function Setlist({
  props,
  close,
  initial,
}: {
  props: LiveProps;
  close: () => void;
  initial?: "song" | "patch";
}) {
  const { live, edit } = props;
  const { patch, song, scene, flow, index, step } = selection(live);
  const [detail, setDetail] = useState(initial);
  const [confirm, setConfirm] = useState<{ message: string; action: Edit } | null>(null);
  useEffect(() => setConfirm(null), [patch.id, scene.id, song?.id]);
  const wide = useIsWide();
  const end = <IconButton label={t("common.action.dismiss")} onClick={close} icon={<X size={18} />} />;
  const showSong = (detail ?? (song ? "song" : "patch")) === "song" && song;
  const list = (
    <Page title={t("live.setlistTitle")} end={wide ? undefined : end} className="settings-page">
      <div className="settings-stack">
        <ListSection title={t("live.orderTitle")}>
          {live.songs.map((s, i) => (
            <ListItem
              key={s.id}
              title={i + 1 + "　" + s.name}
              subtitle={live.patches.find((p) => p.id === s.patch)?.name}
              selected={!!showSong && song?.id === s.id}
              chevron={!wide}
              onClick={() => {
                if (song?.id !== s.id) edit({ op: "select_song", id: s.id });
                setDetail("song");
              }}
            />
          ))}
          <ListItem
            title={t("live.addSongLabel")}
            subtitle={t("live.patchLabel", { name: patch.name })}
            onClick={() => {
              edit({ op: "new_song" });
              setDetail("song");
            }}
          />
        </ListSection>
        <ListSection title={t("live.patchTitle")}>
          {live.patches.map((p) => (
            <ListItem
              key={p.id}
              title={p.name}
              subtitle={t("live.countText", { count: String(p.scenes.length) })}
              selected={!showSong && patch.id === p.id}
              chevron={!wide}
              onClick={() => {
                if (p.id !== patch.id) edit({ op: "select_patch", id: p.id });
                setDetail("patch");
              }}
            />
          ))}
          <ListItem
            title={t("live.newPatchLabel")}
            onClick={() => {
              edit({ op: "new_patch" });
              setDetail("patch");
            }}
          />
        </ListSection>
      </div>
    </Page>
  );
  const used = live.songs.filter((s) => s.patch === patch.id);
  const main = (
    <Page
      className="settings-page"
      title={showSong ? t("live.songDetailsTitle") : t("live.patchDetailsTitle")}
      start={!wide && <BackButton onClick={() => setDetail(undefined)} />}
      end={end}
    >
      {showSong ? (
        <div className="settings-stack" key={"song" + song.id}>
          <Name
            label={t("live.songNameLabel")}
            value={song.name}
            change={(name) => edit({ op: "rename_song", id: song.id, name })}
          />
          <ListSection>
            <ListItem
              title={t("live.songPositionText", {
                current: String(index + 1),
                total: String(live.songs.length),
              })}
              end={
                <Order
                  index={index}
                  count={live.songs.length}
                  move={(down) => edit({ op: "move_song", id: song.id, down })}
                />
              }
            />
          </ListSection>
          <SelectField
            label={t("live.songPatchLabel")}
            value={patch.id}
            onChange={(e) =>
              setConfirm({
                message: t("live.changePatchText"),
                action: { op: "song_patch", id: song.id, patch: Number(e.target.value) },
              })
            }
          >
            {live.patches.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </SelectField>
          <ListSection title={t("live.flowTitle")}>
            {flow.map((s, i) => (
              <div className="live-order" key={i}>
                <button
                  className="nui-pressable"
                  aria-current={step === i ? "step" : undefined}
                  onClick={() => edit({ op: "step", song: song.id, index: i })}
                >
                  <Mark color={s.color} />
                  {i + 1}　{s.name}
                </button>
                <Order
                  index={i}
                  count={flow.length}
                  move={(down) => edit({ op: "move_step", song: song.id, index: i, down })}
                  remove={() => edit({ op: "delete_step", song: song.id, index: i })}
                />
              </div>
            ))}
          </ListSection>
          <SelectField
            label={t("live.appendLabel")}
            value=""
            onChange={(e) => edit({ op: "add_step", song: song.id, scene: Number(e.target.value) })}
          >
            <option value="" disabled>
              {t("live.selectSceneLabel")}
            </option>
            {patch.scenes.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </SelectField>
          <Button
            variant="ghost"
            onClick={() =>
              setConfirm({
                message: t("live.confirmSongText", { name: song.name }),
                action: { op: "delete_song", id: song.id },
              })
            }
          >
            {t("live.deleteSongLabel")}
          </Button>
        </div>
      ) : (
        <div className="settings-stack" key={"patch" + patch.id}>
          <Name
            label={t("live.patchNameLabel")}
            value={patch.name}
            change={(name) => edit({ op: "rename_patch", name })}
          />
          <Button variant="secondary" onClick={() => edit({ op: "copy_patch" })}>
            {t("live.copyPatchLabel")}
          </Button>
          <ListSection title={t("live.sceneTitle")} footer={t("live.sceneHintNote")}>
            {patch.scenes.map((s, i) => (
              <div className="live-order" key={s.id}>
                <button
                  className="nui-pressable"
                  aria-current={scene.id === s.id ? "step" : undefined}
                  onClick={() => edit({ op: "select_scene", id: s.id })}
                >
                  <Mark color={s.color} />
                  {s.name}
                </button>
                <Order
                  index={i}
                  count={patch.scenes.length}
                  move={(down) => edit({ op: "move_scene", id: s.id, down })}
                />
              </div>
            ))}
            <ListItem title={t("live.copySceneLabel")} onClick={() => edit({ op: "new_scene" })} />
          </ListSection>
          <Name
            key={scene.id}
            label={t("live.sceneNameLabel")}
            value={scene.name}
            change={(name) => edit({ op: "rename_scene", id: scene.id, name })}
          />
          <SelectField
            label={t("live.colorLabel")}
            value={scene.color}
            onChange={(e) => edit({ op: "color", id: scene.id, color: e.target.value })}
          >
            {Object.keys(colors).map((c, i) => (
              <option key={c} value={c}>
                {
                  [
                    t("live.blueLabel"),
                    t("live.greenLabel"),
                    t("live.orangeLabel"),
                    t("live.redLabel"),
                    t("live.grayLabel"),
                  ][i]
                }
              </option>
            ))}
          </SelectField>
          <Button
            variant="secondary"
            onClick={() =>
              setConfirm({
                message: t("live.confirmAllText", { name: scene.name }),
                action: { op: "all_scenes" },
              })
            }
          >
            {t("live.applyAllLabel")}
          </Button>
          <Button
            variant="ghost"
            disabled={patch.scenes.length === 1}
            onClick={() =>
              setConfirm({
                message: t("live.confirmSceneText", { name: scene.name }),
                action: { op: "delete_scene", id: scene.id },
              })
            }
          >
            {t("live.deleteSceneLabel")}
          </Button>
          <Button
            variant="danger"
            disabled={live.patches.length === 1}
            onClick={() =>
              setConfirm({
                message: used.length
                  ? t("live.confirmUsedText", {
                      name: patch.name,
                      songs: used.map((s) => s.name).join("、"),
                    })
                  : t("live.confirmPatchText", { name: patch.name }),
                action: { op: "delete_patch", confirmed: true },
              })
            }
          >
            {t("live.deletePatchLabel")}
          </Button>
        </div>
      )}
    </Page>
  );
  return (
    <div
      className="settings-overlay"
      role="dialog"
      aria-modal="true"
      aria-label={t("live.setlistTitle")}
    >
      {wide ? (
        <SplitView sidebar={list} main={main} />
      ) : (
        <ListDetail list={list} detail={detail ? main : null} />
      )}
      <Modal
        open={!!confirm}
        elevated
        title={t("live.confirmTitle")}
        onClose={() => setConfirm(null)}
        footer={
          <>
            <Button variant="secondary" onClick={() => setConfirm(null)}>
              {t("common.action.cancel")}
            </Button>
            <Button
              onClick={() => {
                if (confirm) edit(confirm.action);
                setConfirm(null);
              }}
            >
              {t("live.executeLabel")}
            </Button>
          </>
        }
      >
        {confirm?.message}
      </Modal>
    </div>
  );
}
