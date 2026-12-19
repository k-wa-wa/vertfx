import { Presence } from "@nuage/ui";
import { useState, type ReactElement } from "react";

/** 一覧のスクロール位置を保ち、戻る動きが終わったら詳細だけを外す。 */
export function ListDetail({
  list,
  detail,
}: {
  list: ReactElement;
  detail: ReactElement | null;
}) {
  const showingDetail = detail !== null;
  // Wi-Fi などの詳細を直接開く場合は、画面自体のスライドに横移動を重ねない。
  const [hasShownList, setHasShownList] = useState(!showingDetail);
  if (!showingDetail && !hasShownList) setHasShownList(true);

  return (
    <div className="list-detail" data-detail={showingDetail}>
      <div className="list-pane" inert={showingDetail} aria-hidden={showingDetail}>
        {list}
      </div>
      <Presence>
        {detail && (
          <div className="detail-pane" data-from-list={hasShownList}>
            {detail}
          </div>
        )}
      </Presence>
    </div>
  );
}
