import { memo } from "react";
import type { NodeProps } from "@xyflow/react";

import type { Status } from "../api";
import { CableEdge } from "../CableEdge";
import { DemoPedals } from "../DemoPedals";
import { InspectorPanel } from "../InspectorPanel";
import { LooperBar } from "../LooperBar";
import { LooperNode } from "../LooperNode";
import { PedalNode, type PedalFlowNode } from "../PedalNode";
import { sameLooperMeter, sameTopBarStatus } from "../statusSelectors";
import { useStatusSelector, type StatusStore } from "../statusStore";
import { SwitcherNode } from "../SwitcherNode";
import { TopBar } from "../TopBar";

/** スイッチャーとルーパーは別の箱で描く（ノードの種類は 1 つのまま、中身で分ける） */
const AnyNode = memo(function AnyNode(props: NodeProps<PedalFlowNode>) {
  if (props.data.node.kind === "switcher") return <SwitcherNode {...props} />;
  if (props.data.node.kind === "looper") return <LooperNode {...props} />;
  return <PedalNode {...props} />;
});

export const NODE_TYPES = { pedal: AnyNode };
export const EDGE_TYPES = { cable: CableEdge };

/** TopBar.tsx を変更せずに 10Hz 更新の表示差分だけを通す薄いラッパー */
export function TopBarSlot({
  statusStore,
  fallbackStatus,
  ...props
}: Omit<React.ComponentProps<typeof TopBar>, "status"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
}) {
  const status = useStatusSelector(
    statusStore,
    fallbackStatus,
    (s) => s,
    (a, b) => sameTopBarStatus(a, b, props.graph, props.debug),
  );
  return <TopBar {...props} status={status} />;
}

export function InspectorPanelSlot({
  statusStore,
  fallbackStatus,
  ...props
}: Omit<React.ComponentProps<typeof InspectorPanel>, "status"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
}) {
  const status = useStatusSelector(statusStore, fallbackStatus, (s) => s);
  return <InspectorPanel {...props} status={status} />;
}

export function LooperBarSlot({
  statusStore,
  fallbackStatus,
  looperNodeId,
  ...props
}: Omit<React.ComponentProps<typeof LooperBar>, "meter"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
  looperNodeId?: string;
}) {
  const meter = useStatusSelector(
    statusStore,
    fallbackStatus,
    (s) => (looperNodeId ? s?.node_meters?.[looperNodeId]?.looper : undefined),
    sameLooperMeter,
  );
  return <LooperBar {...props} meter={meter} />;
}

export function DemoPedalsSlot({
  statusStore,
  fallbackStatus,
  looperNodeId,
  ...props
}: Omit<React.ComponentProps<typeof DemoPedals>, "looperMeter"> & {
  statusStore?: StatusStore;
  fallbackStatus: Status | null;
  looperNodeId?: string;
}) {
  const looperMeter = useStatusSelector(
    statusStore,
    fallbackStatus,
    (s) => (looperNodeId ? s?.node_meters?.[looperNodeId]?.looper : undefined),
    sameLooperMeter,
  );
  return <DemoPedals {...props} looperMeter={looperMeter} />;
}
