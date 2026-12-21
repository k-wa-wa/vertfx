import {
  BackButton,
  Button,
  Chip,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  Modal,
  Segmented,
  SelectField,
  Stack,
} from "@nuage/ui";
import { ChevronDown, ChevronUp, Pencil, Plus, X } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Catalog, Live, LiveOp, PatchInfo, Song } from "./api";
import { GearPreview } from "./GearBrowser";
import { ListDetail } from "./ListDetail";
import { sceneColorClass } from "./live";
import { NameField } from "./NameField";
import "./live.css";

type Tab = "songs" | "patches";

interface Props {
  live: Live;
  catalog: Catalog;
  onOp: (op: LiveOp) => void;
  onEditScene: (id: string) => void;
  onClose: () => void;
}

interface Confirm {
  title: string;
  text: string;
  action: string;
  op: LiveOp;
  /** 済んだら一覧に戻る */
  back: boolean;
}

/** 「N」が付いた、まだ使っていない名前 */
function newName(base: string, used: string[]): string {
  let n = used.length + 1;
  while (used.includes(`${base} ${n}`)) n++;
  return `${base} ${n}`;
}

/** 行と、その右に並ぶ操作 */
function Row({ children, actions }: { children: ReactNode; actions: ReactNode }) {
  return (
    <div className="library-row">
      {children}
      <div className="library-row-actions">{actions}</div>
    </div>
  );
}

function MoveButtons({
  name,
  at,
  count,
  onMove,
}: {
  name: string;
  at: number;
  count: number;
  onMove: (to: number) => void;
}) {
  return (
    <>
      <IconButton
        label={`${name} を前へ`}
        icon={<ChevronUp size={18} aria-hidden="true" />}
        disabled={at === 0}
        onClick={() => onMove(at - 1)}
      />
      <IconButton
        label={`${name} を後へ`}
        icon={<ChevronDown size={18} aria-hidden="true" />}
        disabled={at === count - 1}
        onClick={() => onMove(at + 1)}
      />
    </>
  );
}

/** パッチの機材を並べた小さな見本 */
function PatchGear({ patch, catalog }: { patch: PatchInfo; catalog: Catalog }) {
  const products = patch.nodes.flatMap((n) => catalog.products.find((p) => p.id === n.kind) ?? []);
  return (
    <span className="library-gear" aria-hidden="true">
      {products.map((p, i) => (
        <span key={i} className="library-gear-item">
          <GearPreview product={p} stageW={40} stageH={48} align="center" />
        </span>
      ))}
    </span>
  );
}

