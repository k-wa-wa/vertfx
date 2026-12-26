import {
  BackButton,
  Button,
  EmptyState,
  IconButton,
  ListItem,
  ListSection,
  Modal,
  Segmented,
} from "@nuage/ui";
import { Copy, FilePlus, Plus, Trash2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Catalog, Live, LiveOp, PatchInfo, Setlist } from "./api";
import { GearPreview } from "./GearBrowser";
import { useT } from "./i18n/t";
import { ListDetail } from "./ListDetail";
import { CommitTextField } from "./ui/CommitTextField";
import { ListActionItem } from "./ui/ListActionItem";
import { SortableList } from "./ui/SortableList";
import "./live.css";

/** 右（狭い画面では重ねて）に開く中身: パッチの一覧か、セットリスト 1 つ */
type Page = { kind: "all" } | { kind: "setlist"; id: string };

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
          <GearPreview product={p} stageW={40} stageH={48} />
        </span>
      ))}
    </span>
  );
}

/** パッチを使っているセットリストの名前（行の下に出す） */
function usedIn(live: Live, patch: string): string[] {
  return live.setlists.filter((l) => l.patches.includes(patch)).map((l) => l.name);
}

/**
 * セットリストの中身。開いたときから編集できる: 名前は見出しで書き換え、「≡」で並べ替え、× で外す。
 * 行を押すとその位置で開く
 */
function SetlistDetail({
  setlist,
  live,
  onOp,
  onOpen,
  onBack,
  onAddBlank,
  onConfirm,
}: {
  setlist: Setlist;
  live: Live;
  onOp: (op: LiveOp) => void;
  onOpen: (at: number) => void;
  onBack: () => void;
  onAddBlank: () => void;
  onConfirm: (c: Confirm) => void;
}) {
  const t = useT();
  const [adding, setAdding] = useState(false);
  const patchOf = (id: string) => live.patches.find((p) => p.id === id);
  const nameOf = (id: string) => patchOf(id)?.name ?? id;
  return (
    <div className="settings-stack">
      <div className="library-heading">
        <BackButton onClick={onBack} />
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
            onConfirm({
              title: t("setlist.detail.remove.title"),
              text: t("setlist.remove.nameText", { name: setlist.name }),
              action: t("setlist.detail.remove.submitLabel"),
              op: { op: "setlist_remove", id: setlist.id },
            })
          }
        />
      </div>
      <ListSection>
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
                subtitle={patchOf(id)?.scenes.map((s) => s.name).join(" · ")}
                onClick={() => onOpen(i)}
                actions={
                  <IconButton
                    label={t("setlist.detail.dropAriaLabel", { name })}
                    icon={<X size={16} aria-hidden="true" />}
                    onClick={() => onOp({ op: "setlist_drop", id: setlist.id, at: i })}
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
    </div>
  );
}

/**
 * パッチとセットリストの一覧・編集。パッチが主で、セットリストはそれを弾く順に並べたもの。
 * パッチとセットリストの一覧はタブで切り替える
 */
