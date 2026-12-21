import {
  Alert,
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
  TextField,
} from "@nuage/ui";
import { ArrowDown, ArrowUp, Copy, Pencil, Plus, Sliders, Trash2, X } from "lucide-react";
import { useMemo, useState } from "react";
import type { Connection, LiveState, PatchSummary, Song } from "./api";
import { ListDetail } from "./ListDetail";
import { getSceneColor } from "./liveColors";

type TabKind = "setlist" | "patches";

interface Props {
  live: LiveState;
  onSend: (cmd: Parameters<Connection["send"]>[0]) => void;
  onOpenPatchMidi: (patchId: string) => void;
  onClose: () => void;
}

export function PatchSetlistModal({ live, onSend, onOpenPatchMidi, onClose }: Props) {
  const [tab, setTab] = useState<TabKind>(live.position.song_id ? "setlist" : "patches");
  const [editSongId, setEditSongId] = useState<string | null>(null);
  const [editPatchId, setEditPatchId] = useState<string | null>(null);

  // 新規作成用入力
  const [newSongName, setNewSongName] = useState("");
  const [newSongPatchId, setNewSongPatchId] = useState(live.position.patch_id);
  const [newPatchName, setNewPatchName] = useState("");
  const [creatingSong, setCreatingSong] = useState(false);
  const [creatingPatch, setCreatingPatch] = useState(false);

  // 編集バッファ
  const editingSong: Song | null = useMemo(
    () => (editSongId ? live.songs.find((s) => s.id === editSongId) ?? null : null),
    [editSongId, live.songs],
  );
  const editingPatch: PatchSummary | null = useMemo(
    () => (editPatchId ? live.patches.find((p) => p.id === editPatchId) ?? null : null),
    [editPatchId, live.patches],
  );

  const [songNameDraft, setSongNameDraft] = useState("");
  const [patchNameDraft, setPatchNameDraft] = useState("");
  const [confirmDeletePatchId, setConfirmDeletePatchId] = useState<string | null>(null);

  const patchMap = useMemo(
    () => new Map(live.patches.map((p) => [p.id, p])),
    [live.patches],
  );
  const songMap = useMemo(
    () => new Map(live.songs.map((s) => [s.id, s])),
    [live.songs],
  );

  const activeSetlist = useMemo(
    () =>
      live.setlists.find((s) => s.id === live.position.setlist_id) ?? live.setlists[0],
    [live.position.setlist_id, live.setlists],
  );

  const orderedSongs = useMemo(() => {
    const ids = activeSetlist?.song_ids ?? live.songs.map((s) => s.id);
    return ids.map((id) => songMap.get(id)).filter((s): s is Song => Boolean(s));
  }, [activeSetlist, live.songs, songMap]);

  const openSongEditor = (s: Song) => {
    setSongNameDraft(s.name);
    setEditSongId(s.id);
    setEditPatchId(null);
  };

  const openPatchEditor = (p: PatchSummary) => {
    setPatchNameDraft(p.name);
    setConfirmDeletePatchId(null);
    setEditPatchId(p.id);
    setEditSongId(null);
  };

  const moveSongInSetlist = (index: number, delta: -1 | 1) => {
    const ids = orderedSongs.map((s) => s.id);
    const next = index + delta;
    if (next < 0 || next >= ids.length) return;
    [ids[index], ids[next]] = [ids[next], ids[index]];
    onSend({ t: "reorder_songs", song_ids: ids });
  };

  const moveFlowStep = (song: Song, index: number, delta: -1 | 1) => {
    const flow = [...song.flow];
    const next = index + delta;
    if (next < 0 || next >= flow.length) return;
    [flow[index], flow[next]] = [flow[next], flow[index]];
    onSend({ t: "set_song_flow", song_id: song.id, flow });
  };

  const removeFlowStep = (song: Song, index: number) => {
    if (song.flow.length <= 1) return;
    const flow = song.flow.filter((_, i) => i !== index);
    onSend({ t: "set_song_flow", song_id: song.id, flow });
  };

  const appendFlowStep = (song: Song, sceneId: string) => {
    onSend({ t: "set_song_flow", song_id: song.id, flow: [...song.flow, sceneId] });
  };

  const detailView = editingSong ? (
    <div className="live-modal-scroll nui-scroll">
      <Stack gap="md">
        <div className="live-edit-row">
          <TextField
            label="曲名"
            value={songNameDraft}
            onChange={(e) => setSongNameDraft(e.target.value)}
          />
          <Button
            variant="secondary"
            disabled={!songNameDraft.trim() || songNameDraft.trim() === editingSong.name}
            onClick={() =>
              onSend({
                t: "update_song",
                song_id: editingSong.id,
                name: songNameDraft.trim(),
              })
            }
          >
            保存
          </Button>
        </div>

        <SelectField
          label="使うパッチ"
          value={editingSong.patch_id}
          onChange={(e) =>
            onSend({
              t: "update_song",
              song_id: editingSong.id,
              patch_id: e.target.value,
            })
          }
        >
          {live.patches.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}（{p.scenes.length} シーン）
            </option>
          ))}
        </SelectField>

        <ListSection
          title="シーンの流れ"
          footer="同じシーンを何度でも追加できる。演奏時は左（上）から順に進む。"
        >
          {editingSong.flow.map((sid, idx) => {
            const p = patchMap.get(editingSong.patch_id);
            const sc = p?.scenes.find((x) => x.id === sid);
            const c = getSceneColor(sc?.color);
            return (
              <ListItem
                key={`${sid}-${idx}`}
                start={
                  <span className="flow-step-badge">
                    <span>{idx + 1}</span>
                    <span className="scene-chip-dot" style={{ backgroundColor: c.hex }} />
                  </span>
                }
                title={sc?.name ?? sid}
                end={
                  <div className="live-row-actions">
                    <IconButton
                      label="上へ"
                      icon={<ArrowUp size={15} aria-hidden="true" />}
                      disabled={idx === 0}
                      onClick={() => moveFlowStep(editingSong, idx, -1)}
                    />
                    <IconButton
                      label="下へ"
                      icon={<ArrowDown size={15} aria-hidden="true" />}
                      disabled={idx === editingSong.flow.length - 1}
                      onClick={() => moveFlowStep(editingSong, idx, 1)}
                    />
                    <IconButton
                      label="流れから外す"
                      icon={<X size={15} aria-hidden="true" />}
                      disabled={editingSong.flow.length <= 1}
                      onClick={() => removeFlowStep(editingSong, idx)}
                    />
                  </div>
                }
              />
            );
          })}
        </ListSection>

        <div className="live-flow-add-box">
          <div className="live-edit-caption">流れにシーンを追加</div>
          <div className="live-flow-scene-buttons">
            {(patchMap.get(editingSong.patch_id)?.scenes ?? []).map((sc) => {
              const c = getSceneColor(sc.color);
              return (
                <button
                  key={sc.id}
                  type="button"
                  className="scene-chip nui-pressable"
                  onClick={() => appendFlowStep(editingSong, sc.id)}
                >
                  <span className="scene-chip-dot" style={{ backgroundColor: c.hex }} />
                  <span>＋ {sc.name}</span>
                </button>
              );
            })}
          </div>
        </div>

        <div className="live-edit-danger">
          <Button
            variant="danger"
            onClick={() => {
              onSend({ t: "delete_song", song_id: editingSong.id });
              setEditSongId(null);
            }}
          >
            <Trash2 size={15} aria-hidden="true" />
            <span>この曲を削除</span>
          </Button>
        </div>
      </Stack>
    </div>
  ) : editingPatch ? (
    <div className="live-modal-scroll nui-scroll">
      <Stack gap="md">
        <div className="live-edit-row">
          <TextField
            label="パッチ名"
            value={patchNameDraft}
            onChange={(e) => setPatchNameDraft(e.target.value)}
          />
          <Button
            variant="secondary"
            disabled={!patchNameDraft.trim() || patchNameDraft.trim() === editingPatch.name}
            onClick={() =>
              onSend({
                t: "rename_patch",
                patch_id: editingPatch.id,
                name: patchNameDraft.trim(),
              })
            }
          >
            保存
          </Button>
        </div>

        <ListSection title="操作">
          <ListItem
            title="複製して新しいパッチを作る"
            subtitle="配線と全シーンをコピーして開く"
            start={<Copy size={16} aria-hidden="true" />}
            chevron
            onClick={() => {
              onSend({ t: "duplicate_patch", patch_id: editingPatch.id });
              onClose();
            }}
          />
          <ListItem
            title="このパッチの MIDI 上書き"
            subtitle="決めたシーンへ移動や機材の ON/OFF を割り当てる"
            start={<Sliders size={16} aria-hidden="true" />}
            chevron
            onClick={() => {
              onClose();
              onOpenPatchMidi(editingPatch.id);
            }}
          />
        </ListSection>

        {(() => {
          const usedSongs = live.songs.filter((s) => s.patch_id === editingPatch.id);
          const needConfirm = usedSongs.length > 0;
          const confirming = confirmDeletePatchId === editingPatch.id;
          return (
            <Stack gap="sm">
              {confirming && (
                <Alert tone="warn">
                  このパッチは曲（{usedSongs.map((s) => s.name).join("・")}）で使われている。削除するとこれらの曲も一緒に消える。
                </Alert>
              )}
              <div className="live-edit-danger">
                {confirming ? (
                  <div className="live-row-actions">
                    <Button
                      variant="secondary"
                      onClick={() => setConfirmDeletePatchId(null)}
                    >
                      キャンセル
                    </Button>
                    <Button
                      variant="danger"
                      onClick={() => {
                        onSend({
                          t: "delete_patch",
                          patch_id: editingPatch.id,
                          force: true,
                        });
                        setEditPatchId(null);
                      }}
                    >
                      曲ごと削除する
                    </Button>
                  </div>
                ) : (
                  <Button
                    variant="danger"
                    disabled={live.patches.length <= 1}
                    onClick={() => {
                      if (needConfirm) {
                        setConfirmDeletePatchId(editingPatch.id);
                      } else {
                        onSend({
                          t: "delete_patch",
                          patch_id: editingPatch.id,
                          force: false,
                        });
                        setEditPatchId(null);
                      }
                    }}
                  >
                    <Trash2 size={15} aria-hidden="true" />
                    <span>
                      {live.patches.length <= 1
                        ? "最後のパッチは削除できない"
                        : "このパッチを削除"}
                    </span>
                  </Button>
                )}
              </div>
            </Stack>
          );
        })()}
      </Stack>
    </div>
  ) : null;

  const modalTitle = editingSong ? (
    <span className="gear-modal-title">
      <BackButton onClick={() => setEditSongId(null)} />
      <span>曲の編集: {editingSong.name}</span>
    </span>
  ) : editingPatch ? (
    <span className="gear-modal-title">
      <BackButton onClick={() => setEditPatchId(null)} />
      <span>パッチの編集: {editingPatch.name}</span>
    </span>
  ) : (
    "パッチとセットリスト"
  );

  return (
    <Modal open size="md" title={modalTitle} onClose={onClose}>
      <div className="live-modal-body">
        {!editingSong && !editingPatch && (
          <div className="live-modal-tabs">
            <Segmented
              label="切り替え"
              value={tab}
              onChange={(v) => setTab(v)}
              options={[
                { value: "setlist", label: `セットリスト (${orderedSongs.length})` },
                { value: "patches", label: `パッチ (${live.patches.length})` },
              ]}
            />
          </div>
        )}

        <ListDetail
          list={
            <div className="live-modal-scroll nui-scroll">
              {tab === "setlist" ? (
                <Stack gap="md">
                  {orderedSongs.length === 0 ? (
                    <EmptyState>セットリストに曲が無い。</EmptyState>
                  ) : (
                    <ListSection title={activeSetlist?.name ?? "セットリスト"}>
                      {orderedSongs.map((s, idx) => {
                        const p = patchMap.get(s.patch_id);
                        const isActive = live.position.song_id === s.id;
                        return (
                          <ListItem
                            key={s.id}
                            selected={isActive}
                            title={
                              <button
                                type="button"
                                className="live-row-select-btn nui-pressable"
                                aria-pressed={isActive}
                                onClick={() => {
                                  onSend({ t: "select_song", song_id: s.id, flow_index: 0 });
                                  onClose();
                                }}
                              >
                                <span className="live-row-select-title">{s.name}</span>
                                <span className="live-row-select-sub">
                                  {p?.name ?? s.patch_id} · {s.flow.length} 場面
                                </span>
                              </button>
                            }
                            end={
                              <div className="live-row-actions">
                                {isActive && <Chip tone="accent">選択中</Chip>}
                                <IconButton
                                  label="上へ"
                                  icon={<ArrowUp size={15} aria-hidden="true" />}
                                  disabled={idx === 0}
                                  onClick={() => moveSongInSetlist(idx, -1)}
                                />
                                <IconButton
                                  label="下へ"
                                  icon={<ArrowDown size={15} aria-hidden="true" />}
                                  disabled={idx === orderedSongs.length - 1}
                                  onClick={() => moveSongInSetlist(idx, 1)}
                                />
                                <IconButton
                                  label={`${s.name} を編集`}
                                  icon={<Pencil size={15} aria-hidden="true" />}
                                  onClick={() => openSongEditor(s)}
                                />
                              </div>
                            }
                          />
                        );
                      })}
                    </ListSection>
                  )}

                  {creatingSong ? (
                    <div className="live-create-box">
                      <TextField
                        label="新しい曲名"
                        placeholder="例: Encore"
                        value={newSongName}
                        onChange={(e) => setNewSongName(e.target.value)}
                      />
                      <SelectField
                        label="使うパッチ"
                        value={newSongPatchId}
                        onChange={(e) => setNewSongPatchId(e.target.value)}
                      >
                        {live.patches.map((p) => (
                          <option key={p.id} value={p.id}>
                            {p.name}
                          </option>
                        ))}
                      </SelectField>
                      <div className="live-row-actions">
                        <Button variant="secondary" onClick={() => setCreatingSong(false)}>
                          キャンセル
                        </Button>
                        <Button
                          disabled={!newSongName.trim()}
                          onClick={() => {
                            onSend({
                              t: "create_song",
                              name: newSongName.trim(),
                              patch_id: newSongPatchId,
                            });
                            setNewSongName("");
                            setCreatingSong(false);
                          }}
                        >
                          曲を追加
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <Button
                      variant="secondary"
                      onClick={() => {
                        setNewSongPatchId(live.position.patch_id);
                        setCreatingSong(true);
                      }}
                    >
                      <Plus size={16} aria-hidden="true" />
                      <span>曲を追加</span>
                    </Button>
                  )}
                </Stack>
              ) : (
                <Stack gap="md">
                  <ListSection title="ボード（パッチ）一覧">
                    {live.patches.map((p) => {
                      const isActive =
                        live.position.patch_id === p.id && !live.position.song_id;
                      const isSongUsing =
                        live.position.patch_id === p.id && Boolean(live.position.song_id);
                      return (
                        <ListItem
                          key={p.id}
                          selected={isActive || isSongUsing}
                          title={
                            <button
                              type="button"
                              className="live-row-select-btn nui-pressable"
                              aria-pressed={isActive || isSongUsing}
                              onClick={() => {
                                onSend({ t: "select_patch", patch_id: p.id });
                                onClose();
                              }}
                            >
                              <span className="live-row-select-title">{p.name}</span>
                              <span className="live-row-select-sub">
                                {p.scenes.length} シーン · {p.nodes.length} 機材
                              </span>
                            </button>
                          }
                          end={
                            <div className="live-row-actions">
                              {isActive && <Chip tone="accent">開いている</Chip>}
                              {isSongUsing && <Chip tone="neutral">曲で使用中</Chip>}
                              <IconButton
                                label={`${p.name} を編集`}
                                icon={<Pencil size={15} aria-hidden="true" />}
                                onClick={() => openPatchEditor(p)}
                              />
                            </div>
                          }
                        />
                      );
                    })}
                  </ListSection>

                  {creatingPatch ? (
                    <div className="live-create-box">
                      <TextField
                        label="新しいパッチ名"
                        placeholder="例: Acoustic Board"
                        value={newPatchName}
                        onChange={(e) => setNewPatchName(e.target.value)}
                      />
                      <div className="live-row-actions">
                        <Button variant="secondary" onClick={() => setCreatingPatch(false)}>
                          キャンセル
                        </Button>
                        <Button
                          disabled={!newPatchName.trim()}
                          onClick={() => {
                            onSend({ t: "create_patch", name: newPatchName.trim() });
                            setNewPatchName("");
                            setCreatingPatch(false);
                            onClose();
                          }}
                        >
                          作成して開く
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <Button variant="secondary" onClick={() => setCreatingPatch(true)}>
                      <Plus size={16} aria-hidden="true" />
                      <span>新しいパッチを作る</span>
                    </Button>
                  )}
                </Stack>
              )}
            </div>
          }
          detail={detailView}
        />
      </div>
    </Modal>
  );
}
