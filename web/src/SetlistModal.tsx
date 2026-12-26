import {
  BackButton,
  Button,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  Modal,
  TextField,
} from "@nuage/ui";
import { Copy, FilePlus, Pencil, Plus, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, Live, LiveOp, PatchInfo, Setlist } from "./api";
import { GearPreview } from "./GearBrowser";
import { useT } from "./i18n/t";
import { formatNumber, patchOf, setlistOf } from "./live";
import { CommitTextField } from "./ui/CommitTextField";
import { ListActionItem } from "./ui/ListActionItem";
import { SortableList } from "./ui/SortableList";
import "./live.css";

/** 右列に表示する場所: すべてのパッチか、セットリスト 1 つ */
type Page = { kind: "all" } | { kind: "setlist"; id: string };

/** 切り替え先の位置（サーバーの返事が来る前に別の行を押し直す判定に使う） */
type Dest = { kind: "patch"; patch: string } | { kind: "setlist"; setlist: string; at: number };

const sameDest = (a: Dest, b: Dest): boolean =>
  a.kind === "patch"
    ? b.kind === "patch" && a.patch === b.patch
    : b.kind === "setlist" && a.setlist === b.setlist && a.at === b.at;

const destOfLive = (live: Live): Dest =>
  live.position.setlist
    ? { kind: "setlist", setlist: live.position.setlist, at: live.position.at }
    : { kind: "patch", patch: live.position.patch };

interface Props {
  live: Live;
  catalog: Catalog;
  onOp: (op: LiveOp) => void;
  onClose: () => void;
}

interface Confirm {
  title: string;
  /** 消すものの名前 */
  text: string;
  /** ほかに知らせることがあるときだけ */
  note?: string;
  action: string;
  op: LiveOp;
}

/** 狭い画面（1 列スライド表示）かどうかを追う */
function useIsNarrow(): boolean {
  const query = "(max-width: 679px)";
  const [narrow, setNarrow] = useState(
    () => typeof window !== "undefined" && window.matchMedia(query).matches,
  );
  useEffect(() => {
    const mql = window.matchMedia(query);
    const onChange = (e: MediaQueryListEvent) => setNarrow(e.matches);
    setNarrow(mql.matches);
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, []);
  return narrow;
}

/** 「N」が付いた、まだ使っていない名前 */
function newName(format: (n: number) => string, used: string[]): string {
  let n = used.length + 1;
  while (used.includes(format(n))) n++;
  return format(n);
}

/** パッチの機材を並べた小さな見本 */
function PatchGear({ patch, catalog }: { patch: PatchInfo; catalog: Catalog }) {
  const products = patch.nodes.flatMap((n) => catalog.products.find((p) => p.id === n.kind) ?? []);
  return (
    <span className="library-gear" aria-hidden="true">
      {products.map((p, i) => (
        <span key={i} className="library-gear-item">
          <GearPreview product={p} stageW={32} stageH={38} />
        </span>
      ))}
    </span>
  );
}

/** パッチを使っているセットリストの名前（行の下に出す） */
function usedIn(live: Live, patch: string): string[] {
  return live.setlists.filter((l) => l.patches.includes(patch)).map((l) => l.name);
}

/** パッチ名の変更ダイアログ（下の操作バーから開く） */
function RenamePatchModal({
  patch,
  onSubmit,
  onClose,
}: {
  patch: PatchInfo | null;
  onSubmit: (id: string, name: string) => void;
  onClose: () => void;
}) {
  const t = useT();
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [prevId, setPrevId] = useState<string | null>(patch?.id ?? null);
  const [text, setText] = useState(patch?.name ?? "");

  // Modal が open になる最初の描画で既に名前を入れておき、initialFocusRef 経由のフォーカス＋全選択を確実に効かせる
  if (patch && patch.id !== prevId) {
    setPrevId(patch.id);
    setText(patch.name);
  } else if (!patch && prevId !== null) {
    setPrevId(null);
  }

  const trimmed = text.trim();
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!patch || !trimmed) return;
    if (trimmed !== patch.name) onSubmit(patch.id, trimmed);
    onClose();
  };

  return (
    <Modal
      open={patch !== null}
      elevated
      size="sm"
      initialFocusRef={inputRef}
      title={t("setlist.patch.rename.title")}
      onClose={onClose}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.action.cancel")}
          </Button>
          <Button type="submit" form="rename-patch-form" disabled={!trimmed}>
            {t("setlist.patch.rename.submitLabel")}
          </Button>
        </>
      }
    >
      <form id="rename-patch-form" onSubmit={submit}>
        <TextField
          ref={inputRef}
          label={t("setlist.patch.rename.nameLabel")}
          value={text}
          maxLength={40}
          onFocus={(e) => e.currentTarget.select()}
          onChange={(e) => setText(e.target.value)}
        />
      </form>
    </Modal>
  );
}