export function SetlistModal({ live, catalog, onOp, onClose }: Props) {
  const t = useT();
  // 今いる場所（開いているセットリスト、無ければパッチの一覧）から始める
  const [page, setPage] = useState<Page | null>(
    live.position.setlist ? { kind: "setlist", id: live.position.setlist } : { kind: "all" },
  );
  const [confirm, setConfirm] = useState<Confirm | null>(null);

  // 作ったセットリストの id はサーバーが決めるので、一覧に増えたらそれを開く
  const waiting = useRef<string[] | null>(null);
  useEffect(() => {
    const known = waiting.current;
    if (!known) return;
    const made = live.setlists.find((x) => !known.includes(x.id));
    if (!made) return;
    waiting.current = null;
    setPage({ kind: "setlist", id: made.id });
  }, [live]);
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
  const openInList = (at: number) => {
    if (!setlist) return;
    if (setlist.id === live.position.setlist && at === live.position.at) onClose();
    else open({ op: "goto_setlist", setlist: setlist.id, at });
  };
  const openPatch = (id: string) => {
    if (!live.position.setlist && live.position.patch === id) onClose();
    else open({ op: "goto_patch", patch: id });
  };

  const setlists = (
    <>
      <ListSection>
        {live.setlists.map((l) => (
          <ListItem
            key={l.id}
            selected={page?.kind === "setlist" && page.id === l.id}
            title={l.name}
            subtitle={t("setlist.patchCountText", { count: String(l.patches.length) })}
            chevron
            onClick={() => setPage({ kind: "setlist", id: l.id })}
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
    </>
  );

  // 名前は、開いてから上のバーで書き換える
  const patches = (
    <ListSection>
      {live.patches.map((p) => {
        const used = usedIn(live, p.id);
        return (
          <ListActionItem
            key={p.id}
            selected={p.id === live.position.patch}
            title={p.name}
            subtitle={
              <span className="library-patch-sub">
                <PatchGear patch={p} catalog={catalog} />
                {used.length > 0 && <span className="library-used">{used.join(" · ")}</span>}
              </span>
            }
            onClick={() => openPatch(p.id)}
            actions={
              <>
                <IconButton
                  label={t("setlist.patch.copyAriaLabel", { name: p.name })}
                  icon={<Copy size={18} aria-hidden="true" />}
                  onClick={() =>
                    onOp({
                      op: "patch_add",
                      name: t("setlist.patch.copyNameText", { name: p.name }),
                      from: p.id,
                    })
                  }
                />
                <IconButton
                  label={t("setlist.patch.removeAriaLabel", { name: p.name })}
                  icon={<Trash2 size={18} aria-hidden="true" />}
                  variant="danger"
                  disabled={live.patches.length === 1}
                  onClick={() =>
                    setConfirm({
                      title: t("setlist.patch.remove.title"),
                      text: t("setlist.remove.nameText", { name: p.name }),
                      note:
                        used.length > 0
                          ? t("setlist.patch.remove.usedText", { setlists: used.join("、") })
                          : undefined,
                      action: t("setlist.patch.remove.submitLabel"),
                      op: { op: "patch_remove", id: p.id, with_setlists: used.length > 0 },
                    })
                  }
                />
              </>
            }
          />
        );
      })}
      <ListItem
        start={<FilePlus size={18} aria-hidden="true" />}
        title={t("setlist.addPatchLabel")}
        onClick={() => onOp({ op: "patch_add", name: newPatchName() })}
      />
    </ListSection>
  );

  return (
    <>
      <Modal open size="md" onClose={onClose} title={t("setlist.title")}>
        <div className="library-body">
          <div className="library-tabs">
            <Segmented
              label={t("setlist.title")}
              options={[
                { value: "all", label: t("setlist.tabs.patchesLabel") },
                { value: "setlists", label: t("setlist.tabs.setlistsLabel") },
              ]}
              value={page?.kind === "all" ? "all" : "setlists"}
              onChange={(v) => setPage(v === "all" ? { kind: "all" } : null)}
            />
          </div>
          <ListDetail
            list={<div className="library-scroll nui-scroll">{page?.kind === "all" ? patches : setlists}</div>}
            detail={
              setlist ? (
                <div className="library-scroll nui-scroll" key={setlist.id}>
                  <SetlistDetail
                    setlist={setlist}
                    live={live}
                    onOp={onOp}
                    onOpen={openInList}
                    onBack={() => setPage(null)}
                    onAddBlank={() =>
                      onOp({ op: "patch_add", name: newPatchName(), setlist: setlist.id })
                    }
                    onConfirm={setConfirm}
                  />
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
                // 消したセットリストからは一覧へ戻る
                if (confirm.op.op === "setlist_remove") setPage(null);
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
