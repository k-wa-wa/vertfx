import { IconButton, ListSection } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { Pencil, X } from "lucide-react";
import { useState } from "react";
import { expect, fireEvent, fn, userEvent, waitFor, within } from "storybook/test";
import { CommitTextField } from "../ui/CommitTextField";
import { HoldButton } from "../ui/HoldButton";
import { ListActionItem } from "../ui/ListActionItem";
import { SortableList } from "../ui/SortableList";

/**
 * @nuage/ui に取り込む予定の部品（web/src/ui/）。nuage-ui の決まり（トークンだけで色を付ける・
 * 文言は props で受け取る）で書いてあり、取り込んだら nuage-ui の部品に置き換える
 */
function Candidates({
  onOpen,
  onEdit,
  onHold,
  onCommit,
}: {
  onOpen: (name: string) => void;
  onEdit: (name: string) => void;
  onHold: () => void;
  onCommit: (value: string) => void;
}) {
  const [items, setItems] = useState(["イントロ", "Aメロ", "サビ", "ソロ"]);
  const [name, setName] = useState("1/12 下北沢");
  return (
    <div style={{ maxWidth: 420, display: "flex", flexDirection: "column", gap: 16 }}>
      <CommitTextField
        label="セットリスト名"
        value={name}
        onCommit={(v) => {
          onCommit(v);
          setName(v);
        }}
      />
      <ListSection title="並べ替え・右に操作を持つ行">
        <SortableList
          items={items}
          keyOf={(s) => s}
          handleLabel={(s) => `${s} を並べ替え`}
          onMove={(from, to) =>
            setItems((prev) => {
              const next = [...prev];
              const [item] = next.splice(from, 1);
              next.splice(to, 0, item);
              return next;
            })
          }
        >
          {(s, i, sortable) => (
            <ListActionItem
              sortable={sortable}
              selected={i === 0}
              title={s}
              onClick={() => onOpen(s)}
              actions={
                <>
                  <IconButton
                    label={`${s} を編集`}
                    icon={<Pencil size={16} aria-hidden="true" />}
                    onClick={() => onEdit(s)}
                  />
                  <IconButton label={`${s} を外す`} icon={<X size={16} aria-hidden="true" />} />
                </>
              }
            />
          )}
        </SortableList>
      </ListSection>
      <div>
        <HoldButton holdMs={300} onHold={onHold}>
          長押しで解除
        </HoldButton>
      </div>
    </div>
  );
}

const meta = {
  title: "部品/nuage-ui に取り込む予定の部品",
  component: Candidates,
  args: { onOpen: fn(), onEdit: fn(), onHold: fn(), onCommit: fn() },
} satisfies Meta<typeof Candidates>;

export default meta;
type Story = StoryObj<typeof meta>;

const titles = (root: HTMLElement) =>
  [...root.querySelectorAll(".nui-list-row .nui-list-item-title")].map((el) => el.textContent);

export const Default: Story = {};

/** ≡ をつかんで下へ 2 行ぶん引くと、その場所へ入る */
export const DragToReorder: Story = {
  play: async ({ canvasElement }) => {
    const c = within(canvasElement);
    const handle = c.getByRole("button", { name: "イントロ を並べ替え" });
    const row = handle.closest(".nui-list-row") as HTMLElement;
    const y = handle.getBoundingClientRect().top + 10;
    // つかんだ状態が描き直されてから動かす（指の動きと同じく、1 つずつ間を空ける）
    const tick = () => new Promise((r) => setTimeout(r, 50));
    fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientY: y });
    await tick();
    fireEvent.pointerMove(handle, { pointerId: 1, clientY: y + row.offsetHeight * 2 });
    await tick();
    fireEvent.pointerUp(handle, { pointerId: 1, clientY: y + row.offsetHeight * 2 });
    await waitFor(() => expect(titles(canvasElement)).toEqual(["Aメロ", "サビ", "イントロ", "ソロ"]));
  },
};

/** キーボードでも、≡ で上下の矢印キーを押すと 1 つずつ動く */
export const KeyboardReorder: Story = {
  play: async ({ canvasElement }) => {
    const c = within(canvasElement);
    c.getByRole("button", { name: "ソロ を並べ替え" }).focus();
    await userEvent.keyboard("{ArrowUp}");
    await waitFor(() => expect(titles(canvasElement)).toEqual(["イントロ", "Aメロ", "ソロ", "サビ"]));
  },
};

/** 右の操作は、行を押したことにならない */
export const ActionsAreSeparate: Story = {
  play: async ({ canvasElement, args }) => {
    const c = within(canvasElement);
    await userEvent.click(c.getByRole("button", { name: "サビ を編集" }));
    await expect(args.onEdit).toHaveBeenCalledWith("サビ");
    await expect(args.onOpen).not.toHaveBeenCalled();
    await userEvent.click(c.getByText("サビ"));
    await expect(args.onOpen).toHaveBeenCalledWith("サビ");
  },
};

/** 途中で離すと効かず、押し続けると効く */
export const HoldToConfirm: Story = {
  play: async ({ canvasElement, args }) => {
    const button = within(canvasElement).getByRole("button", { name: "長押しで解除" });
    fireEvent.pointerDown(button);
    await new Promise((r) => setTimeout(r, 100));
    fireEvent.pointerUp(button);
    await new Promise((r) => setTimeout(r, 300));
    await expect(args.onHold).not.toHaveBeenCalled();
    fireEvent.pointerDown(button);
    await waitFor(() => expect(args.onHold).toHaveBeenCalledTimes(1), { timeout: 1000 });
  },
};

/** 書いている間は保存せず、離れたときに 1 回だけ確定する。空にしたら元に戻す */
export const CommitOnBlur: Story = {
  play: async ({ canvasElement, args }) => {
    const field = within(canvasElement).getByLabelText("セットリスト名");
    await userEvent.clear(field);
    await userEvent.type(field, " 2/3 渋谷 ");
    await expect(args.onCommit).not.toHaveBeenCalled();
    await userEvent.tab();
    await expect(args.onCommit).toHaveBeenCalledTimes(1);
    await expect(args.onCommit).toHaveBeenCalledWith("2/3 渋谷");
    await userEvent.clear(field);
    await userEvent.tab();
    await expect(field).toHaveValue("2/3 渋谷");
    await expect(args.onCommit).toHaveBeenCalledTimes(1);
  },
};