/**
 * パッチとセットリストの一覧・編集。
 * 広い画面は左に「すべてのパッチ」とセットリスト、右に番号付きパッチの 2 列。
 * 狭い画面は左の列から右の列へ 1 段ずつ進む。行を押すと音が切り替わり、一覧は開いたままにする
 */
export function SetlistModal({ live, catalog, onOp, onClose }: Props) {
  const t = useT();
  const isNarrow = useIsNarrow();
  // 今いる場所（開いているセットリスト、無ければすべてのパッチ）から始める
  const [page, setPage] = useState<Page>(
    live.position.setlist ? { kind: "setlist", id: live.position.setlist } : { kind: "all" },
  );
  // 狭い画面で右の列を出しているか
  const [showDetail, setShowDetail] = useState(true);
  const [adding, setAdding] = useState(false);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [renamingPatch, setRenamingPatch] = useState<PatchInfo | null>(null);

  // 切り替え要求を送ってからサーバーの返事が来るまでの行き先を控える
  const pendingDestRef = useRef<Dest | null>(null);
  useEffect(() => {
    const pending = pendingDestRef.current;
    if (!pending) return;
    if (sameDest(pending, destOfLive(live))) {
      pendingDestRef.current = null;
      return;
    }
    const missing =
      pending.kind === "patch"
        ? !live.patches.some((p) => p.id === pending.patch)
        : !live.setlists.find((l) => l.id === pending.setlist)?.patches[pending.at];
    if (missing) pendingDestRef.current = null;
  }, [live.patches, live.setlists, live.position.patch, live.position.setlist, live.position.at]);

  // 作ったセットリストの id はサーバーが決めるので、一覧に増えたらそれを開く
  const waiting = useRef<string[] | null>(null);
  useEffect(() => {
    const known = waiting.current;
    if (!known) return;
    const made = live.setlists.find((x) => !known.includes(x.id));
    if (!made) return;
    waiting.current = null;
    setPage({ kind: "setlist", id: made.id });
    setAdding(false);
    setShowDetail(true);
  }, [live]);

  const setlist: Setlist | undefined =
    page.kind === "setlist" ? live.setlists.find((l) => l.id === page.id) : undefined;
  const activePage: Page = page.kind === "setlist" && !setlist ? { kind: "all" } : page;

  const newPatchName = () =>
    newName(
      (n) => t("setlist.newPatchNameText", { number: String(n) }),
      live.patches.map((p) => p.name),
    );

  const selectPage = (next: Page) => {
    setPage(next);
    setAdding(false);
    setShowDetail(true);
  };

  const selectedPatch = patchOf(live);
  const selectedUsed = selectedPatch ? usedIn(live, selectedPatch.id) : [];
  const currentSetlist = setlistOf(live);

  // 表示中の列と操作バーの番号を揃える。別のセットリストを開いているときは元のセットリスト名を添える
  let actionBarNumber = "1";
  let actionBarSetlist: string | undefined;
  if (selectedPatch) {
    if (activePage.kind === "all") {
      const idx = live.patches.findIndex((p) => p.id === selectedPatch.id);
      actionBarNumber = formatNumber(Math.max(0, idx));
    } else if (currentSetlist && live.position.setlist === activePage.id) {
      actionBarNumber = formatNumber(live.position.at);
    } else if (currentSetlist) {
      actionBarNumber = formatNumber(live.position.at);
      actionBarSetlist = currentSetlist.name;
    } else {
      const idx = live.patches.findIndex((p) => p.id === selectedPatch.id);
      actionBarNumber = formatNumber(Math.max(0, idx));
    }
  }

  const leftHidden = isNarrow && showDetail;
  const rightHidden = isNarrow && !showDetail;

  const sidebar = (
    <div className="library-sidebar nui-scroll">
      <ListSection>
        <ListItem
          selected={activePage.kind === "all"}
          title={t("setlist.allPatchesLabel")}
          subtitle={t("setlist.allCountText", { count: String(live.patches.length) })}
          chevron
          onClick={() => selectPage({ kind: "all" })}
        />
      </ListSection>
      <ListSection title={t("setlist.setlistsTitle")}>
        {live.setlists.map((l) => (
          <ListItem
            key={l.id}
            selected={activePage.kind === "setlist" && activePage.id === l.id}
            title={l.name}
            subtitle={t("setlist.patchCountText", { count: String(l.patches.length) })}
            chevron
            onClick={() => selectPage({ kind: "setlist", id: l.id })}
          />
        ))}
        <ListItem
          start={<Plus size={18} aria-hidden="true" />}
          title={t("setlist.addLabel")}
          onClick={() => {
            waiting.current = live.setlists.map((l) => l.id);
            onOp({
              op: "setlist_add",
              name: newName(
                (n) => t("setlist.newNameText", { number: String(n) }),
                live.setlists.map((l) => l.name),
              ),
            });
          }}
        />
      </ListSection>
      {live.setlists.length === 0 && <EmptyState>{t("setlist.emptyText")}</EmptyState>}
    </div>
  );

  const allPatchesContent = (
    <>
      <div className="library-heading">
        <span className="library-back">
          <BackButton onClick={() => setShowDetail(false)} />
        </span>
        <strong className="library-heading-title">{t("setlist.allPatchesLabel")}</strong>
        <span className="library-heading-count">
          {t("setlist.allCountText", { count: String(live.patches.length) })}
        </span>
      </div>
      <div className="library-scroll nui-scroll">
        <ListSection>
          {live.patches.map((p, i) => {
            const used = usedIn(live, p.id);
            const isCurrent = p.id === live.position.patch;
            return (
              <ListActionItem
                key={p.id}
                selected={isCurrent}
                start={<span className="library-number">{formatNumber(i)}</span>}
                title={
                  <span className={isCurrent && live.draft ? "library-patch-draft" : undefined}>
                    {p.name}
                  </span>
                }
                subtitle={
                  <span className="library-patch-sub">
                    <PatchGear patch={p} catalog={catalog} />
                    {used.length > 0 && <span className="library-used">{used.join(" · ")}</span>}
                  </span>
                }
                // 最後の行き先と同じ再タップだけ抑える（セットリスト中から抜ける場合や切り替え中の押し直しは通す）
                onClick={() => {
                  const next: Dest = { kind: "patch", patch: p.id };
                  const current = pendingDestRef.current ?? destOfLive(live);
                  if (!sameDest(current, next)) {
                    pendingDestRef.current = next;
                    onOp({ op: "goto_patch", patch: p.id });
                  }
                }}
              />
            );
          })}
          <ListItem
            start={<FilePlus size={18} aria-hidden="true" />}
            title={t("setlist.addPatchLabel")}
            onClick={() => onOp({ op: "patch_add", name: newPatchName() })}
          />
        </ListSection>
      </div>
    </>
  );

  const setlistContent = setlist ? (
    <>
      <div className="library-heading">
        <span className="library-back">
          <BackButton onClick={() => setShowDetail(false)} />
        </span>
        <CommitTextField
          className="library-title-field"
          label={t("setlist.detail.nameLabel")}
          hideLabel
          value={setlist.name}
          onCommit={(name) => onOp({ op: "setlist_rename", id: setlist.id, name })}
        />
        <IconButton
          label={t("setlist.detail.removeLabel")}
          icon={<Trash2 size={20} aria-hidden="true" />}
          variant="danger"
          onClick={() =>
            setConfirm({
              title: t("setlist.detail.remove.title"),
              text: t("setlist.remove.nameText", { name: setlist.name }),
              action: t("setlist.detail.remove.submitLabel"),
              op: { op: "setlist_remove", id: setlist.id },
            })
          }
        />
      </div>
      <div className="library-scroll nui-scroll" key={setlist.id}>
        <ListSection>
          <SortableList
            items={setlist.patches}
            keyOf={(id, i) => `${i}:${id}`}
            handleLabel={(id) =>
              t("sort.handleAriaLabel", { name: patchOf(live, id)?.name ?? id })
            }
            onMove={(from, to) => {
              if (
                pendingDestRef.current?.kind === "setlist" &&
                pendingDestRef.current.setlist === setlist.id
              ) {
                pendingDestRef.current = null;
              }
              onOp({ op: "setlist_move", id: setlist.id, from, to });
            }}
          >
            {(id, i, sortable) => {
              const p = patchOf(live, id);
              const name = p?.name ?? id;
              const playing = live.position.setlist === setlist.id && live.position.at === i;
              return (
                <ListActionItem
                  sortable={sortable}
                  selected={playing}
                  start={<span className="library-number">{formatNumber(i)}</span>}
                  title={
                    <span className={playing && live.draft ? "library-patch-draft" : undefined}>
                      {name}
                    </span>
                  }
                  subtitle={
                    p ? (
                      <span className="library-patch-sub">
                        <PatchGear patch={p} catalog={catalog} />
                        <span className="library-used">
                          {p.scenes.map((s) => s.name).join(" · ")}
                        </span>
                      </span>
                    ) : undefined
                  }
                  // 最後の行き先と同じ再タップで先頭シーンへ戻さない（切り替え中の押し直しは通す）
                  onClick={() => {
                    const next: Dest = { kind: "setlist", setlist: setlist.id, at: i };
                    const current = pendingDestRef.current ?? destOfLive(live);
                    if (!sameDest(current, next)) {
                      pendingDestRef.current = next;
                      onOp({ op: "goto_setlist", setlist: setlist.id, at: i });
                    }
                  }}
                  actions={
                    <IconButton
                      label={t("setlist.detail.dropAriaLabel", { name })}
                      icon={<X size={16} aria-hidden="true" />}
                      onClick={() => {
                        if (
                          pendingDestRef.current?.kind === "setlist" &&
                          pendingDestRef.current.setlist === setlist.id
                        ) {
                          pendingDestRef.current = null;
                        }
                        onOp({ op: "setlist_drop", id: setlist.id, at: i });
                      }}
                    />
                  }
                />
              );
            }}
          </SortableList>
          <ListItem
            start={<Plus size={18} aria-hidden="true" />}
            title={t("setlist.detail.addPatchLabel")}
            onClick={() => setAdding((v) => !v)}
          />
        </ListSection>
        {setlist.patches.length === 0 && !adding && (
          <EmptyState>{t("setlist.detail.emptyText")}</EmptyState>
        )}
        {adding && (
          <div className="library-add-panel">
            <div className="section-caption">{t("setlist.detail.addPatchTitle")}</div>
            <div className="inspector-chips">
              <Button
                size="sm"
                icon={<FilePlus size={14} aria-hidden="true" />}
                onClick={() =>
                  onOp({ op: "patch_add", name: newPatchName(), setlist: setlist.id })
                }
              >
                {t("setlist.detail.addBlankLabel")}
              </Button>
              {live.patches.map((p) => (
                <Button
                  key={p.id}
                  size="sm"
                  variant="secondary"
                  icon={<Plus size={14} aria-hidden="true" />}
                  onClick={() => onOp({ op: "setlist_push", id: setlist.id, patch: p.id })}
                >
                  {p.name}
                </Button>
              ))}
            </div>
          </div>
        )}
      </div>
    </>
  ) : null;

  return (
    <>
      <Modal open size="lg" onClose={onClose} title={t("setlist.title")}>
        <div className="library-body" data-detail={showDetail ? "true" : "false"}>
          <div className="library-columns">
            <div
              className="library-col-left"
              inert={leftHidden || undefined}
              aria-hidden={leftHidden || undefined}
            >
              {sidebar}
            </div>
            <div
              className="library-col-right"
              inert={rightHidden || undefined}
              aria-hidden={rightHidden || undefined}
            >
              {activePage.kind === "setlist" && setlistContent ? setlistContent : allPatchesContent}
              {selectedPatch && (
                <div className="library-action-bar">
                  <div className="library-selected">
                    {actionBarSetlist && (
                      <span className="library-selected-where">{actionBarSetlist}</span>
                    )}
                    <span className="library-selected-main">
                      <span className="patch-number">{actionBarNumber}</span>
                      <span
                        className={`library-selected-name ${live.draft ? "library-patch-draft" : ""}`}
                      >
                        {selectedPatch.name}
                      </span>
                    </span>
                  </div>
                  <div className="library-action-buttons">
                    <Button
                      size="sm"
                      variant="secondary"
                      icon={<Pencil size={16} aria-hidden="true" />}
                      aria-label={t("setlist.patch.renameAriaLabel", { name: selectedPatch.name })}
                      onClick={() => setRenamingPatch(selectedPatch)}
                    >
                      <span className="library-action-label">{t("setlist.patch.renameLabel")}</span>
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      icon={<Copy size={16} aria-hidden="true" />}
                      aria-label={t("setlist.patch.copyAriaLabel", { name: selectedPatch.name })}
                      onClick={() =>
                        onOp({
                          op: "patch_add",
                          name: t("setlist.patch.copyNameText", { name: selectedPatch.name }),
                          from: selectedPatch.id,
                        })
                      }
                    >
                      <span className="library-action-label">{t("setlist.patch.copyLabel")}</span>
                    </Button>
                    <Button
                      size="sm"
                      variant="danger"
                      icon={<Trash2 size={16} aria-hidden="true" />}
                      aria-label={t("setlist.patch.removeAriaLabel", { name: selectedPatch.name })}
                      disabled={live.patches.length === 1}
                      onClick={() =>
                        setConfirm({
                          title: t("setlist.patch.remove.title"),
                          text: t("setlist.remove.nameText", { name: selectedPatch.name }),
                          note:
                            selectedUsed.length > 0
                              ? t("setlist.patch.remove.usedText", {
                                  setlists: selectedUsed.join("、"),
                                })
                              : undefined,
                          action: t("setlist.patch.remove.submitLabel"),
                          op: {
                            op: "patch_remove",
                            id: selectedPatch.id,
                            with_setlists: selectedUsed.length > 0,
                          },
                        })
                      }
                    >
                      <span className="library-action-label">{t("setlist.patch.removeLabel")}</span>
                    </Button>
                  </div>
                </div>
              )}
            </div>
          </div>
        </div>
      </Modal>
      <RenamePatchModal
        patch={renamingPatch}
        onSubmit={(id, name) => onOp({ op: "patch_rename", id, name })}
        onClose={() => setRenamingPatch(null)}
      />
      <Modal
        open={confirm !== null}
        elevated
        size="sm"
        title={confirm?.title ?? ""}
        onClose={() => setConfirm(null)}
        footer={
          <>
            <Button variant="secondary" onClick={() => setConfirm(null)}>
              {t("common.action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                if (!confirm) return;
                if (
                  confirm.op.op === "patch_remove" ||
                  confirm.op.op === "setlist_remove"
                ) {
                  pendingDestRef.current = null;
                }
                onOp(confirm.op);
                // 消したセットリストからはすべてのパッチへ戻す（狭い画面は一覧へ戻る）
                if (confirm.op.op === "setlist_remove") {
                  setPage({ kind: "all" });
                  setShowDetail(false);
                }
                setConfirm(null);
              }}
            >
              {confirm?.action}
            </Button>
          </>
        }
      >
        <p className="settings-confirm-text">{confirm?.text}</p>
        {confirm?.note && <p className="settings-confirm-note">{confirm.note}</p>}
      </Modal>
    </>
  );
}
