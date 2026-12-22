import {
  BackButton,
  Button,
  Chip,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  Modal,
  useToast,
} from "@nuage/ui";
import { FilePlus, Library, Pencil, Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, Live, LiveOp, PatchInfo, Setlist } from "./api";
import { GearPreview } from "./GearBrowser";
import { useT } from "./i18n/t";
import { ListDetail } from "./ListDetail";
import { CommitTextField } from "./ui/CommitTextField";
import { ListActionItem } from "./ui/ListActionItem";
import { SortableList } from "./ui/SortableList";
import "./live.css";

/** 右（狭い画面では重ねて）に開く中身: すべてのパッチか、セットリスト 1 つ */
type Page = { kind: "all" } | { kind: "setlist"; id: string };

interface Props {
  live: Live;
  catalog: Catalog;
  onOp: (op: LiveOp) => void;
  onClose: () => void;
}

interface Confirm {
  title: string;
  text: string;
  action: string;
  op: LiveOp;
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
          <GearPreview product={p} stageW={40} stageH={48} align="center" />
        </span>
      ))}
    </span>
  );
}

/** セットリストの中身: パッチを演奏順に並べ、「≡」で並べ替える */
function SetlistDetail({
  setlist,
  live,
  onOp,
  onOpen,
  onEditPatch,
  onAddBlank,
  onConfirm,
}: {
  setlist: Setlist;
  live: Live;
  onOp: (op: LiveOp) => void;
  onOpen: (at: number) => void;
  onEditPatch: (id: string) => void;
  onAddBlank: () => void;
  onConfirm: (c: Confirm) => void;
}) {
  const t = useT();
  const toast = useToast();
  const [adding, setAdding] = useState(false);
  const nameOf = (id: string) => live.patches.find((p) => p.id === id)?.name ?? id;
  return (
    <div className="settings-stack">
      <CommitTextField
        label={t("setlist.detail.nameLabel")}
        value={setlist.name}
        onCommit={(name) => onOp({ op: "setlist_rename", id: setlist.id, name })}
      />
      <ListSection
        title={t("setlist.detail.orderTitle")}
        footer={setlist.patches.length === 0 ? t("setlist.detail.emptyNote") : undefined}
      >
        <SortableList
          items={setlist.patches}
          keyOf={(id, i) => `${i}:${id}`}
          handleLabel={(id) => t("sort.handleAriaLabel", { name: nameOf(id) })}
          onMove={(from, to) => onOp({ op: "setlist_move", id: setlist.id, from, to })}
        >
          {(id, i, sortable) => {
            const name = nameOf(id);
            const playing = live.position.setlist === setlist.id && live.position.at === i;
            return (
              <ListActionItem
                sortable={sortable}
                selected={playing}
                start={<span className="library-number">{i + 1}</span>}
                title={name}
                end={playing ? <Chip tone="accent">{t("setlist.playingText")}</Chip> : undefined}
                onClick={() => onOpen(i)}
                actions={
                  <>
                    <IconButton
                      label={t("setlist.editAriaLabel", { name })}
                      icon={<Pencil size={16} aria-hidden="true" />}
                      onClick={() => onEditPatch(id)}
                    />
                    <IconButton
                      label={t("setlist.detail.dropAriaLabel", { name })}
                      icon={<X size={16} aria-hidden="true" />}
                      onClick={() => {
                        onOp({ op: "setlist_drop", id: setlist.id, at: i });
                        toast(t("setlist.detail.droppedToast", { name }));
                      }}
                    />
                  </>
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
      {adding && (
        <div>
          <div className="section-caption">{t("setlist.detail.addPatchTitle")}</div>
          <div className="inspector-chips">
            <Button
              size="sm"
              icon={<FilePlus size={14} aria-hidden="true" />}
              onClick={onAddBlank}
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
      <Button
        variant="danger"
        onClick={() =>
          onConfirm({
            title: t("setlist.detail.remove.title"),
            text: t("setlist.detail.remove.text", { name: setlist.name }),
            action: t("setlist.detail.remove.submitLabel"),
            op: { op: "setlist_remove", id: setlist.id },
          })
        }
      >
        {t("setlist.detail.removeLabel")}
      </Button>
    </div>
  );
}

/** パッチの名前・複製・削除（シーンは、開いて下のバーで直す） */
function PatchDetail({
  patch,
  live,
  onOp,
  onOpen,
  onCopy,
  onConfirm,
}: {
  patch: PatchInfo;
  live: Live;
  onOp: (op: LiveOp) => void;
  onOpen: () => void;
  onCopy: () => void;
  onConfirm: (c: Confirm) => void;
}) {
  const t = useT();
  const used = live.setlists.filter((l) => l.patches.includes(patch.id));
  return (
    <div className="settings-stack">
      <Button block onClick={onOpen}>
        {t("setlist.patch.openLabel")}
      </Button>
      <CommitTextField
        label={t("setlist.patch.nameLabel")}
        value={patch.name}
        onCommit={(name) => onOp({ op: "patch_rename", id: patch.id, name })}
      />
      <ListSection title={t("setlist.patch.usedTitle")}>
        {used.length === 0 ? (
          <ListItem title={t("setlist.patch.unusedText")} />
        ) : (
          used.map((l) => <ListItem key={l.id} title={l.name} />)
        )}
      </ListSection>
      <div className="library-actions">
        <Button variant="secondary" onClick={onCopy}>
          {t("setlist.patch.copyLabel")}
        </Button>
        <Button
          variant="danger"
          disabled={live.patches.length === 1}
          onClick={() =>
            onConfirm({
              title: t("setlist.patch.remove.title"),
              text:
                used.length > 0
                  ? t("setlist.patch.remove.usedText", {
                      name: patch.name,
                      setlists: used.map((l) => l.name).join("、"),
                    })
                  : t("setlist.patch.remove.text", { name: patch.name }),
              action: t("setlist.patch.remove.submitLabel"),
              op: { op: "patch_remove", id: patch.id, with_setlists: used.length > 0 },
            })
          }
        >
          {t("setlist.patch.removeLabel")}
        </Button>
      </div>
    </div>
  );
}

/**
 * パッチとセットリストの一覧・編集。パッチが主で、セットリストはそれを弾く順に並べたもの。
 * 一覧の先頭に「すべてのパッチ」を固定し、その下にセットリストを並べる
 */
export function SetlistModal({ live, catalog, onOp, onClose }: Props) {
  const t = useT();
  // 今いる場所（開いているセットリスト、無ければすべてのパッチ）から始める
  const [page, setPage] = useState<Page | null>(
    live.position.setlist ? { kind: "setlist", id: live.position.setlist } : { kind: "all" },
  );
  /** 一覧の中から開いた、パッチの編集 */
  const [inner, setInner] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);

  // 作ったものの id はサーバーが決めるので、一覧に増えたらその編集を開く
  const waiting = useRef<{ kind: "setlist" | "patch"; known: string[] } | null>(null);
  useEffect(() => {
    const w = waiting.current;
    if (!w) return;
    const items = w.kind === "setlist" ? live.setlists : live.patches;
    const made = items.find((x) => !w.known.includes(x.id));
    if (!made) return;
    waiting.current = null;
    if (w.kind === "setlist") setPage({ kind: "setlist", id: made.id });
    else setInner(made.id);
  }, [live]);
  const create = (kind: "setlist" | "patch", op: LiveOp) => {
    const items = kind === "setlist" ? live.setlists : live.patches;
    waiting.current = { kind, known: items.map((x) => x.id) };
    onOp(op);
  };
  const newPatchName = () =>
    newName(
      (n) => t("setlist.newPatchNameText", { number: String(n) }),
      live.patches.map((p) => p.name),
    );

  const open = (op: LiveOp) => {
    onOp(op);
    onClose();
  };

  const setlist =
    page?.kind === "setlist" ? live.setlists.find((l) => l.id === page.id) : undefined;
  const patch = inner ? live.patches.find((p) => p.id === inner) : undefined;
  const showing = page?.kind === "all" || setlist !== undefined || patch !== undefined;
  const title = patch?.name ?? setlist?.name ?? (page?.kind === "all" ? t("setlist.allTitle") : "");
  const back = () => (patch ? setInner(null) : setPage(null));

  const top = (
    <>
      <ListSection>
        <ListItem
          selected={page?.kind === "all"}
          start={<Library size={18} aria-hidden="true" />}
          title={t("setlist.allTitle")}
          subtitle={t("setlist.allCountText", { count: String(live.patches.length) })}
          chevron
          onClick={() => {
            setInner(null);
            setPage({ kind: "all" });
          }}
        />
      </ListSection>
      <ListSection title={t("setlist.listTitle")} footer={t("setlist.listNote")}>
        {live.setlists.map((l) => (
          <ListItem
            key={l.id}
            selected={page?.kind === "setlist" && page.id === l.id}
            title={l.name}
            subtitle={t("setlist.patchCountText", { count: String(l.patches.length) })}
            end={
              l.id === live.position.setlist ? (
                <Chip tone="accent">{t("setlist.playingText")}</Chip>
              ) : undefined
            }
            chevron
            onClick={() => {
              setInner(null);
              setPage({ kind: "setlist", id: l.id });
            }}
          />
        ))}
        <ListItem
          start={<Plus size={18} aria-hidden="true" />}
          title={t("setlist.addLabel")}
          onClick={() =>
            create("setlist", {
              op: "setlist_add",
              name: newName(
                (n) => t("setlist.newNameText", { number: String(n) }),
                live.setlists.map((l) => l.name),
              ),
            })
          }
        />
      </ListSection>
      {live.setlists.length === 0 && <EmptyState>{t("setlist.emptyText")}</EmptyState>}
    </>
  );

  const allPatches = (
    <ListSection>
      {live.patches.map((p) => (
        <ListActionItem
          key={p.id}
          selected={p.id === live.position.patch}
          title={p.name}
          subtitle={<PatchGear patch={p} catalog={catalog} />}
          end={
            p.id === live.position.patch ? (
              <Chip tone="accent">{t("setlist.playingText")}</Chip>
            ) : undefined
          }
          onClick={() => open({ op: "goto_patch", patch: p.id })}
          actions={
            <IconButton
              label={t("setlist.editAriaLabel", { name: p.name })}
              icon={<Pencil size={18} aria-hidden="true" />}
              onClick={() => setInner(p.id)}
            />
          }
        />
      ))}
      <ListItem
        start={<FilePlus size={18} aria-hidden="true" />}
        title={t("setlist.addPatchLabel")}
        onClick={() => create("patch", { op: "patch_add", name: newPatchName() })}
      />
    </ListSection>
  );

  return (
    <>
      <Modal
        open
        size="md"
        onClose={onClose}
        title={
          showing ? (
            <span className="gear-modal-title">
              <BackButton onClick={back} />
              <span>{title}</span>
            </span>
          ) : (
            t("setlist.title")
          )
        }
      >
        <div className="library-body">
          <ListDetail
            list={<div className="library-scroll nui-scroll">{top}</div>}
            detail={
              showing ? (
                <div
                  className="library-scroll nui-scroll"
                  key={patch ? `p:${patch.id}` : (setlist?.id ?? "all")}
                >
                  {patch ? (
                    <PatchDetail
                      patch={patch}
                      live={live}
                      onOp={onOp}
                      onOpen={() => open({ op: "goto_patch", patch: patch.id })}
                      onCopy={() =>
                        create("patch", {
                          op: "patch_add",
                          name: t("setlist.patch.copyNameText", { name: patch.name }),
                          from: patch.id,
                        })
                      }
                      onConfirm={setConfirm}
                    />
                  ) : setlist ? (
                    <SetlistDetail
                      setlist={setlist}
                      live={live}
                      onOp={onOp}
                      onOpen={(at) => open({ op: "goto_setlist", setlist: setlist.id, at })}
                      onEditPatch={setInner}
                      onAddBlank={() =>
                        create("patch", {
                          op: "patch_add",
                          name: newPatchName(),
                          setlist: setlist.id,
                        })
                      }
                      onConfirm={setConfirm}
                    />
                  ) : (
                    allPatches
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
              {t("common.action.cancel")}
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                if (!confirm) return;
                onOp(confirm.op);
                back();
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