function SongDetail({
  song,
  at,
  live,
  onOp,
  onOpen,
  onConfirm,
}: {
  song: Song;
  at: number;
  live: Live;
  onOp: (op: LiveOp) => void;
  onOpen: () => void;
  onConfirm: (c: Confirm) => void;
}) {
  const patch = live.patches.find((p) => p.id === song.patch);
  const sceneOf = (id: string) => patch?.scenes.find((s) => s.id === id);
  return (
    <div className="settings-stack">
      <Button block onClick={onOpen}>
        この曲を開く
      </Button>
      <NameField
        label="曲名"
        value={song.name}
        onCommit={(name) => onOp({ op: "song_update", id: song.id, name })}
      />
      <SelectField
        label="パッチ"
        value={song.patch}
        onChange={(e) => {
          const to = live.patches.find((p) => p.id === e.target.value);
          if (!to) return;
          onConfirm({
            title: "パッチを替える？",
            text: `流れは「${to.name}」のシーンを順に並べたものに置き換わる。`,
            action: "替える",
            op: { op: "song_update", id: song.id, patch: to.id },
            back: false,
          });
        }}
      >
        {live.patches.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
      </SelectField>
      <ListSection title="流れ" footer={song.flow.length === 0 ? "流れが空のときは、パッチのシーンを順に使う。" : undefined}>
        {song.flow.map((id, i) => {
          const s = sceneOf(id);
          const name = `${i + 1} 番目の ${s?.name ?? id}`;
          return (
            <Row
              key={`${i}:${id}`}
              actions={
                <>
                  <MoveButtons
                    name={name}
                    at={i}
                    count={song.flow.length}
                    onMove={(to) => onOp({ op: "flow_move", song: song.id, from: i, to })}
                  />
                  <IconButton
                    label={`${name} を外す`}
                    icon={<X size={18} aria-hidden="true" />}
                    onClick={() => onOp({ op: "flow_remove", song: song.id, at: i })}
                  />
                </>
              }
            >
              <ListItem
                start={<span className={`scene-dot ${sceneColorClass(s?.color)}`} />}
                title={`${i + 1}. ${s?.name ?? id}`}
              />
            </Row>
          );
        })}
      </ListSection>
      <div>
        <div className="section-caption">流れの最後に足す</div>
        <div className="inspector-chips">
          {patch?.scenes.map((s) => (
            <Button
              key={s.id}
              size="sm"
              variant="secondary"
              icon={<Plus size={14} aria-hidden="true" />}
              onClick={() => onOp({ op: "flow_add", song: song.id, scene: s.id })}
            >
              {s.name}
            </Button>
          ))}
        </div>
      </div>
      <ListSection>
        <Row
          actions={
            <MoveButtons
              name="曲"
              at={at}
              count={live.songs.length}
              onMove={(to) => onOp({ op: "song_move", id: song.id, to })}
            />
          }
        >
          <ListItem title="曲順" end={`${at + 1} / ${live.songs.length}`} />
        </Row>
      </ListSection>
      <Button
        variant="danger"
        onClick={() =>
          onConfirm({
            title: "曲を削除する？",
            text: `「${song.name}」を削除する。パッチとシーンは残る。`,
            action: "削除する",
            op: { op: "song_remove", id: song.id },
            back: true,
          })
        }
      >
        曲を削除
      </Button>
    </div>
  );
}

function PatchDetail({
  patch,
  live,
  onOp,
  onOpen,
  onCopy,
  onEditScene,
  onConfirm,
}: {
  patch: PatchInfo;
  live: Live;
  onOp: (op: LiveOp) => void;
  onOpen: () => void;
  onCopy: () => void;
  onEditScene: (id: string) => void;
  onConfirm: (c: Confirm) => void;
}) {
  const songs = live.songs.filter((s) => s.patch === patch.id);
  return (
    <div className="settings-stack">
      <Button block onClick={onOpen}>
        このパッチを開く
      </Button>
      <NameField
        label="パッチ名"
        value={patch.name}
        onCommit={(name) => onOp({ op: "patch_rename", id: patch.id, name })}
      />
      <ListSection title="シーン">
        {patch.scenes.map((s, i) => (
          <Row
            key={s.id}
            actions={
              <MoveButtons
                name={s.name}
                at={i}
                count={patch.scenes.length}
                onMove={(to) => onOp({ op: "scene_move", id: s.id, to })}
              />
            }
          >
            <ListItem
              start={<span className={`scene-dot ${sceneColorClass(s.color)}`} />}
              title={s.name}
              onClick={() => onEditScene(s.id)}
            />
          </Row>
        ))}
        <ListItem
          start={<Plus size={18} aria-hidden="true" />}
          title="シーンを追加"
          onClick={() => onOp({ op: "scene_add", patch: patch.id })}
        />
      </ListSection>
      <Stack direction="row" gap="sm" wrap>
        <Button variant="secondary" onClick={onCopy}>
          パッチを複製
        </Button>
        <Button
          variant="danger"
          disabled={live.patches.length === 1}
          onClick={() =>
            onConfirm({
              title: "パッチを削除する？",
              text:
                songs.length > 0
                  ? `「${patch.name}」は曲で使っている。次の曲も一緒に削除される: ${songs.map((s) => s.name).join("、")}`
                  : `「${patch.name}」を、配線とシーンごと削除する。`,
              action: "削除する",
              op: { op: "patch_remove", id: patch.id, with_songs: songs.length > 0 },
              back: true,
            })
          }
        >
          パッチを削除
        </Button>
      </Stack>
    </div>
  );
}

/** パッチと曲の一覧・編集 */
export function LibraryModal({ live, catalog, onOp, onEditScene, onClose }: Props) {
  const [tab, setTab] = useState<Tab>(live.position.song ? "songs" : "patches");
  const [detail, setDetail] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);

  // 作ったものの id はサーバーが決めるので、一覧に増えたらその編集を開く
  const waiting = useRef<{ tab: Tab; known: string[] } | null>(null);
  useEffect(() => {
    const w = waiting.current;
    if (!w) return;
    const items = w.tab === "songs" ? live.songs : live.patches;
    const made = items.find((x) => !w.known.includes(x.id));
    if (!made) return;
    waiting.current = null;
    setDetail(made.id);
  }, [live]);
  const create = (kind: Tab, op: LiveOp) => {
    const items = kind === "songs" ? live.songs : live.patches;
    waiting.current = { tab: kind, known: items.map((x) => x.id) };
    onOp(op);
  };

  const patchName = (id: string) => live.patches.find((p) => p.id === id)?.name ?? id;
  const open = (op: LiveOp) => {
    onOp(op);
    onClose();
  };

  const songAt = tab === "songs" ? live.songs.findIndex((s) => s.id === detail) : -1;
  const song = live.songs[songAt];
  const patch = tab === "patches" ? live.patches.find((p) => p.id === detail) : undefined;
  const shown = song ?? patch;

  const songList = (
    <>
      <ListSection title="セットリスト">
        {live.songs.map((s, i) => {
          const current = s.id === live.position.song;
          return (
            <Row
              key={s.id}
              actions={
                <IconButton
                  label={`${s.name} を編集`}
                  icon={<Pencil size={18} aria-hidden="true" />}
                  onClick={() => setDetail(s.id)}
                />
              }
            >
              <ListItem
                start={<span className="library-number">{i + 1}</span>}
                title={s.name}
                subtitle={patchName(s.patch)}
                end={current ? <Chip tone="accent">今</Chip> : undefined}
                onClick={() => open({ op: "goto_song", song: s.id })}
              />
            </Row>
          );
        })}
        <ListItem
          start={<Plus size={18} aria-hidden="true" />}
          title="曲を追加"
          onClick={() =>
            create("songs", {
              op: "song_add",
              name: newName("曲", live.songs.map((s) => s.name)),
              patch: live.position.patch,
            })
          }
        />
      </ListSection>
      {live.songs.length === 0 && (
        <EmptyState>曲を作ると、シーンの流れを順に踏んで進められる。</EmptyState>
      )}
      {live.position.song && (
        <Button variant="secondary" onClick={() => open({ op: "close_song" })}>
          曲を閉じて、シーンを並べる
        </Button>
      )}
    </>
  );

  const patchList = (
    <ListSection title="パッチ">
      {live.patches.map((p) => (
        <Row
          key={p.id}
          actions={
            <IconButton
              label={`${p.name} を編集`}
              icon={<Pencil size={18} aria-hidden="true" />}
              onClick={() => setDetail(p.id)}
            />
          }
        >
          <ListItem
            title={p.name}
            subtitle={<PatchGear patch={p} catalog={catalog} />}
            end={
              p.id === live.position.patch ? (
                <Chip tone="accent">今</Chip>
              ) : (
                `シーン ${p.scenes.length}`
              )
            }
            onClick={() => open({ op: "goto_patch", patch: p.id })}
          />
        </Row>
      ))}
      <ListItem
        start={<Plus size={18} aria-hidden="true" />}
        title="パッチを追加"
        onClick={() =>
          create("patches", {
            op: "patch_add",
            name: newName("パッチ", live.patches.map((p) => p.name)),
          })
        }
      />
    </ListSection>
  );

  return (
    <>
      <Modal
        open
        size="lg"
        onClose={onClose}
        title={
          shown ? (
            <span className="gear-modal-title">
              <BackButton onClick={() => setDetail(null)} />
              <span>{shown.name}</span>
            </span>
          ) : (
            "パッチと曲"
          )
        }
      >
        <div className="library-body">
          <ListDetail
            list={
              <div className="library-scroll nui-scroll">
                <Segmented
                  label="一覧の切り替え"
                  value={tab}
                  options={[
                    { value: "songs", label: "曲" },
                    { value: "patches", label: "パッチ" },
                  ]}
                  onChange={setTab}
                />
                {tab === "songs" ? songList : patchList}
              </div>
            }
            detail={
              shown ? (
                <div className="library-scroll nui-scroll" key={shown.id}>
                  {song && (
                    <SongDetail
                      song={song}
                      at={songAt}
                      live={live}
                      onOp={onOp}
                      onOpen={() => open({ op: "goto_song", song: song.id })}
                      onConfirm={setConfirm}
                    />
                  )}
                  {patch && (
                    <PatchDetail
                      patch={patch}
                      live={live}
                      onOp={onOp}
                      onOpen={() => open({ op: "goto_patch", patch: patch.id })}
                      onCopy={() =>
                        create("patches", {
                          op: "patch_add",
                          name: `${patch.name} のコピー`,
                          from: patch.id,
                        })
                      }
                      onEditScene={onEditScene}
                      onConfirm={setConfirm}
                    />
                  )}
                </div>
              ) : null
            }
          />
        </div>
      </Modal>
      <Modal
        open={confirm !== null}
        elevated
        size="sm"
        title={confirm?.title ?? ""}
        onClose={() => setConfirm(null)}
        footer={
          <>
            <Button variant="secondary" onClick={() => setConfirm(null)}>
              キャンセル
            </Button>
            <Button
              variant={confirm?.back ? "danger" : "primary"}
              onClick={() => {
                if (!confirm) return;
                onOp(confirm.op);
                if (confirm.back) setDetail(null);
                setConfirm(null);
              }}
            >
              {confirm?.action}
            </Button>
          </>
        }
      >
        <p className="settings-confirm-text">{confirm?.text}</p>
      </Modal>
    </>
  );
}
