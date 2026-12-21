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
import { useT } from "./i18n/t";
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
  const t = useT();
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
            label={t("patchSetlist.song.nameLabel")}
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
            {t("patchSetlist.action.saveLabel")}
          </Button>
        </div>

        <SelectField
          label={t("patchSetlist.song.patchLabel")}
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
              {t("patchSetlist.song.patchOptionLabel", {
                name: p.name,
                count: String(p.scenes.length),
              })}
            </option>
          ))}
        </SelectField>

        <ListSection
          title={t("patchSetlist.song.flowTitle")}
          footer={t("patchSetlist.song.flowNote")}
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
                      label={t("patchSetlist.action.moveUpAriaLabel")}
                      icon={<ArrowUp size={15} aria-hidden="true" />}
                      disabled={idx === 0}
                      onClick={() => moveFlowStep(editingSong, idx, -1)}
                    />
                    <IconButton
                      label={t("patchSetlist.action.moveDownAriaLabel")}
                      icon={<ArrowDown size={15} aria-hidden="true" />}
                      disabled={idx === editingSong.flow.length - 1}
                      onClick={() => moveFlowStep(editingSong, idx, 1)}
                    />
                    <IconButton
                      label={t("patchSetlist.song.removeFlowStepAriaLabel")}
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
          <div className="live-edit-caption">{t("patchSetlist.song.addFlowStepTitle")}</div>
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
                  <span>{t("patchSetlist.song.addFlowStepButtonLabel", { name: sc.name })}</span>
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
            <span>{t("patchSetlist.song.deleteLabel")}</span>
          </Button>
        </div>
      </Stack>
    </div>
  ) : editingPatch ? (
    <div className="live-modal-scroll nui-scroll">
      <Stack gap="md">
        <div className="live-edit-row">
          <TextField
            label={t("patchSetlist.patch.nameLabel")}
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
            {t("patchSetlist.action.saveLabel")}
          </Button>
        </div>

        <ListSection title={t("patchSetlist.patch.actionsTitle")}>
          <ListItem
            title={t("patchSetlist.patch.duplicateTitle")}
            subtitle={t("patchSetlist.patch.duplicateSubtitle")}
            start={<Copy size={16} aria-hidden="true" />}
            chevron
            onClick={() => {
              onSend({ t: "duplicate_patch", patch_id: editingPatch.id });
              onClose();
            }}
          />
          <ListItem
            title={t("patchSetlist.patch.midiOverrideTitle")}
            subtitle={t("patchSetlist.patch.midiOverrideSubtitle")}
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
                  {t("patchSetlist.patch.deleteConfirmText", {
                    songs: usedSongs.map((s) => s.name).join("・"),
                  })}
                </Alert>
              )}
              <div className="live-edit-danger">
                {confirming ? (
                  <div className="live-row-actions">
                    <Button
                      variant="secondary"
                      onClick={() => setConfirmDeletePatchId(null)}
                    >
                      {t("common.action.cancel")}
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
                      {t("patchSetlist.patch.deleteWithSongsLabel")}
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
                        ? t("patchSetlist.patch.cannotDeleteLastLabel")
                        : t("patchSetlist.patch.deleteLabel")}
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
      <span>{t("patchSetlist.song.editTitle", { name: editingSong.name })}</span>
    </span>
  ) : editingPatch ? (
    <span className="gear-modal-title">
      <BackButton onClick={() => setEditPatchId(null)} />
      <span>{t("patchSetlist.patch.editTitle", { name: editingPatch.name })}</span>
    </span>
  ) : (
    t("patchSetlist.title")
  );

  return (
    <Modal open size="md" title={modalTitle} onClose={onClose}>
      <div className="live-modal-body">
        {!editingSong && !editingPatch && (
          <div className="live-modal-tabs">
            <Segmented
              label={t("patchSetlist.tabs.ariaLabel")}
              value={tab}
              onChange={(v) => setTab(v)}
              options={[
                {
                  value: "setlist",
                  label: t("patchSetlist.tabs.setlistLabel", {
                    count: String(orderedSongs.length),
                  }),
                },
                {
                  value: "patches",
                  label: t("patchSetlist.tabs.patchesLabel", {
                    count: String(live.patches.length),
                  }),
                },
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
                    <EmptyState>{t("patchSetlist.setlist.emptyText")}</EmptyState>
                  ) : (
                    <ListSection title={activeSetlist?.name ?? t("patchSetlist.setlist.defaultTitle")}>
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
                                  {t("patchSetlist.setlist.songSubtitle", {
                                    patch: p?.name ?? s.patch_id,
                                    count: String(s.flow.length),
                                  })}
                                </span>
                              </button>
                            }
                            end={
                              <div className="live-row-actions">
                                {isActive && (
                                  <Chip tone="accent">
                                    {t("patchSetlist.setlist.activeChipLabel")}
                                  </Chip>
                                )}
                                <IconButton
                                  label={t("patchSetlist.action.moveUpAriaLabel")}
                                  icon={<ArrowUp size={15} aria-hidden="true" />}
                                  disabled={idx === 0}
                                  onClick={() => moveSongInSetlist(idx, -1)}
                                />
                                <IconButton
                                  label={t("patchSetlist.action.moveDownAriaLabel")}
                                  icon={<ArrowDown size={15} aria-hidden="true" />}
                                  disabled={idx === orderedSongs.length - 1}
                                  onClick={() => moveSongInSetlist(idx, 1)}
                                />
                                <IconButton
                                  label={t("patchSetlist.action.editItemAriaLabel", {
                                    name: s.name,
                                  })}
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
                        label={t("patchSetlist.song.createNameLabel")}
                        placeholder={t("patchSetlist.song.createNamePlaceholder")}
                        value={newSongName}
                        onChange={(e) => setNewSongName(e.target.value)}
                      />
                      <SelectField
                        label={t("patchSetlist.song.patchLabel")}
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
                          {t("common.action.cancel")}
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
                          {t("patchSetlist.song.addLabel")}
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
                      <span>{t("patchSetlist.song.addLabel")}</span>
                    </Button>
                  )}
                </Stack>
              ) : (
                <Stack gap="md">
                  <ListSection title={t("patchSetlist.patches.listTitle")}>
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
                                {t("patchSetlist.patches.patchSubtitle", {
                                  scenes: String(p.scenes.length),
                                  nodes: String(p.nodes.length),
                                })}
                              </span>
                            </button>
                          }
                          end={
                            <div className="live-row-actions">
                              {isActive && (
                                <Chip tone="accent">
                                  {t("patchSetlist.patches.activeChipLabel")}
                                </Chip>
                              )}
                              {isSongUsing && (
                                <Chip tone="neutral">
                                  {t("patchSetlist.patches.songUsingChipLabel")}
                                </Chip>
                              )}
                              <IconButton
                                label={t("patchSetlist.action.editItemAriaLabel", {
                                  name: p.name,
                                })}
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
                        label={t("patchSetlist.patch.createNameLabel")}
                        placeholder={t("patchSetlist.patch.createNamePlaceholder")}
                        value={newPatchName}
                        onChange={(e) => setNewPatchName(e.target.value)}
                      />
                      <div className="live-row-actions">
                        <Button variant="secondary" onClick={() => setCreatingPatch(false)}>
                          {t("common.action.cancel")}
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
                          {t("patchSetlist.patch.createSubmitLabel")}
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <Button variant="secondary" onClick={() => setCreatingPatch(true)}>
                      <Plus size={16} aria-hidden="true" />
                      <span>{t("patchSetlist.patch.createButtonLabel")}</span>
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
